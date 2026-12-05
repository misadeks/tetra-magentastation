use std::cell::Cell;
use std::collections::HashMap;
use std::time::Duration;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, TryRecvError, TrySendError, bounded};
use tetra_core::tetra_entities::TetraEntity;

use crate::net_control::commands::{ControlCommand, ControlResponse};

pub const CONTROL_QUEUE_CAPACITY: usize = 64;
pub const STATION_SESSION: u64 = u64::MAX;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostOperatorIntent {
    pub enabled_scanlists: Vec<String>,
    pub manual_groups: Vec<u32>,
    pub manual_selection: bool,
}

pub(crate) struct HostIntentRequest {
    pub intent: HostOperatorIntent,
    pub deadline: Instant,
    pub response: Sender<Result<(), String>>,
}

pub fn station_submission(command: &ControlCommand, session: u64) -> bool {
    session == STATION_SESSION
        && matches!(
            command,
            ControlCommand::TnsdsSendMessage { .. }
                | ControlCommand::TnsdsUnitdata { .. }
                | ControlCommand::TnsdsStatus { .. }
                | ControlCommand::TnsdsSendReport { .. }
        )
}

// ---------------------------------------------------------------------------
// CommandDispatcher  (worker side of a per‑entity link)
//
// The CommandWorker holds one CommandDispatcher per connected entity.
// It sends Commands toward the entity and collects CommandResponses back.
// ---------------------------------------------------------------------------

pub struct CommandDispatcher {
    cmd_tx: Sender<QueuedCommand>,
    speech_tx: Sender<QueuedCommand>,
    resp_rx: Receiver<(u64, ControlResponse)>,
    resp_closed: Cell<bool>,
    intent_tx: Sender<HostIntentRequest>,
}

impl CommandDispatcher {
    /// Private host receipt submission; never a new public MMI command.
    pub fn try_send_station_report(&self, command: ControlCommand, protocol_id: u8) -> Result<(), String> {
        if !matches!(command, ControlCommand::TnsdsSendReport { .. }) || protocol_id < 128 {
            return Err("invalid private read-report submission".into());
        }
        self.cmd_tx
            .try_send(QueuedCommand {
                command,
                session: STATION_SESSION,
                received: Instant::now(),
                report_protocol: Some(protocol_id),
            })
            .map_err(|_| "read-report queue full or closed".into())
    }
    /// Private host authority, deliberately not a ControlCommand wire variant.
    pub fn try_send_intent(&self, intent: HostOperatorIntent) -> Result<Receiver<Result<(), String>>, String> {
        let (response, receiver) = bounded(1);
        self.intent_tx
            .try_send(HostIntentRequest {
                intent,
                deadline: Instant::now() + Duration::from_secs(1),
                response,
            })
            .map_err(|_| "host intent queue full or closed")?;
        Ok(receiver)
    }

    /// Submit a command, logging failure for local callers without a reply path.
    #[inline]
    pub fn send(&self, command: ControlCommand) {
        if self.try_send(command).is_err() {
            tracing::warn!("Control command rejected: entity queue full or closed");
        }
    }

    pub fn try_send(&self, command: ControlCommand) -> Result<(), TrySendError<ControlCommand>> {
        self.try_send_session(command, 0)
    }

    pub fn try_send_session(&self, command: ControlCommand, session: u64) -> Result<(), TrySendError<ControlCommand>> {
        let sender = if matches!(command, ControlCommand::MsUplinkSpeech { .. }) {
            &self.speech_tx
        } else {
            &self.cmd_tx
        };
        sender
            .try_send(QueuedCommand {
                command,
                session,
                received: Instant::now(),
                report_protocol: None,
            })
            .map_err(|error| match error {
                TrySendError::Full(queued) => TrySendError::Full(queued.command),
                TrySendError::Disconnected(queued) => TrySendError::Disconnected(queued.command),
            })
    }

    /// Non-blocking: collect all pending responses from the entity.
    pub fn try_recv_responses(&self) -> Vec<ControlResponse> {
        let mut responses = Vec::new();
        while let Some(resp) = self.try_recv_response() {
            responses.push(resp);
        }
        responses
    }

    /// Non-blocking: collect a single pending response, if any.
    pub fn try_recv_response(&self) -> Option<ControlResponse> {
        self.try_recv_session_response().map(|(_, response)| response)
    }

    pub fn try_recv_session_response(&self) -> Option<(u64, ControlResponse)> {
        match self.resp_rx.try_recv() {
            Ok(response) => Some(response),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.resp_closed.set(true);
                None
            }
        }
    }

    /// True only after all final responses were drained and the entity dropped.
    pub fn is_closed(&self) -> bool {
        self.resp_closed.get()
    }
}

// ---------------------------------------------------------------------------
// ControlEndpoint  (entity side of a per‑entity link)
//
// Each TetraEntity that participates in the control subsystem holds one
// ControlEndpoint.  It receives ControlCommands and sends ControlResponses back
// toward the worker.
// ---------------------------------------------------------------------------

pub struct ControlEndpoint {
    cmd_rx: Receiver<QueuedCommand>,
    speech_rx: Receiver<QueuedCommand>,
    resp_tx: Sender<(u64, ControlResponse)>,
    pub(crate) gate: Option<crate::ms_interface::SessionGate>,
    session: Cell<u64>,
    report_protocol: Cell<Option<u8>>,
    intent_rx: Receiver<HostIntentRequest>,
}

pub(crate) struct QueuedCommand {
    pub command: ControlCommand,
    pub session: u64,
    pub received: Instant,
    pub report_protocol: Option<u8>,
}

impl ControlEndpoint {
    pub(crate) fn try_intent(&self) -> Option<HostIntentRequest> {
        self.intent_rx.try_recv().ok()
    }

    pub fn set_session_gate(&mut self, gate: crate::ms_interface::SessionGate) {
        self.gate = Some(gate);
    }

    pub(crate) fn try_recv_owned(&self) -> Option<QueuedCommand> {
        self.cmd_rx.try_recv().or_else(|_| self.speech_rx.try_recv()).ok()
    }

    pub(crate) fn select_session(&self, session: u64) {
        self.session.set(session);
        self.report_protocol.set(None);
    }

    pub(crate) fn select_report_protocol(&self, protocol_id: Option<u8>) {
        self.report_protocol.set(protocol_id);
    }

    pub(crate) fn selected_report_protocol(&self) -> Option<u8> {
        self.report_protocol.get()
    }

    pub(crate) fn selected_session(&self) -> u64 {
        self.session.get()
    }

    /// Non-blocking: receive a pending command, if any.
    pub fn try_recv(&self) -> Option<ControlCommand> {
        self.try_recv_owned().map(|queued| queued.command)
    }

    /// Blocking receive.  Returns `None` when the dispatcher has been dropped.
    pub fn recv(&self) -> Option<ControlCommand> {
        crossbeam_channel::select_biased! {
            recv(self.cmd_rx)->queued=>queued.ok().map(|queued|queued.command),
            recv(self.speech_rx)->queued=>queued.ok().map(|queued|queued.command),
        }
    }

    /// Send a response with bounded backpressure; report an unavailable worker.
    #[inline]
    pub fn respond(&self, response: ControlResponse) {
        if let Err(error) = self.try_respond(response) {
            let reason = if error.is_timeout() {
                "response queue full"
            } else {
                "worker closed"
            };
            tracing::error!("Control response could not be queued: {reason}");
        }
    }

    pub fn try_respond(&self, response: ControlResponse) -> Result<(), crossbeam_channel::SendTimeoutError<ControlResponse>> {
        let timeout = if self.gate.is_some() {
            Duration::ZERO
        } else {
            Duration::from_millis(250)
        };
        self.resp_tx.send_timeout((self.session.get(), response), timeout).map_err(|error| {
            if let Some(gate) = &self.gate {
                gate.fail();
            }
            match error {
                crossbeam_channel::SendTimeoutError::Timeout((_, response)) => crossbeam_channel::SendTimeoutError::Timeout(response),
                crossbeam_channel::SendTimeoutError::Disconnected((_, response)) => {
                    crossbeam_channel::SendTimeoutError::Disconnected(response)
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Link constructor
// ---------------------------------------------------------------------------

/// Create a bidirectional (dispatcher, endpoint) pair.
///
/// - The **dispatcher** (worker side) sends [`ControlCommand`]s and receives [`ControlResponse`]s.
/// - The **endpoint** (entity side) receives [`ControlCommand`]s and sends [`ControlResponse`]s.
pub fn make_control_link() -> (CommandDispatcher, ControlEndpoint) {
    let (cmd_tx, cmd_rx) = bounded(CONTROL_QUEUE_CAPACITY);
    let (speech_tx, speech_rx) = bounded(2);
    let (intent_tx, intent_rx) = bounded(8);
    let (resp_tx, resp_rx) = bounded(CONTROL_QUEUE_CAPACITY * 2);
    (
        CommandDispatcher {
            cmd_tx,
            speech_tx,
            resp_rx,
            resp_closed: Cell::new(false),
            intent_tx,
        },
        ControlEndpoint {
            cmd_rx,
            speech_rx,
            resp_tx,
            gate: None,
            session: Cell::new(0),
            report_protocol: Cell::new(None),
            intent_rx,
        },
    )
}

/// Build one CommandDispatcher / CommandEndpoint pair per TetraEntity
pub fn build_all_control_links() -> (HashMap<TetraEntity, CommandDispatcher>, HashMap<TetraEntity, ControlEndpoint>) {
    let mut dispatchers = HashMap::new();
    let mut endpoints = HashMap::new();

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Phy, dispatcher);
    endpoints.insert(TetraEntity::Phy, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Lmac, dispatcher);
    endpoints.insert(TetraEntity::Lmac, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Umac, dispatcher);
    endpoints.insert(TetraEntity::Umac, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Llc, dispatcher);
    endpoints.insert(TetraEntity::Llc, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Mle, dispatcher);
    endpoints.insert(TetraEntity::Mle, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Mm, dispatcher);
    endpoints.insert(TetraEntity::Mm, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Cmce, dispatcher);
    endpoints.insert(TetraEntity::Cmce, endpoint);

    let (dispatcher, endpoint) = make_control_link();
    dispatchers.insert(TetraEntity::Sndcp, dispatcher);
    endpoints.insert(TetraEntity::Sndcp, endpoint);

    (dispatchers, endpoints)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_send_command_and_receive_response() {
        let (dispatcher, endpoint) = make_control_link();

        // Worker sends a command
        dispatcher.send(ControlCommand::CommandA { handle: 1, parameter: 42 });

        // Entity receives it
        let cmd = endpoint.try_recv().unwrap();
        assert!(matches!(cmd, ControlCommand::CommandA { handle: 1, parameter: 42 }));

        // Entity sends a response
        endpoint.respond(ControlResponse::CommandAResponse { handle: 1, result: 42 });

        // Worker receives the response
        let resp = dispatcher.try_recv_response().unwrap();
        let ControlResponse::CommandAResponse { handle, result } = resp else {
            panic!("expected CommandAResponse");
        };
        assert_eq!(handle, 1);
        assert_eq!(result, 42);
    }

    #[test]
    fn test_multiple_commands_and_responses() {
        let (dispatcher, endpoint) = make_control_link();

        dispatcher.send(ControlCommand::CommandA { handle: 1, parameter: 1 });
        dispatcher.send(ControlCommand::TestCmdB {
            handle: 2,
            source_ssi: 0,
            is_group: false,
            payload: vec![0xFF],
        });

        // Entity drains both
        let a = endpoint.try_recv().unwrap();
        assert!(matches!(a, ControlCommand::CommandA { handle: 1, parameter: 1 }));
        let b = endpoint.try_recv().unwrap();
        if let ControlCommand::TestCmdB {
            handle,
            source_ssi: ssi,
            is_group,
            payload,
        } = &b
        {
            assert_eq!(*handle, 2);
            assert_eq!(*ssi, 0);
            assert!(!(*is_group));
            assert_eq!(*payload, vec![0xFF]);
        } else {
            panic!("expected Command::SendSds variant");
        }
        assert!(endpoint.try_recv().is_none());

        // Entity responds to both
        endpoint.respond(ControlResponse::CommandAResponse { handle: 1, result: 1 });
        endpoint.respond(ControlResponse::SendSdsResponse { handle: 2, success: true });

        // Worker drains all responses at once
        let responses = dispatcher.try_recv_responses();
        assert_eq!(responses.len(), 2);
    }
}

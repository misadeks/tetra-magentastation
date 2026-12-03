//! Platform-only, versioned single-controller interface. No socket work runs on the radio thread.
mod server;
pub use server::InterfaceServer;

use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, bounded};
use serde::{Deserialize, Serialize};

use crate::{
    management::MsRuntimeState,
    net_control::{ControlCommand, ControlResponse},
    net_telemetry::{TelemetryEvent, TelemetrySource},
};

pub const SUBPROTOCOL: &str = "magentastation-ms-v1";
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
pub const HEARTBEAT_SECONDS: u64 = 5;
pub const TIMEOUT_SECONDS: u64 = 15;
pub const SPEECH_MAX_AGE_MS: u64 = 120;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ClientFrame {
    Hello {
        version: u16,
        schema: String,
        token: Option<String>,
    },
    Command {
        session: String,
        id: u32,
        payload: ControlCommand,
    },
    Speech {
        session: String,
        id: u32,
        payload: ControlCommand,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ServerFrame {
    Welcome {
        version: u16,
        schema: String,
        session: String,
        max_message_bytes: usize,
        heartbeat_seconds: u64,
        timeout_seconds: u64,
        speech_max_age_ms: u64,
    },
    Snapshot {
        session: String,
        sequence: u64,
        state: Box<MsRuntimeState>,
        calls: Vec<CallSnapshot>,
        pending_originations: usize,
    },
    Response {
        session: String,
        id: u32,
        payload: ControlResponse,
    },
    Event {
        session: String,
        sequence: u64,
        payload: TelemetryEvent,
    },
    Speech {
        session: String,
        payload: TelemetryEvent,
    },
    Error {
        code: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallSnapshot {
    pub call_identifier: u16,
    #[serde(with = "CallStateWire")]
    pub state: tetra_ms_core::cmce::MsCcState,
    #[serde(with = "CallKindWire")]
    pub kind: tetra_ms_core::cmce::MsCallKind,
    pub basic_service: Option<tetra_saps::tncc::TnccBasicServiceInformation>,
    pub called_party_ssi: Option<u32>,
    pub calling_party_ssi: Option<u32>,
    pub current_speaker_ssi: Option<u32>,
    #[serde(with = "FloorWire")]
    pub floor: tetra_ms_core::cmce::MsTxGrantState,
    pub transmission_request_allowed: bool,
    pub pending_tx_request: bool,
    pub receive_active: bool,
    pub transmit_active: bool,
    pub duplex: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "tetra_ms_core::cmce::MsCcState")]
enum CallStateWire {
    Idle,
    MoCallSetup,
    MtCallSetup,
    CallActive,
    Wait,
    Restore,
    Disconnect,
    Release,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "tetra_ms_core::cmce::MsCallKind")]
enum CallKindWire {
    Individual,
    Group,
    AcknowledgedGroup,
    Broadcast,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "tetra_ms_core::cmce::MsTxGrantState")]
enum FloorWire {
    None,
    GrantedSelf,
    RequestQueued,
    GrantedOther,
    Waiting,
    Interrupted,
}

#[derive(Clone, Default)]
pub struct SessionGate {
    pub(crate) active: Arc<RwLock<u64>>,
    pub(crate) fault: Arc<AtomicBool>,
}

impl SessionGate {
    pub fn current(&self) -> u64 {
        *self.active.read().expect("session gate poisoned")
    }

    pub(crate) fn fail(&self) {
        self.fault.store(true, Ordering::Release);
    }
}

pub struct Boundary {
    pub(crate) gate: SessionGate,
    telemetry: TelemetrySource,
    snapshots: Receiver<(u64, String)>,
    output: Sender<ServerFrame>,
    speech: Sender<(Instant, ServerFrame)>,
    session: String,
    generation: u64,
    sequence: u64,
    ready: bool,
    stop_requests: Receiver<StopRequest>,
    host_observer: Arc<HostObserver>,
}

pub struct NetworkSide {
    gate: SessionGate,
    snapshots: Sender<(u64, String)>,
    output: Receiver<ServerFrame>,
    speech: Receiver<(Instant, ServerFrame)>,
    stop_requests: Sender<StopRequest>,
    host_observer: Arc<HostObserver>,
}

#[derive(Default)]
struct HostObserver {
    enabled: AtomicBool,
    snapshot: Mutex<Option<(u64, String)>>,
}

struct StopRequest {
    allow_disruption: bool,
    deadline: Instant,
    running: Arc<AtomicBool>,
    response: Sender<Result<(), String>>,
}

pub fn interface_channel(telemetry: TelemetrySource) -> (Boundary, NetworkSide) {
    let gate = SessionGate::default();
    let (snapshot_tx, snapshot_rx) = bounded(8);
    let (out_tx, out_rx) = bounded(256);
    let (speech_tx, speech_rx) = bounded(2);
    let (stop_tx, stop_rx) = bounded(8);
    let host_observer = Arc::new(HostObserver::default());
    (
        Boundary {
            gate: gate.clone(),
            telemetry,
            snapshots: snapshot_rx,
            output: out_tx,
            speech: speech_tx,
            session: String::new(),
            generation: 0,
            sequence: 0,
            ready: false,
            stop_requests: stop_rx,
            host_observer: host_observer.clone(),
        },
        NetworkSide {
            gate,
            snapshots: snapshot_tx,
            output: out_rx,
            speech: speech_rx,
            stop_requests: stop_tx,
            host_observer,
        },
    )
}

impl NetworkSide {
    pub fn enable_host_observer(&self) {
        self.host_observer.enabled.store(true, Ordering::Release);
    }

    pub fn request_stop(&self, allow_disruption: bool, running: Arc<AtomicBool>) -> Result<Receiver<Result<(), String>>, String> {
        let (response, receiver) = bounded(1);
        self.stop_requests
            .try_send(StopRequest {
                allow_disruption,
                deadline: Instant::now() + std::time::Duration::from_secs(1),
                running,
                response,
            })
            .map_err(|_| "radio stop-admission queue full or closed")?;
        Ok(receiver)
    }

    /// Host-only bridge. The observer remains connected independently of an MMI.
    pub fn set_controller(&self, generation: u64) {
        *self.gate.active.write().expect("session gate poisoned") = generation;
    }

    pub fn request_snapshot(&self, observer: String) -> Result<(), String> {
        if self.host_observer.enabled.load(Ordering::Acquire) {
            let generation = self.gate.current();
            *self.host_observer.snapshot.lock().expect("host observer poisoned") = Some((generation, observer));
            return Ok(());
        }
        self.snapshots
            .try_send((self.gate.current(), observer))
            .map_err(|_| "snapshot queue full or closed".to_string())
    }

    pub fn try_frame(&self) -> Option<ServerFrame> {
        self.output.try_recv().ok()
    }

    pub fn try_speech(&self) -> Option<(Instant, ServerFrame)> {
        self.speech.try_recv().ok()
    }

    pub fn failed(&self) -> bool {
        self.gate.fault.load(Ordering::Acquire)
    }
}

impl Boundary {
    pub(crate) fn admit_stop(&mut self, busy: bool) -> bool {
        let Ok(request) = self.stop_requests.try_recv() else {
            return false;
        };
        if Instant::now() > request.deadline {
            let _ = request
                .response
                .try_send(Err("radio stop-admission expired before execution".into()));
            return false;
        }
        if busy && !request.allow_disruption {
            let _ = request
                .response
                .try_send(Err("active or pending call prevents nondisruptive restart".into()));
            return false;
        }
        request.running.store(false, Ordering::Release);
        let _ = request.response.try_send(Ok(()));
        true
    }

    pub fn gate(&self) -> SessionGate {
        self.gate.clone()
    }

    pub(crate) fn changed(&mut self, current: u64) -> bool {
        if current == self.generation {
            return false;
        }
        self.generation = current;
        if !self.host_observer.enabled.load(Ordering::Acquire) {
            self.ready = false;
        }
        true
    }
}

impl Boundary {
    pub(crate) fn publish(&mut self, state: MsRuntimeState, calls: Vec<CallSnapshot>, pending_originations: usize) {
        if self.telemetry.take_overflow() && self.ready {
            self.gate.fail();
        }
        // Only this router boundary assigns event sequence numbers or snapshots.
        // Events already reflected in a new snapshot are deliberately superseded.
        for _ in 0..256 {
            let Some((created, event)) = self.telemetry.try_recv_timed() else {
                break;
            };
            if matches!(event, TelemetryEvent::MsSpeechFrame { .. }) {
                if self.ready {
                    let _ = self.speech.try_send((
                        created,
                        ServerFrame::Speech {
                            session: self.session.clone(),
                            payload: event,
                        },
                    ));
                }
            } else {
                self.sequence += 1;
                if self.ready
                    && self
                        .output
                        .try_send(ServerFrame::Event {
                            session: self.session.clone(),
                            sequence: self.sequence,
                            payload: event,
                        })
                        .is_err()
                {
                    self.gate.fail();
                }
            }
        }
        let host_snapshot = self.host_observer.snapshot.lock().expect("host observer poisoned").take();
        if let Some((generation, session)) = host_snapshot.or_else(|| self.snapshots.try_recv().ok())
            && generation == self.generation
        {
            self.session = session;
            self.ready = true;
            if self
                .output
                .try_send(ServerFrame::Snapshot {
                    session: self.session.clone(),
                    sequence: self.sequence,
                    state: Box::new(state),
                    calls,
                    pending_originations,
                })
                .is_err()
            {
                self.gate.fail();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::management::{ManagementCommand, RegistrationState};
    use crate::net_telemetry::telemetry_channel;

    #[test]
    fn unfinished_fragment_flood_cannot_hold_listener_or_shutdown() {
        use std::{
            io::Write,
            net::{TcpListener, TcpStream},
            time::Duration,
        };
        use tungstenite::{Message, client::IntoClientRequest};

        for authenticated in [false, true] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            drop(listener);
            let (_sink, source) = telemetry_channel();
            let (mut boundary, side) = interface_channel(source);
            let gate = boundary.gate();
            let (dispatcher, _endpoint) = crate::net_control::channel::make_control_link();
            let running = Arc::new(AtomicBool::new(true));
            let server = InterfaceServer::bind(
                tetra_config::magentastation::CfgInterface {
                    port,
                    ..Default::default()
                },
                side,
                std::collections::HashMap::from([(tetra_core::tetra_entities::TetraEntity::Mm, dispatcher)]),
                running.clone(),
            )
            .unwrap();
            let (finished_tx, finished_rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                finished_tx.send(server.run()).unwrap();
            });
            let connect = || {
                let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
                stream.set_write_timeout(Some(Duration::from_millis(100))).unwrap();
                let mut request = format!("ws://127.0.0.1:{port}/ms").into_client_request().unwrap();
                request.headers_mut().insert("sec-websocket-protocol", SUBPROTOCOL.parse().unwrap());
                tungstenite::client(request, stream).map_err(Box::new)
            };
            let (mut socket, _) = connect().unwrap();
            if authenticated {
                socket
                    .send(Message::Text(
                        serde_json::json!({
                            "type":"hello","version":1,"schema":crate::management::MS_INTERFACE_SCHEMA_VERSION
                        })
                        .to_string(),
                    ))
                    .unwrap();
                assert!(matches!(socket.read().unwrap(), Message::Text(_)));
                boundary.changed(gate.current());
                boundary.publish(runtime_state(), Vec::new(), 0);
                assert!(matches!(socket.read().unwrap(), Message::Text(_)));
            }
            // Masked client frames: one unfinished text message followed by an
            // endless stream of empty continuations, with no message-size growth.
            socket.get_mut().write_all(&[0x01, 0x80, 1, 2, 3, 4]).unwrap();
            let mut raw = socket.get_ref().try_clone().unwrap();
            let flood = Arc::new(AtomicBool::new(true));
            let flood_flag = flood.clone();
            let writer = std::thread::spawn(move || {
                let chunk = [0x00, 0x80, 1, 2, 3, 4].repeat(1024);
                while flood_flag.load(Ordering::Acquire) {
                    if raw.write_all(&chunk).is_err() {
                        break;
                    }
                }
            });
            std::thread::sleep(Duration::from_millis(30));
            let started = Instant::now();
            let probe = connect();
            let probe_time = started.elapsed();
            running.store(false, Ordering::Release);
            let finished = finished_rx.recv_timeout(Duration::from_secs(3));
            flood.store(false, Ordering::Release);
            writer.join().unwrap();
            worker.join().unwrap();
            assert!(probe.is_ok(), "fragment flood must not hold another HTTP handshake");
            assert!(probe_time < Duration::from_millis(500), "bounded listener work: {probe_time:?}");
            assert!(finished.expect("fragment parser held shutdown").is_ok());
        }
    }

    fn runtime_state() -> MsRuntimeState {
        MsRuntimeState {
            registration_state: RegistrationState::Idle,
            service_status: crate::tnmm::ServiceStatus::OutOfService,
            own_issi: 1000001,
            home_mcc: 901,
            home_mnc: 9999,
            serving_la: 0,
            rssi_dbfs: None,
            colour_code: 0,
            attached_groups: Vec::new(),
            active_scanlists: Vec::new(),
            restart_required: false,
            selection_mode_manual: false,
        }
    }

    #[test]
    fn snapshot_supersedes_earlier_events_and_later_events_follow_its_boundary() {
        let (sink, source) = telemetry_channel();
        let (mut boundary, side) = interface_channel(source);
        *side.gate.active.write().unwrap() = 1;
        boundary.changed(1);
        side.snapshots.send((1, "session".to_string())).unwrap();
        sink.send(TelemetryEvent::MsRegistration { issi: 1000001 });
        boundary.publish(runtime_state(), Vec::new(), 0);
        assert!(matches!(side.output.try_recv().unwrap(), ServerFrame::Snapshot { sequence: 1, .. }));
        assert!(side.output.try_recv().is_err());
        sink.send(TelemetryEvent::MsDeregistration { issi: 1000001 });
        boundary.publish(runtime_state(), Vec::new(), 0);
        assert!(matches!(side.output.try_recv().unwrap(), ServerFrame::Event { sequence: 2, .. }));
    }

    #[test]
    fn critical_overflow_invalidates_session_but_speech_overflow_is_lossy() {
        let (sink, source) = telemetry_channel();
        let (mut boundary, side) = interface_channel(source);
        boundary.changed(1);
        side.snapshots.send((1, "session".to_string())).unwrap();
        boundary.publish(runtime_state(), Vec::new(), 0);
        side.output.try_recv().unwrap();
        for _ in 0..257 {
            sink.send(TelemetryEvent::MsRegistration { issi: 1 });
        }
        boundary.publish(runtime_state(), Vec::new(), 0);
        assert!(side.gate.fault.load(Ordering::Acquire));
        side.gate.fault.store(false, Ordering::Release);
        while side.output.try_recv().is_ok() {}
        for _ in 0..257 {
            sink.send(TelemetryEvent::MsSpeechFrame {
                call_identifier: 1,
                timeslot: 1,
                sequence: 1,
                transmitting_party_ssi: None,
                frame_bits: 274,
                bad_frame: false,
                data: vec![0; 274],
            });
        }
        boundary.publish(runtime_state(), Vec::new(), 0);
        assert!(!side.gate.fault.load(Ordering::Acquire));
        assert_eq!(side.speech.len(), 2);
    }

    #[test]
    fn representative_payload_sizes() {
        let session = "00000000-0000-4000-8000-000000000001";
        for command in [
            ControlCommand::Management(ManagementCommand::GetState { handle: 1 }),
            ControlCommand::TnmmStatus {
                handle: 2,
                request: crate::tnmm::TnmmStatusRequest {
                    direct_mode: None,
                    dual_watch: None,
                    energy_economy_mode: None,
                },
            },
            ControlCommand::MsUplinkSpeech {
                call_identifier: 1,
                frame_bits: 274,
                data: (0..274).map(|i| (i % 2) as u8).collect(),
            },
        ] {
            let json = serde_json::to_string(&command).unwrap();
            let binary = bitcode::encode(&command);
            let envelope =
                serde_json::json!({"type":if matches!(command, ControlCommand::MsUplinkSpeech { .. }) { "speech" } else { "command" },
                    "session":session,"id":1,"payload":command})
                .to_string();
            println!(
                "{}: JSON body={} bitcode body={} JSON envelope={}",
                json.split(':').next().unwrap(),
                json.len(),
                binary.len(),
                envelope.len()
            );
        }
        let response = ControlResponse::Management(crate::management::ManagementResponse::State {
            handle: 3,
            state: Box::new(runtime_state()),
        });
        println!(
            "State: JSON body={} bitcode body={} JSON envelope={}",
            serde_json::to_vec(&response).unwrap().len(),
            bitcode::encode(&response).len(),
            serde_json::to_vec(&ServerFrame::Response {
                session: session.to_string(),
                id: 3,
                payload: response
            })
            .unwrap()
            .len()
        );
    }
}

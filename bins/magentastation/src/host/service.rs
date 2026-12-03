use super::{
    engine,
    ipc::{self, ToEngine},
    supervisor::Supervisor,
};
use crossbeam_channel::{Receiver, Sender, bounded};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};
use tetra_entities::net_control::ControlCommand;

pub const PROTOCOL: &str = "magentastation-host-v1";
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Management,
    Controller,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }
}

pub type ApiResult = Result<Value, ApiError>;

pub struct ApiRequest {
    pub session: String,
    pub op: String,
    pub args: Value,
    pub response: Sender<ApiResult>,
}

pub struct Peer {
    pub roles: HashSet<Role>,
    pub output: Sender<Value>,
    pub speech: Sender<(u64, Value)>,
    pub closed: Arc<AtomicBool>,
}

#[derive(Default)]
struct Hub {
    peers: HashMap<String, Peer>,
    owner: Option<(String, u64)>,
    next_lease: u64,
}

#[derive(Clone)]
pub struct Service {
    pub lifetime: String,
    pub supervisor: Supervisor,
    pub storage: Arc<Mutex<Value>>,
    pub requests: Sender<ApiRequest>,
    hub: Arc<Mutex<Hub>>,
    pub sequence: Arc<AtomicU64>,
    started: Instant,
    pub recording_dropped: Arc<AtomicU64>,
    pub recording_unknown: Arc<AtomicBool>,
}

impl Service {
    pub fn new(lifetime: String, supervisor: Supervisor, requests: Sender<ApiRequest>) -> Self {
        Self {
            lifetime,
            supervisor,
            requests,
            storage: Arc::new(Mutex::new(json!({"state":"unavailable","reason":"storage opening","heads":null}))),
            hub: Arc::new(Mutex::new(Hub::default())),
            sequence: Arc::default(),
            started: Instant::now(),
            recording_dropped: Arc::default(),
            recording_unknown: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn capabilities(&self) -> Value {
        json!({
            "protocol":PROTOCOL,"document_schema":1,"management":true,"controller_lease":true,
            "configuration_cas":true,"durable_history":true,"durable_outbox":true,
            "standard_sds_transfer_result":false,
            "sds_transfer_result_reason":"backend has no handle-correlated lower-layer transfer evidence",
            "speech_max_age_ms":120,"speech_queue_frames":2,
            "history_recording":"bounded_nonblocking","radio_clock":"received_downlink_only",
            "roles":["management","controller"],
            "limits":{"message_bytes":MAX_MESSAGE_BYTES,"sessions":16,"stages_per_session":1,"history_page":100}
        })
    }

    pub fn status(&self) -> Value {
        json!({
            "host_lifetime":self.lifetime,"storage":*self.storage.lock().unwrap(),
            "engine":self.supervisor.snapshot(),"controller":{"held":self.hub.lock().unwrap().owner.is_some()},
            "capabilities":self.capabilities()
        })
    }

    pub fn health(&self) -> Value {
        let engine = self.supervisor.snapshot();
        let age = engine
            .last_observation_ms
            .map(|observed| ipc::monotonic_ms().saturating_sub(observed));
        let unavailable = |reason: &str| json!({"value":null,"reason":reason,"age_ms":null});
        let rssi = engine
            .runtime
            .as_ref()
            .and_then(|state| state.get("rssi_dbfs"))
            .cloned()
            .unwrap_or(Value::Null);
        json!({
            "version":1,"host_lifetime":self.lifetime,
            "host":{"state":"running","uptime_ms":self.started.elapsed().as_millis() as u64},
            "storage":*self.storage.lock().unwrap(),"engine":engine,
            "measurements":{
                "disk_free_bytes":unavailable("platform disk-space probe unavailable"),
                "rss_bytes":unavailable("platform resident-memory probe unavailable"),
                "rx_sync":unavailable("no direct PHY synchronization measurement"),
                "rssi_dbfs":{"value":rssi,"reason":if rssi.is_null(){Some("not measured")}else{None},"age_ms":age}
            },
            "recording":{"dropped":self.recording_dropped.load(Ordering::Acquire),
                "unknown_tail":self.recording_unknown.load(Ordering::Acquire)},
            "tetra":{"registration":engine.runtime.as_ref().and_then(|state| state.get("registration_state")),
                "reason":if engine.runtime.is_none(){Some("engine state unavailable")}else{None}}
        })
    }

    pub fn add(&self, session: String, peer: Peer) -> Result<(), ApiError> {
        let mut hub = self.hub.lock().unwrap();
        if hub.peers.len() >= 16 {
            return Err(ApiError::new("busy", "session capacity reached"));
        }
        hub.peers.insert(session, peer);
        Ok(())
    }

    pub fn remove(&self, session: &str) {
        let removed_owner = {
            let mut hub = self.hub.lock().unwrap();
            hub.peers.remove(session);
            let owner = hub.owner.as_ref().is_some_and(|(owner, _)| owner == session);
            if owner {
                hub.owner = None;
            }
            owner
        };
        if removed_owner {
            let _ = self.supervisor.controller(0);
        }
    }

    pub fn authorized(&self, session: &str, role: Role) -> bool {
        self.hub
            .lock()
            .unwrap()
            .peers
            .get(session)
            .is_some_and(|peer| peer.roles.contains(&role) && !peer.closed.load(Ordering::Acquire))
    }

    pub fn acquire(&self, session: &str) -> ApiResult {
        if !self.authorized(session, Role::Controller) {
            return Err(ApiError::new("forbidden", "controller role is required"));
        }
        let engine = self.supervisor.snapshot();
        if engine.state != "ready" {
            return Err(ApiError::new("engine_unavailable", "a ready engine is required"));
        }
        let mut hub = self.hub.lock().unwrap();
        if let Some((owner, lease)) = &hub.owner {
            return if owner == session {
                Ok(json!({"lease":lease,"engine_generation":engine.generation}))
            } else {
                Err(ApiError::new("busy", "another session holds the RF controller lease"))
            };
        }
        hub.next_lease = hub
            .next_lease
            .checked_add(1)
            .filter(|v| *v != u64::MAX)
            .ok_or_else(|| ApiError::new("internal", "lease generation exhausted"))?;
        let lease = hub.next_lease;
        self.supervisor
            .controller(lease)
            .map_err(|error| ApiError::new("engine_unavailable", error))?;
        hub.owner = Some((session.into(), lease));
        Ok(json!({"lease":lease,"engine_generation":engine.generation}))
    }

    pub fn revoke(&self, reason: &str) {
        let owner = self.hub.lock().unwrap().owner.take();
        if let Some((session, lease)) = owner {
            self.direct(&session, "controller.revoked", json!({"lease":lease,"reason":reason}));
        }
        let _ = self.supervisor.controller(0);
    }

    fn check_lease(&self, session: &str, generation: u64, lease: u64) -> Result<(), ApiError> {
        let engine = self.supervisor.snapshot();
        if engine.state != "ready" || engine.generation != generation {
            return Err(ApiError::new("engine_unavailable", "stale or unavailable engine generation"));
        }
        if !self
            .hub
            .lock()
            .unwrap()
            .owner
            .as_ref()
            .is_some_and(|(owner, current)| owner == session && *current == lease && lease != 0)
        {
            return Err(ApiError::new("forbidden", "fresh controller lease is required"));
        }
        Ok(())
    }

    pub fn speech(&self, session: &str, generation: u64, lease: u64, payload: ControlCommand) -> Result<(), ApiError> {
        self.check_lease(session, generation, lease)?;
        if !matches!(payload, ControlCommand::MsUplinkSpeech { .. }) {
            return Err(ApiError::new("invalid_request", "speech frame requires MsUplinkSpeech"));
        }
        match &payload {
            ControlCommand::MsUplinkSpeech { frame_bits, data, .. }
                if *frame_bits == 274 && data.len() == 274 && data.iter().all(|bit| *bit <= 1) => {}
            _ => return Err(ApiError::new("invalid_request", "invalid 274-bit speech block")),
        }
        // Speech is deliberately lossy. No PTT/release command enters this lane.
        let _ = self.supervisor.speech(lease, payload);
        Ok(())
    }

    pub fn request(&self, session: String, op: String, args: Value) -> Result<Receiver<ApiResult>, ApiError> {
        let (response, receive) = bounded(1);
        let immediate = match op.as_str() {
            "host.status" => Some(Ok(self.status())),
            "host.health" | "health" => Some(Ok(self.health())),
            "radio.acquire" => Some(self.acquire(&session)),
            "radio.release" => {
                if self.hub.lock().unwrap().owner.as_ref().is_some_and(|(owner, _)| owner == &session) {
                    self.revoke("controller released lease");
                    Some(Ok(json!({"released":true})))
                } else {
                    Some(Err(ApiError::new("forbidden", "session does not own the controller lease")))
                }
            }
            "radio.command" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct CommandArgs {
                    engine_generation: u64,
                    lease: u64,
                    payload: ControlCommand,
                }
                let result = serde_json::from_value::<CommandArgs>(args.clone())
                    .map_err(|_| ApiError::new("invalid_request","invalid radio.command arguments"))
                    .and_then(|command| {
                        self.check_lease(&session, command.engine_generation, command.lease)?;
                        if engine::forbidden(&command.payload) {
                            return Err(ApiError::new("forbidden","use the revision-aware config or durable messages API"));
                        }
                        let command_id = uuid::Uuid::new_v4().to_string();
                        self.supervisor.send(ToEngine::Command {
                            lease:command.lease,id:format!("{session}:{command_id}"),payload:command.payload
                        }).map_err(|error|ApiError::new("engine_unavailable",error))?;
                        Ok(json!({"command_id":command_id,"state":"queued","engine_generation":command.engine_generation,"lease":command.lease}))
                    });
                Some(result)
            }
            _ => None,
        };
        if let Some(result) = immediate {
            response
                .send(result)
                .map_err(|_| ApiError::new("internal", "request receiver disappeared"))?;
            return Ok(receive);
        }
        if !self.authorized(&session, Role::Management) {
            return Err(ApiError::new("forbidden", "management role is required"));
        }
        self.requests
            .try_send(ApiRequest {
                session,
                op,
                args,
                response,
            })
            .map_err(|_| ApiError::new("busy", "management queue full or stopped"))?;
        Ok(receive)
    }

    pub fn broadcast(&self, event: &str, payload: Value) {
        let sequence = self.sequence.fetch_add(1, Ordering::AcqRel) + 1;
        let frame = json!({"type":"event","sequence":sequence,"event":event,"payload":payload});
        for peer in self.hub.lock().unwrap().peers.values() {
            if peer.output.try_send(frame.clone()).is_err() {
                peer.closed.store(true, Ordering::Release);
            }
        }
    }

    pub fn direct(&self, session: &str, event: &str, payload: Value) {
        let sequence = self.sequence.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(peer) = self.hub.lock().unwrap().peers.get(session)
            && peer
                .output
                .try_send(json!({"type":"event","sequence":sequence,"event":event,"payload":payload}))
                .is_err()
        {
            peer.closed.store(true, Ordering::Release);
        }
    }

    pub fn downlink(&self, voice: ipc::DownlinkSpeech) {
        if !ipc::fresh(voice.created_ms) {
            return;
        }
        let hub = self.hub.lock().unwrap();
        if let Some((session, lease)) = &hub.owner
            && voice.lease == *lease
            && let Some(peer) = hub.peers.get(session)
        {
            let _ = peer.speech.try_send((
                voice.created_ms,
                json!({
                    "type":"speech","engine_generation":self.supervisor.snapshot().generation,"lease":lease,"payload":voice.payload
                }),
            ));
        }
    }
}

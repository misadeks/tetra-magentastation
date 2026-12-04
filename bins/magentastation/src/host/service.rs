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

#[cfg(test)]
#[path = "service_tests.rs"]
mod tests;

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
    sequence: u64,
    ready: bool,
}

impl Peer {
    pub fn new(roles: HashSet<Role>, output: Sender<Value>, speech: Sender<(u64, Value)>, closed: Arc<AtomicBool>) -> Self {
        Self {
            roles,
            output,
            speech,
            closed,
            sequence: 0,
            ready: false,
        }
    }

    fn event(&mut self, event: &str, payload: Value) {
        if !self.ready {
            return;
        }
        let Some(sequence) = self.sequence.checked_add(1) else {
            self.closed.store(true, Ordering::Release);
            return;
        };
        self.sequence = sequence;
        if self
            .output
            .try_send(json!({"type":"event","sequence":sequence,"event":event,"payload":payload}))
            .is_err()
        {
            self.closed.store(true, Ordering::Release);
        }
    }
}

#[derive(Default)]
struct Hub {
    peers: HashMap<String, Peer>,
    owner: Option<(String, u64, u64)>,
    next_lease: u64,
}

#[derive(Clone)]
pub struct Service {
    pub lifetime: String,
    pub supervisor: Supervisor,
    pub storage: Arc<Mutex<Value>>,
    pub discovery: Arc<Mutex<Value>>,
    pub requests: Sender<ApiRequest>,
    hub: Arc<Mutex<Hub>>,
    started: Instant,
    pub recording_dropped: Arc<AtomicU64>,
    pub recording_unknown: Arc<AtomicBool>,
    pub resources: Arc<Mutex<super::metrics::Resources>>,
    pub recording_max_delay_ms: Arc<AtomicU64>,
    pub recording_commit_ms: Arc<AtomicU64>,
    pub recording_deadline_overruns: Arc<AtomicU64>,
    bootstrap: Arc<Value>,
}

impl Service {
    pub fn new(lifetime: String, supervisor: Supervisor, requests: Sender<ApiRequest>, database: &std::path::Path) -> Self {
        Self {
            lifetime,
            supervisor,
            requests,
            storage: Arc::new(Mutex::new(json!({"state":"unavailable","reason":"storage opening","heads":null}))),
            discovery: Arc::new(Mutex::new(json!({"state":"disabled","reason":"listener not initialized"}))),
            hub: Arc::new(Mutex::new(Hub::default())),
            started: Instant::now(),
            recording_dropped: Arc::default(),
            recording_unknown: Arc::new(AtomicBool::new(true)),
            resources: Arc::new(Mutex::new(super::metrics::Resources::collect(database))),
            recording_max_delay_ms: Arc::default(),
            recording_commit_ms: Arc::default(),
            recording_deadline_overruns: Arc::default(),
            bootstrap: Arc::new(json!({"hardware":{"configured":false,"device":null,"reason":"host bootstrap not loaded"}})),
        }
    }

    pub fn configure_bootstrap(&mut self, config: &tetra_station::bootstrap::HostConfig) {
        let hardware = match &config.device {
            None => json!({"configured":false,"device":null,"reason":"host TOML has no device configuration"}),
            Some(device) => {
                let soapy = device.soapysdr.as_ref().map(|soapy| {
                    json!({
                        "sample_rate":soapy.sample_rate,"ppm_error":soapy.ppm_error,
                        "rx_channel":soapy.rx_channel,"tx_channel":soapy.tx_channel,
                        "rx_antenna":soapy.rx_antenna,"tx_antenna":soapy.tx_antenna,
                        "rx_gains":soapy.rx_gains,"tx_gains":soapy.tx_gains,
                        "selector_configured":soapy.selector.as_ref().is_some_and(|selector| !selector.is_empty())
                    })
                });
                let fallback = tetra_station::TargetProfile::default();
                let reason = if device.backend == tetra_config::magentastation::PhyBackend::SoapySdr && config.radio_limits.is_none() {
                    Some("host radio_limits are required before using a real SDR".into())
                } else {
                    tetra_station::compiler::validate_device(device, config.radio_limits.as_ref().unwrap_or(&fallback))
                        .err()
                        .map(|error| error.to_string())
                };
                json!({"configured":true,"device":{"backend":device.backend,"soapysdr":soapy},"reason":reason})
            }
        };
        self.bootstrap = Arc::new(json!({
            "schema_version":config.schema_version,"bind":config.management.bind,"port":config.management.port,
            "editor_enabled":config.management.editor_enabled,"authentication_configured":config.management.token_file.is_some(),
            "tls_configured":config.management.tls.is_some(),"hardware":hardware,
            "radio_limits":config.radio_limits
        }));
    }

    pub fn capabilities(&self) -> Value {
        json!({
            "protocol":PROTOCOL,"document_schema":tetra_station::model::DOCUMENT_VERSION,"management":true,"controller_lease":true,
            "primitive_catalog":tetra_entities::management::MS_INTERFACE_SCHEMA_VERSION,
            "configuration_cas":true,"durable_history":true,"durable_outbox":true,
            "shared_contacts":true,"address_book_schema":1,
            "standard_sds_transfer_result":false,
            "sds_remote_report_correlation":false,
            "sds_transfer_result_reason":"backend has no handle-correlated lower-layer transfer evidence",
            "speech_max_age_ms":120,"speech_queue_frames":2,
            "history_recording":"bounded_nonblocking","radio_clock":"received_downlink_only",
            "event_sequence_scope":"session","request_id_format":"increasing_decimal_u64",
            "roles":["management","controller"],
            "limits":{"message_bytes":MAX_MESSAGE_BYTES,"sessions":16,"stages_per_session":1,"history_page":100}
        })
    }

    pub fn status(&self) -> Value {
        let engine = self.supervisor.snapshot();
        let held = self
            .hub
            .lock()
            .unwrap()
            .owner
            .as_ref()
            .is_some_and(|(_, _, generation)| *generation == engine.generation && engine.state == "ready");
        self.status_with_engine(engine, held)
    }

    fn status_with_engine(&self, engine: super::supervisor::EngineState, held: bool) -> Value {
        json!({
            "host_lifetime":self.lifetime,"storage":*self.storage.lock().unwrap(),
            "discovery":*self.discovery.lock().unwrap(),
            "engine":engine,"controller":{"held":held},
            "hardware":self.bootstrap["hardware"],
            "capabilities":self.capabilities()
        })
    }

    pub fn health(&self) -> Value {
        let engine = self.supervisor.snapshot();
        let age = engine
            .last_observation_ms
            .map(|observed| ipc::monotonic_ms().saturating_sub(observed));
        let unavailable = |reason: &str| json!({"value":null,"reason":reason,"age_ms":null});
        let resources = self.resources.lock().unwrap().clone();
        let rssi = engine
            .runtime
            .as_ref()
            .and_then(|state| state.get("rssi_dbfs"))
            .cloned()
            .unwrap_or(Value::Null);
        json!({
            "version":1,"host_lifetime":self.lifetime,
            "discovery":*self.discovery.lock().unwrap(),
            "host":{"state":"running","uptime_ms":self.started.elapsed().as_millis() as u64},
            "storage":*self.storage.lock().unwrap(),"engine":engine,
            "measurements":{
                "disk_free_bytes":resources.disk_free.json(),
                "rss_bytes":resources.host_rss.json(),
                "rx_sync":unavailable("no direct PHY synchronization measurement"),
                "rssi_dbfs":{"value":rssi,"reason":if rssi.is_null(){Some("not measured")}else{None},"age_ms":age}
            },
            "recording":{"dropped":self.recording_dropped.load(Ordering::Acquire),
                "unknown_tail":self.recording_unknown.load(Ordering::Acquire),
                "deadline_ms":250,"max_observed_delay_ms":self.recording_max_delay_ms.load(Ordering::Acquire),
                "max_commit_ms":self.recording_commit_ms.load(Ordering::Acquire),
                "deadline_overruns":self.recording_deadline_overruns.load(Ordering::Acquire)},
            "resources":{"management_queue_depth":self.requests.len(),"management_queue_capacity":32,"max_sessions":16},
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

    pub fn bootstrap(&self, session: &str) -> ApiResult {
        let mut hub = self.hub.lock().unwrap();
        let engine = self.supervisor.snapshot();
        let held = hub
            .owner
            .as_ref()
            .is_some_and(|(_, _, generation)| *generation == engine.generation && engine.state == "ready");
        let status = self.status_with_engine(engine, held);
        let health = self.health();
        let peer = hub
            .peers
            .get_mut(session)
            .ok_or_else(|| ApiError::new("unauthorized", "session is no longer available"))?;
        if peer.ready {
            return Err(ApiError::new("conflict", "session snapshot was already published"));
        }
        peer.ready = true;
        Ok(json!({"type":"snapshot","sequence":peer.sequence,"status":status,"health":health}))
    }

    pub fn remove(&self, session: &str) {
        let mut hub = self.hub.lock().unwrap();
        hub.peers.remove(session);
        if hub.owner.as_ref().is_some_and(|(owner, _, _)| owner == session) {
            let _ = self.supervisor.controller(0);
            hub.owner = None;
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
        if hub
            .owner
            .as_ref()
            .is_some_and(|(_, _, generation)| *generation != engine.generation)
        {
            if let Some((owner, lease, _)) = hub.owner.take()
                && let Some(peer) = hub.peers.get_mut(&owner)
            {
                peer.event("controller.revoked", json!({"lease":lease,"reason":"engine generation changed"}));
            }
            self.supervisor
                .controller(0)
                .map_err(|error| ApiError::new("engine_unavailable", error))?;
        }
        if let Some((owner, lease, _)) = &hub.owner {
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
            .controller_for(engine.generation, lease)
            .map_err(|error| ApiError::new("engine_unavailable", error))?;
        hub.owner = Some((session.into(), lease, engine.generation));
        Ok(json!({"lease":lease,"engine_generation":engine.generation}))
    }

    pub fn revoke(&self, reason: &str) {
        let mut hub = self.hub.lock().unwrap();
        if let Some((session, lease, _)) = hub.owner.take()
            && let Some(peer) = hub.peers.get_mut(&session)
        {
            peer.event("controller.revoked", json!({"lease":lease,"reason":reason}));
        }
        let _ = self.supervisor.controller(0);
    }

    pub fn revoke_generation(&self, generation: u64, reason: &str) {
        let mut hub = self.hub.lock().unwrap();
        if hub
            .owner
            .as_ref()
            .is_some_and(|(_, _, owner_generation)| *owner_generation == generation)
        {
            if let Some((session, lease, _)) = hub.owner.take()
                && let Some(peer) = hub.peers.get_mut(&session)
            {
                peer.event("controller.revoked", json!({"lease":lease,"reason":reason}));
            }
            let _ = self.supervisor.controller_for(generation, 0);
        }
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
            .is_some_and(|(owner, current, owner_generation)| {
                owner == session && *current == lease && lease != 0 && *owner_generation == generation
            })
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
        let _ = self.supervisor.speech(generation, lease, payload);
        Ok(())
    }

    pub fn request(&self, session: String, op: String, args: Value) -> Result<Receiver<ApiResult>, ApiError> {
        let (response, receive) = bounded(1);
        let immediate = match op.as_str() {
            "host.bootstrap" => Some(if args.as_object().is_some_and(|args| args.is_empty()) {
                Ok((*self.bootstrap).clone())
            } else {
                Err(ApiError::new("invalid_request", "host.bootstrap requires an empty argument object"))
            }),
            "host.status" => Some(Ok(self.status())),
            "host.health" | "health" => Some(Ok(self.health())),
            "radio.acquire" => Some(self.acquire(&session)),
            "radio.release" => {
                if self
                    .hub
                    .lock()
                    .unwrap()
                    .owner
                    .as_ref()
                    .is_some_and(|(owner, _, _)| owner == &session)
                {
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
                            return Err(ApiError::new("forbidden","use revision-aware config, operator.update with stable IDs, or durable messages"));
                        }
                        let command_id = uuid::Uuid::new_v4().to_string();
                        self.supervisor                        .send_for(command.engine_generation,ToEngine::Command {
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
        let mut hub = self.hub.lock().unwrap();
        for peer in hub.peers.values_mut() {
            peer.event(event, payload.clone());
        }
        self.revoke_closed_owner(&mut hub);
    }

    pub fn direct(&self, session: &str, event: &str, payload: Value) {
        let mut hub = self.hub.lock().unwrap();
        if let Some(peer) = hub.peers.get_mut(session) {
            peer.event(event, payload);
        }
        self.revoke_closed_owner(&mut hub);
    }

    fn revoke_closed_owner(&self, hub: &mut Hub) {
        if hub
            .owner
            .as_ref()
            .is_some_and(|(session, _, _)| hub.peers.get(session).is_none_or(|peer| peer.closed.load(Ordering::Acquire)))
        {
            let _ = self.supervisor.controller(0);
            hub.owner = None;
        }
    }

    pub fn downlink(&self, voice: ipc::DownlinkSpeech) {
        let engine = self.supervisor.snapshot();
        if !ipc::fresh(voice.created_ms) || voice.engine_generation != engine.generation || engine.state != "ready" {
            return;
        }
        let hub = self.hub.lock().unwrap();
        if let Some((session, lease, generation)) = &hub.owner
            && voice.lease == *lease
            && voice.engine_generation == *generation
            && let Some(peer) = hub.peers.get(session)
        {
            let _ = peer.speech.try_send((
                voice.created_ms,
                json!({
                    "type":"speech","engine_generation":voice.engine_generation,"lease":lease,"payload":voice.payload
                }),
            ));
        }
    }
}

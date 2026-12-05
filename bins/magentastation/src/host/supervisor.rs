use super::ipc::{self, Authenticate, DownlinkSpeech, Fence, FromEngine, Speech, ToEngine};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io,
    net::{Shutdown, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tetra_entities::net_control::ControlCommand;

#[derive(Clone, Debug)]
pub struct Target {
    pub revision: Value,
    pub engine_toml: String,
    pub settings: Value,
    pub network_duplex: Vec<tetra_station::NetworkDuplex>,
    pub frequency_limits: (u32, u32),
    pub warnings: Vec<String>,
    pub operation_id: String,
    pub intent: Option<tetra_entities::net_control::channel::HostOperatorIntent>,
    pub radio_authentication: Option<tetra_station::bootstrap::RadioAuthenticationConfig>,
}

#[derive(Clone, Debug)]
pub struct Activation {
    pub operation_id: String,
    pub identity: ipc::EngineIdentity,
}

impl Target {
    fn activation(&self) -> Activation {
        Activation {
            operation_id: self.operation_id.clone(),
            identity: ipc::EngineIdentity {
                revision: self.revision.clone(),
                operation_id: self.operation_id.clone(),
            },
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EngineState {
    pub state: String,
    pub generation: u64,
    pub process_id: Option<u32>,
    pub reason: Option<String>,
    pub active: Option<Value>,
    pub applying: Option<Value>,
    pub backend: Option<String>,
    pub runtime: Option<Value>,
    pub calls: Vec<Value>,
    pub pending_originations: usize,
    pub restarts: u32,
    pub last_observation_ms: Option<u64>,
    pub last_active: Option<Value>,
    pub operator_state: Option<Value>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub loaded_settings: Option<Arc<Value>>,
}

impl EngineState {
    pub fn matches_settings(&self, settings: &Value) -> bool {
        self.state == "ready" && self.loaded_settings.as_deref() == Some(settings)
    }
}

pub enum Notice {
    Ready {
        target: Target,
        generation: u64,
    },
    Event {
        generation: u64,
        event: FromEngine,
    },
    Interrupted {
        generation: u64,
        reason: String,
        terminal: bool,
        activation: Option<Activation>,
    },
}

enum Action {
    Start(Target, Sender<Result<(), String>>),
    Metadata(Target, Sender<Result<(), String>>),
    Quiesce {
        allow_disruption: bool,
        response: Sender<Result<(), String>>,
    },
    Intent {
        intent: tetra_entities::net_control::channel::HostOperatorIntent,
        response: Sender<Result<(), String>>,
    },
    Stop(Sender<Result<(), String>>),
}

#[derive(Clone)]
pub struct Supervisor {
    pub state: Arc<Mutex<EngineState>>,
    actions: Sender<Action>,
    control: Sender<(u64, ToEngine)>,
    speech: Sender<(u64, Speech)>,
    emergency: Arc<AtomicBool>,
}

struct Process {
    child: Child,
    writer: Sender<ToEngine>,
    voice: Sender<Speech>,
    events: Receiver<Result<FromEngine, String>>,
    target: Target,
    control_stream: TcpStream,
    speech_stream: TcpStream,
    stopping_at: Option<Instant>,
    started_at: Instant,
    child_ready: bool,
    stop_admission: Option<(String, Sender<Result<(), String>>)>,
    intents: std::collections::HashMap<String, PendingIntent>,
}

struct PendingIntent {
    response: Sender<Result<(), String>>,
    intent: tetra_entities::net_control::channel::HostOperatorIntent,
}

pub(super) fn notify_ready(
    state: &Mutex<EngineState>,
    target: &Target,
    generation: u64,
    backend: &str,
    notices: &Sender<Notice>,
) -> Result<(), String> {
    let mut snapshot = state.lock().unwrap();
    if snapshot.generation != generation || snapshot.state != "starting" {
        return Err("radio startup reply is no longer current".into());
    }
    snapshot.backend = Some(backend.into());
    drop(snapshot);
    notices
        .try_send(Notice::Ready {
            target: target.clone(),
            generation,
        })
        .map_err(|_| "host recorder unavailable at engine initialization".into())
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.control_stream.shutdown(Shutdown::Both);
        let _ = self.speech_stream.shutdown(Shutdown::Both);
        match self.child.try_wait() {
            Ok(Some(_)) => {}
            _ => {
                let _ = self.child.kill();
            }
        }
        let _ = self.child.wait();
    }
}

fn accept(listener: &TcpListener, child: &mut Child, fence: &Fence, token: &str, lane: &str) -> Result<TcpStream, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().map_err(|e| e.to_string())?.is_some() {
            return Err("engine exited before IPC bootstrap".into());
        }
        if Instant::now() >= deadline {
            return Err("engine IPC bootstrap timed out".into());
        }
        match listener.accept() {
            Ok((mut stream, peer)) => {
                if !peer.ip().is_loopback() {
                    continue;
                }
                stream.set_nonblocking(false).map_err(|e| e.to_string())?;
                stream.set_nodelay(true).map_err(|e| e.to_string())?;
                stream
                    .set_read_timeout(Some(Duration::from_millis(250)))
                    .map_err(|e| e.to_string())?;
                stream
                    .set_write_timeout(Some(Duration::from_millis(250)))
                    .map_err(|e| e.to_string())?;
                let auth = ipc::read::<Authenticate>(&mut stream, fence);
                if !auth.is_ok_and(|auth| auth.token == token && auth.lane == lane) {
                    continue;
                }
                stream.set_read_timeout(None).map_err(|e| e.to_string())?;
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(2)),
            Err(error) => return Err(error.to_string()),
        }
    }
}

fn spawn(
    target: Target,
    fence: Fence,
    voice_out: Sender<DownlinkSpeech>,
    logging: &tetra_station::bootstrap::LoggingConfig,
) -> Result<Process, String> {
    let control = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let speech = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let token = uuid::Uuid::new_v4().to_string();
    let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .arg("--engine")
        .env(
            "MAGENTASTATION_ENGINE_CONTROL",
            control.local_addr().map_err(|e| e.to_string())?.to_string(),
        )
        .env(
            "MAGENTASTATION_ENGINE_SPEECH",
            speech.local_addr().map_err(|e| e.to_string())?.to_string(),
        )
        .env("MAGENTASTATION_ENGINE_TOKEN", &token)
        .env(
            "MAGENTASTATION_ENGINE_FENCE",
            serde_json::to_string(&fence).map_err(|e| e.to_string())?,
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let mut stream = accept(&control, &mut child, &fence, &token, "control")?;
        let voice = accept(&speech, &mut child, &fence, &token, "speech")?;
        ipc::write(
            &mut stream,
            &fence,
            &ToEngine::Initialize {
                engine_toml: target.engine_toml.clone(),
                network_duplex: target
                    .network_duplex
                    .iter()
                    .map(|network| ipc::NetworkDuplex {
                        mcc: network.mcc,
                        mnc: network.mnc,
                        overrides: network.overrides.iter().map(|(index, hz)| (*index, *hz)).collect(),
                    })
                    .collect(),
                frequency_limits: target.frequency_limits,
                intent: target.intent.clone(),
                identity: ipc::EngineIdentity {
                    revision: target.revision.clone(),
                    operation_id: target.operation_id.clone(),
                },
                logging: logging.clone(),
                radio_authentication: target.radio_authentication.clone(),
            },
        )
        .map_err(|e| e.to_string())?;
        Ok::<_, String>((stream, voice))
    })();
    let (stream, voice) = match result {
        Ok(streams) => streams,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
    };
    let (writer, writes) = bounded::<ToEngine>(64);
    let (voice_tx, voice_rx) = bounded::<Speech>(2);
    let (events_tx, events) = bounded(512);
    let mut read_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let read_fence = fence.clone();
    let event_tx = events_tx.clone();
    thread::spawn(move || {
        loop {
            let event = ipc::read::<FromEngine>(&mut read_stream, &read_fence).map_err(|e| e.to_string());
            let failed = event.is_err();
            if event_tx.send_timeout(event, Duration::from_millis(100)).is_err() || failed {
                break;
            }
        }
        let _ = read_stream.shutdown(Shutdown::Both);
    });
    let mut write_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let write_fence = fence.clone();
    thread::spawn(move || {
        while let Ok(command) = writes.recv() {
            if let Err(error) = ipc::write(&mut write_stream, &write_fence, &command) {
                let _ = events_tx.try_send(Err(format!("critical engine IPC write failed: {error}")));
                break;
            }
        }
        let _ = write_stream.shutdown(Shutdown::Both);
    });
    let mut voice_read = voice.try_clone().map_err(|e| e.to_string())?;
    let voice_fence = fence.clone();
    thread::spawn(move || {
        while let Ok(voice) = ipc::read::<DownlinkSpeech>(&mut voice_read, &voice_fence) {
            if ipc::fresh(voice.created_ms) {
                let _ = voice_out.try_send(voice);
            }
        }
        let _ = voice_read.shutdown(Shutdown::Both);
    });
    let mut voice_write = voice.try_clone().map_err(|e| e.to_string())?;
    thread::spawn(move || {
        while let Ok(voice) = voice_rx.recv() {
            if ipc::fresh(voice.created_ms) && ipc::write(&mut voice_write, &fence, &voice).is_err() {
                break;
            }
        }
        let _ = voice_write.shutdown(Shutdown::Both);
    });
    Ok(Process {
        child,
        writer,
        voice: voice_tx,
        events,
        target,
        control_stream: stream,
        speech_stream: voice,
        stopping_at: None,
        started_at: Instant::now(),
        child_ready: false,
        stop_admission: None,
        intents: Default::default(),
    })
}

impl Supervisor {
    pub fn spawn(
        host_lifetime: String,
        running: Arc<AtomicBool>,
        max_restarts: u32,
        restart_delay_ms: u64,
        init_timeout_ms: u64,
        logging: tetra_station::bootstrap::LoggingConfig,
    ) -> (Self, Receiver<Notice>, Receiver<DownlinkSpeech>, thread::JoinHandle<()>) {
        let (actions, action_rx) = bounded(8);
        let (control, controls) = bounded::<(u64, ToEngine)>(64);
        let (speech, voices) = bounded::<(u64, Speech)>(2);
        let (notices, notice_rx) = bounded(1024);
        let (voice_out, voice_rx) = bounded(2);
        let state = Arc::new(Mutex::new(EngineState {
            state: "stopped".into(),
            ..Default::default()
        }));
        let emergency = Arc::new(AtomicBool::new(false));
        let this = Self {
            state: state.clone(),
            actions,
            control,
            speech,
            emergency: emergency.clone(),
        };
        let worker = thread::spawn(move || {
            let mut process: Option<Process> = None;
            let mut desired: Option<Target> = None;
            let mut replacement: Option<Target> = None;
            let mut lease = 0;
            let mut generation = 0u64;
            let mut faults = 0u32;
            let mut restart_at = None;
            loop {
                let live = running.load(Ordering::Acquire);
                if !live {
                    desired = None;
                    replacement = None;
                    if let Some(process) = &mut process {
                        if process.stopping_at.is_none() {
                            let _ = process.writer.try_send(ToEngine::Controller { lease: 0 });
                            let _ = process.writer.try_send(ToEngine::Stop);
                            process.stopping_at = Some(Instant::now());
                            state.lock().unwrap().state = "stopping".into();
                        }
                    } else {
                        break;
                    }
                }
                for action in action_rx.try_iter() {
                    match action {
                        Action::Start(target, response) if live => {
                            faults = 0;
                            restart_at = None;
                            desired = Some(target.clone());
                            replacement = Some(target.clone());
                            state.lock().unwrap().applying = Some(json!({
                                "revision":target.revision,"operation_id":target.operation_id,"state":"applying"
                            }));
                            if let Some(process) = &mut process {
                                let _ = process.writer.try_send(ToEngine::Controller { lease: 0 });
                                let _ = process.writer.try_send(ToEngine::Stop);
                                process.stopping_at = Some(Instant::now());
                                state.lock().unwrap().state = "stopping".into();
                            }
                            let _ = response.send(Ok(()));
                        }
                        Action::Stop(response) => {
                            desired = None;
                            replacement = None;
                            state.lock().unwrap().applying = None;
                            if let Some(process) = &mut process {
                                let _ = process.writer.try_send(ToEngine::Controller { lease: 0 });
                                let _ = process.writer.try_send(ToEngine::Stop);
                                process.stopping_at = Some(Instant::now());
                                state.lock().unwrap().state = "stopping".into();
                            } else {
                                let mut snapshot = state.lock().unwrap();
                                snapshot.state = "stopped".into();
                                snapshot.active = None;
                            }
                            let _ = response.send(Ok(()));
                        }
                        Action::Intent { intent, response } => {
                            if let Some(process) = &mut process {
                                if process.stopping_at.is_some() {
                                    let _ = response.send(Err(
                                        "engine replacement pending; saved intent will be installed on next engine".into()
                                    ));
                                    continue;
                                }
                                let id = uuid::Uuid::new_v4().to_string();
                                if process.intents.len() < 8
                                    && process
                                        .writer
                                        .try_send(ToEngine::Intent {
                                            id: id.clone(),
                                            intent: intent.clone(),
                                        })
                                        .is_ok()
                                {
                                    process.intents.insert(id, PendingIntent { response, intent });
                                } else {
                                    let _ = response.send(Err("host intent IPC unavailable".into()));
                                }
                            } else {
                                let _ = response.send(Err("engine is not available".into()));
                            }
                        }
                        Action::Quiesce {
                            allow_disruption,
                            response,
                        } => {
                            if let Some(process) = &mut process {
                                if process.stop_admission.is_some() || process.stopping_at.is_some() {
                                    let _ = response.send(Err("another engine stop is pending".into()));
                                    continue;
                                }
                                let id = uuid::Uuid::new_v4().to_string();
                                if process
                                    .writer
                                    .try_send(ToEngine::PrepareStop {
                                        id: id.clone(),
                                        allow_disruption,
                                    })
                                    .is_ok()
                                {
                                    process.stop_admission = Some((id, response));
                                } else {
                                    let _ = response.send(Err("stop-admission IPC unavailable".into()));
                                }
                            } else {
                                let _ = response.send(Ok(()));
                            }
                        }
                        Action::Metadata(target, response) => {
                            let mut snapshot = state.lock().unwrap();
                            if snapshot.matches_settings(&target.settings) {
                                if let Some(active) = snapshot.active.as_mut() {
                                    active["revision"] = target.revision.clone();
                                }
                                snapshot.last_active = snapshot.active.clone();
                                snapshot.applying = None;
                                desired = Some(target);
                                let _ = response.send(Ok(()));
                            } else {
                                let _ = response.send(Err(
                                    "metadata publication requires a live engine with unchanged radio settings".into()
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                for _ in 0..64 {
                    let Ok((command_generation, command)) = controls.try_recv() else {
                        break;
                    };
                    if command_generation != generation {
                        if let ToEngine::Command { id, .. } | ToEngine::Submit { id, .. } = command {
                            let _ = notices.try_send(Notice::Event {
                                generation,
                                event: FromEngine::Rejected {
                                    id,
                                    code: "stale_engine_generation".into(),
                                },
                            });
                        }
                        continue;
                    }
                    if let ToEngine::Controller { lease: new_lease } = &command {
                        lease = *new_lease;
                    }
                    if let Some(process) = &process {
                        if process.stopping_at.is_none() && process.writer.try_send(command).is_err() {
                            state.lock().unwrap().reason = Some("critical engine command queue overflow".into());
                            let _ = process.control_stream.shutdown(Shutdown::Both);
                        }
                    } else if let ToEngine::Command { id, .. } | ToEngine::Submit { id, .. } = command {
                        let _ = notices.try_send(Notice::Event {
                            generation,
                            event: FromEngine::Rejected {
                                id,
                                code: "engine_unavailable".into(),
                            },
                        });
                    }
                }
                while let Ok((voice_generation, voice)) = voices.try_recv() {
                    if voice_generation == generation
                        && ipc::fresh(voice.created_ms)
                        && let Some(process) = &process
                    {
                        let _ = process.voice.try_send(voice);
                    }
                }
                let mut ended: Option<String> = None;
                if emergency.swap(false, Ordering::AcqRel) && process.is_some() {
                    ended = Some("critical control delivery failed; RF authority revoked".into());
                }
                let mut expected = false;
                if let Some(process) = &mut process {
                    for _ in 0..512 {
                        let Ok(event) = process.events.try_recv() else { break };
                        let event = match event {
                            Ok(event) => event,
                            Err(error) => {
                                ended = Some(error);
                                break;
                            }
                        };
                        match &event {
                            FromEngine::Ready { backend, identity }
                                if process.stopping_at.is_none()
                                    && !process.child_ready
                                    && identity.revision == process.target.revision
                                    && identity.operation_id == process.target.operation_id =>
                            {
                                process.child_ready = true;
                                if let Err(reason) = notify_ready(&state, &process.target, generation, backend, &notices) {
                                    ended = Some(reason);
                                }
                            }
                            FromEngine::Frame {
                                payload:
                                    tetra_entities::ms_interface::ServerFrame::Snapshot {
                                        state: runtime,
                                        calls,
                                        pending_originations,
                                        ..
                                    },
                            } => {
                                let mut snapshot = state.lock().unwrap();
                                snapshot.runtime = serde_json::to_value(runtime).ok();
                                snapshot.calls = calls.iter().filter_map(|call| serde_json::to_value(call).ok()).collect();
                                snapshot.pending_originations = *pending_originations;
                                snapshot.last_observation_ms = Some(ipc::monotonic_ms());
                            }
                            FromEngine::IntentOutcome { id, accepted, reason } => {
                                if let Some(pending) = process.intents.remove(id) {
                                    if pending
                                        .response
                                        .send(if *accepted {
                                            Ok(())
                                        } else {
                                            Err(reason.clone().unwrap_or_else(|| "MM rejected intent".into()))
                                        })
                                        .is_err()
                                    {
                                        ended = Some("radio replied after the host stopped waiting; result is unknown".into());
                                        break;
                                    }
                                    if *accepted && let Some(target) = desired.as_mut() {
                                        target.intent = Some(pending.intent);
                                    }
                                }
                            }
                            FromEngine::StopAdmission { id, accepted, reason } => {
                                if let Some((expected_id, response)) = process.stop_admission.take() {
                                    if expected_id == *id {
                                        if *accepted {
                                            process.stopping_at = Some(Instant::now());
                                            state.lock().unwrap().state = "stopping".into();
                                            let _ = response.send(Ok(()));
                                        } else {
                                            let _ = response.send(Err(reason.clone().unwrap_or_else(|| "radio denied restart".into())));
                                        }
                                    } else {
                                        ended = Some("uncorrelated stop-admission reply".into());
                                    }
                                }
                            }
                            FromEngine::OperatorSnapshot { state: operator_state } => {
                                state.lock().unwrap().operator_state = Some(operator_state.clone());
                            }
                            FromEngine::Ready { .. } if process.stopping_at.is_none() => {
                                ended = Some("radio started with a different operation or saved revision".into());
                            }
                            FromEngine::Fault { reason } => {
                                ended = Some(reason.clone());
                            }
                            _ => {}
                        }
                        if notices.try_send(Notice::Event { generation, event }).is_err() {
                            ended = Some("host recording/event queue overflow; unknown tail".into());
                            break;
                        }
                    }
                    if let Some(stopped) = process.stopping_at {
                        if stopped.elapsed() > Duration::from_secs(2) {
                            ended = Some("bounded engine shutdown deadline".into());
                        }
                    } else if !process.child_ready && process.started_at.elapsed() > Duration::from_millis(init_timeout_ms) {
                        ended = Some("engine initialization deadline expired".into());
                    }
                    match process.child.try_wait() {
                        Ok(Some(status)) => {
                            ended.get_or_insert_with(|| format!("engine exited: {status}"));
                        }
                        Ok(None) => {}
                        Err(error) => {
                            ended = Some(error.to_string());
                        }
                    }
                    expected = process.stopping_at.is_some();
                }
                if let Some(reason) = ended {
                    let old_generation = generation;
                    let activation = process.as_ref().map(|process| process.target.activation());
                    let terminal = !expected && live && faults.saturating_add(1) > max_restarts;
                    process = None;
                    lease = 0;
                    let mut snapshot = state.lock().unwrap();
                    snapshot.active = None;
                    snapshot.process_id = None;
                    snapshot.runtime = None;
                    snapshot.operator_state = None;
                    snapshot.warnings.clear();
                    snapshot.loaded_settings = None;
                    snapshot.calls.clear();
                    snapshot.pending_originations = 0;
                    snapshot.state = if expected { "stopped" } else { "fault" }.into();
                    snapshot.reason = if expected { None } else { Some(reason.clone()) };
                    let _ = notices.try_send(Notice::Interrupted {
                        generation: old_generation,
                        reason: reason.clone(),
                        terminal,
                        activation,
                    });
                    if !expected && live {
                        faults = faults.saturating_add(1);
                        snapshot.restarts = snapshot.restarts.saturating_add(1);
                        if faults <= max_restarts {
                            replacement = desired.clone();
                            if let Some(target) = &desired {
                                snapshot.applying =
                                    Some(json!({"revision":target.revision,"operation_id":target.operation_id,"state":"restarting"}));
                            }
                            restart_at = Some(Instant::now() + Duration::from_millis(restart_delay_ms.saturating_mul(u64::from(faults))));
                        } else {
                            replacement = None;
                            snapshot.applying = None;
                        }
                    }
                }
                if process.is_none()
                    && live
                    && restart_at.is_none_or(|time| Instant::now() >= time)
                    && let Some(target) = replacement.take()
                {
                    generation = match generation.checked_add(1) {
                        Some(value) => value,
                        None => break,
                    };
                    let mut snapshot = state.lock().unwrap();
                    snapshot.state = "starting".into();
                    snapshot.generation = generation;
                    snapshot.active = None;
                    drop(snapshot);
                    let activation = target.activation();
                    match spawn(
                        target,
                        Fence {
                            host_lifetime: host_lifetime.clone(),
                            engine_generation: generation,
                        },
                        voice_out.clone(),
                        &logging,
                    ) {
                        Ok(child) => {
                            state.lock().unwrap().process_id = Some(child.child.id());
                            let _ = child.writer.try_send(ToEngine::Controller { lease });
                            process = Some(child);
                        }
                        Err(reason) => {
                            let mut snapshot = state.lock().unwrap();
                            snapshot.state = "fault".into();
                            snapshot.reason = Some(reason.clone());
                            snapshot.applying = None;
                            let _ = notices.try_send(Notice::Interrupted {
                                generation,
                                reason,
                                terminal: true,
                                activation: Some(activation),
                            });
                            // Bootstrap failures require explicit retry; never spin on a bad device/config.
                        }
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
        });
        (this, notice_rx, voice_rx, worker)
    }

    pub fn snapshot(&self) -> EngineState {
        self.state.lock().unwrap().clone()
    }

    pub fn publish_ready(&self, target: &Target, generation: u64) -> Option<Value> {
        let mut snapshot = self.state.lock().unwrap();
        if snapshot.generation != generation
            || snapshot.state != "starting"
            || !snapshot.applying.as_ref().is_some_and(|applying| {
                applying["operation_id"].as_str() == Some(target.operation_id.as_str()) && applying["revision"] == target.revision
            })
        {
            return None;
        }
        let active = json!({
            "revision":target.revision,"engine_loaded_revision":target.revision,
            "engine_generation":generation,"initialized_ms":ipc::monotonic_ms()
        });
        snapshot.active = Some(active.clone());
        snapshot.last_active = snapshot.active.clone();
        snapshot.loaded_settings = Some(Arc::new(target.settings.clone()));
        snapshot.warnings = target.warnings.clone();
        snapshot.reason = None;
        snapshot.applying = None;
        snapshot.state = "ready".into();
        Some(active)
    }

    pub fn start(&self, target: Target) -> Result<(), String> {
        let (response, receiver) = bounded(1);
        self.actions
            .try_send(Action::Start(target, response))
            .map_err(|_| "supervisor queue full or stopped")?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "supervisor activation admission deadline expired")?
    }

    pub fn stop(&self) -> Result<(), String> {
        let (response, receiver) = bounded(1);
        self.actions
            .try_send(Action::Stop(response))
            .map_err(|_| "supervisor queue full or stopped")?;
        receiver
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| "supervisor stop admission deadline expired")?
    }

    pub fn publish_metadata(&self, target: Target) -> Result<(), String> {
        let (tx, rx) = bounded(1);
        self.actions
            .try_send(Action::Metadata(target, tx))
            .map_err(|_| "supervisor queue full")?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "supervisor metadata publication deadline")?
    }

    pub fn quiesce(&self, allow_disruption: bool) -> Result<(), String> {
        let (response, receiver) = bounded(1);
        self.actions
            .try_send(Action::Quiesce {
                allow_disruption,
                response,
            })
            .map_err(|_| "supervisor stop-admission queue full")?;
        receiver
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| "radio stop-admission deadline expired")?
    }

    pub fn set_intent(&self, intent: tetra_entities::net_control::channel::HostOperatorIntent) -> Result<(), String> {
        let (response, receiver) = bounded(1);
        self.actions
            .try_send(Action::Intent { intent, response })
            .map_err(|_| "host intent supervisor queue full")?;
        match receiver.recv_timeout(Duration::from_secs(3)) {
            Ok(result) => result,
            Err(_) => {
                self.emergency.store(true, Ordering::Release);
                Err("host intent admission outcome unknown; engine authority revoked".into())
            }
        }
    }

    pub fn controller(&self, lease: u64) -> Result<(), String> {
        self.controller_for(self.snapshot().generation, lease)
    }

    pub fn controller_for(&self, generation: u64, lease: u64) -> Result<(), String> {
        self.send_for(generation, ToEngine::Controller { lease })
    }

    pub fn send_for(&self, generation: u64, command: ToEngine) -> Result<(), String> {
        self.control.try_send((generation, command)).map_err(|_| {
            // Failure to deliver release/PTT invalidates the process, never leaves an old grant live.
            self.emergency.store(true, Ordering::Release);
            "critical control delivery failed; engine authority revoked".into()
        })
    }

    pub fn speech(&self, generation: u64, lease: u64, payload: ControlCommand) -> Result<(), TrySendError<Speech>> {
        self.speech
            .try_send((
                generation,
                Speech {
                    lease,
                    created_ms: ipc::monotonic_ms(),
                    payload,
                },
            ))
            .map_err(|error| match error {
                TrySendError::Full((_, speech)) => TrySendError::Full(speech),
                TrySendError::Disconnected((_, speech)) => TrySendError::Disconnected(speech),
            })
    }
}

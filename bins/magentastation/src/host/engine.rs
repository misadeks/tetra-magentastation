use super::ipc::{self, Authenticate, Fence, FromEngine, Speech, ToEngine};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::{
    collections::HashMap,
    net::{Shutdown, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tetra_config::magentastation::{InterfaceMode, SharedConfig, parsing};
use tetra_entities::{
    management::ManagementCommand,
    ms_interface::ServerFrame,
    net_control::{CommandDispatcher, ControlCommand, worker::ControlWorker},
    network::transports::websocket::WebSocketTransport,
};

fn connect(lane: &str, fence: &Fence, token: &str) -> Result<TcpStream, String> {
    let address = std::env::var(format!("MAGENTASTATION_ENGINE_{}", lane.to_uppercase())).map_err(|e| e.to_string())?;
    let mut stream = TcpStream::connect(&address).map_err(|e| e.to_string())?;
    if !stream.peer_addr().map_err(|e| e.to_string())?.ip().is_loopback() {
        return Err("engine IPC must be loopback".into());
    }
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| e.to_string())?;
    ipc::write(
        &mut stream,
        fence,
        &Authenticate {
            token: token.into(),
            lane: lane.into(),
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(stream)
}

fn queue(tx: &Sender<FromEngine>, value: FromEngine, running: &AtomicBool) -> bool {
    if tx.try_send(value).is_err() {
        running.store(false, Ordering::Release);
        false
    } else {
        true
    }
}

struct BridgeIo {
    commands: Receiver<ToEngine>,
    speech: Receiver<Speech>,
    tx: Sender<FromEngine>,
    speech_stream: TcpStream,
    fence: Fence,
    identity: ipc::EngineIdentity,
}

fn bridge(
    io: BridgeIo,
    side: tetra_entities::ms_interface::NetworkSide,
    dispatchers: HashMap<tetra_core::tetra_entities::TetraEntity, CommandDispatcher>,
    recording: tetra_entities::net_telemetry::channel::RecordingSource,
    running: Arc<AtomicBool>,
    backend: String,
    config: SharedConfig,
) {
    let BridgeIo {
        commands,
        speech,
        tx,
        speech_stream,
        fence,
        identity,
    } = io;
    let engine_generation = fence.engine_generation;
    let (voice_tx, voice_rx) = bounded::<ipc::DownlinkSpeech>(2);
    let voice_running = running.clone();
    thread::spawn(move || {
        let mut stream = speech_stream;
        while let Ok(voice) = voice_rx.recv() {
            if !ipc::fresh(voice.created_ms) {
                continue;
            }
            if ipc::write(&mut stream, &fence, &voice).is_err() {
                voice_running.store(false, Ordering::Release);
                break;
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
    });
    let mut pending = HashMap::<u32, (String, u64, Instant)>::new();
    let mut next_handle = 0u32;
    let mut initialized = false;
    let mut snapshot_at = Instant::now() - Duration::from_secs(1);
    let mut current_lease = 0;
    let mut pending_stop: Option<(String, Receiver<Result<(), String>>)> = None;
    let mut operations = HashMap::<u32, String>::new();
    let mut recent_operations = std::collections::VecDeque::<serde_json::Value>::new();
    let mut outcomes_dropped = 0;
    let mut pending_intents = HashMap::<String, Receiver<Result<(), String>>>::new();
    while running.load(Ordering::Acquire) || pending_stop.is_some() {
        if let Some((id, result)) = pending_stop.take() {
            match result.try_recv() {
                Ok(result) => {
                    queue(
                        &tx,
                        FromEngine::StopAdmission {
                            id,
                            accepted: result.is_ok(),
                            reason: result.err(),
                        },
                        &running,
                    );
                }
                Err(crossbeam_channel::TryRecvError::Empty) => {
                    pending_stop = Some((id, result));
                }
                Err(_) => {
                    queue(
                        &tx,
                        FromEngine::StopAdmission {
                            id,
                            accepted: false,
                            reason: Some("radio stop-admission unavailable".into()),
                        },
                        &running,
                    );
                }
            }
        }
        for _ in 0..64 {
            let Ok(command) = commands.try_recv() else { break };
            match command {
                ToEngine::Initialize { .. } => {
                    running.store(false, Ordering::Release);
                    break;
                }
                ToEngine::Stop => {
                    running.store(false, Ordering::Release);
                    break;
                }
                ToEngine::Intent { id, intent } => {
                    if pending_intents.len() >= 8 {
                        queue(
                            &tx,
                            FromEngine::IntentOutcome {
                                id,
                                accepted: false,
                                reason: Some("host intent capacity reached".into()),
                            },
                            &running,
                        );
                    } else if let Some(mm) = dispatchers.get(&tetra_core::tetra_entities::TetraEntity::Mm) {
                        match mm.try_send_intent(intent) {
                            Ok(response) => {
                                pending_intents.insert(id, response);
                            }
                            Err(reason) => {
                                queue(
                                    &tx,
                                    FromEngine::IntentOutcome {
                                        id,
                                        accepted: false,
                                        reason: Some(reason),
                                    },
                                    &running,
                                );
                            }
                        }
                    }
                }
                ToEngine::PrepareStop { id, allow_disruption } => {
                    if pending_stop.is_some() {
                        queue(
                            &tx,
                            FromEngine::StopAdmission {
                                id,
                                accepted: false,
                                reason: Some("another stop is pending".into()),
                            },
                            &running,
                        );
                    } else {
                        match side.request_stop(allow_disruption, running.clone()) {
                            Ok(response) => pending_stop = Some((id, response)),
                            Err(reason) => {
                                queue(
                                    &tx,
                                    FromEngine::StopAdmission {
                                        id,
                                        accepted: false,
                                        reason: Some(reason),
                                    },
                                    &running,
                                );
                            }
                        }
                    }
                }
                ToEngine::Controller { lease } => {
                    current_lease = lease;
                    side.set_controller(lease);
                    let revoked = pending
                        .iter()
                        .filter(|(_, (_, owner, _))| *owner != lease && *owner != tetra_entities::net_control::channel::STATION_SESSION)
                        .map(|(handle, _)| *handle)
                        .collect::<Vec<_>>();
                    for handle in revoked {
                        if let Some((id, _, _)) = pending.remove(&handle) {
                            queue(
                                &tx,
                                FromEngine::Rejected {
                                    id,
                                    code: "controller_revoked_outcome_unknown".into(),
                                },
                                &running,
                            );
                        }
                    }
                    if side.request_snapshot("host".into()).is_err() {
                        running.store(false, Ordering::Release);
                    }
                }
                ToEngine::Snapshot => {
                    if side.request_snapshot("host".into()).is_err() {
                        running.store(false, Ordering::Release);
                    }
                }
                ToEngine::Submit {
                    id,
                    mut payload,
                    report_protocol,
                } => {
                    use tetra_entities::net_control::channel::{STATION_SESSION, station_submission};
                    let Some(handle) = next_handle.checked_add(1) else {
                        running.store(false, Ordering::Release);
                        break;
                    };
                    next_handle = handle;
                    if !station_submission(&payload, STATION_SESSION) || pending.len() >= 128 || !replace_handle(&mut payload, handle) {
                        queue(
                            &tx,
                            FromEngine::Rejected {
                                id,
                                code: "invalid_submission".into(),
                            },
                            &running,
                        );
                        continue;
                    }
                    let target = tetra_core::tetra_entities::TetraEntity::Cmce;
                    if dispatchers.get(&target).is_some_and(|dispatcher| match report_protocol {
                        Some(protocol_id) => dispatcher.try_send_station_report(payload, protocol_id).is_ok(),
                        None => dispatcher.try_send_session(payload, STATION_SESSION).is_ok(),
                    }) {
                        pending.insert(handle, (id, STATION_SESSION, Instant::now()));
                    } else {
                        queue(
                            &tx,
                            FromEngine::Rejected {
                                id,
                                code: "engine_busy".into(),
                            },
                            &running,
                        );
                    }
                }
                ToEngine::Command { lease, id, mut payload } => {
                    if lease == 0 || lease != current_lease || forbidden(&payload) {
                        queue(
                            &tx,
                            FromEngine::Rejected {
                                id,
                                code: "stale_lease_or_forbidden".into(),
                            },
                            &running,
                        );
                        continue;
                    }
                    let Some(handle) = next_handle.checked_add(1) else {
                        running.store(false, Ordering::Release);
                        break;
                    };
                    next_handle = handle;
                    if !replace_handle(&mut payload, handle) || pending.len() >= 128 || operations.len() >= 128 {
                        queue(&tx, FromEngine::Rejected { id, code: "busy".into() }, &running);
                        continue;
                    }
                    let target = ControlWorker::<WebSocketTransport>::route_control_command(&payload);
                    let operator_command = matches!(
                        &payload,
                        ControlCommand::Management(
                            ManagementCommand::SetCellSelectionMode { .. }
                                | ManagementCommand::StartCellScan { .. }
                                | ManagementCommand::StopCellScan { .. }
                                | ManagementCommand::CampOnCell { .. }
                        )
                    );
                    if dispatchers
                        .get(&target)
                        .is_some_and(|dispatcher| dispatcher.try_send_session(payload, lease).is_ok())
                    {
                        if operator_command {
                            operations.insert(handle, id.clone());
                        }
                        pending.insert(handle, (id, lease, Instant::now()));
                    } else {
                        queue(
                            &tx,
                            FromEngine::Rejected {
                                id,
                                code: "engine_busy".into(),
                            },
                            &running,
                        );
                    }
                }
            }
        }
        let mut completed = Vec::new();
        for (id, response) in &pending_intents {
            match response.try_recv() {
                Ok(result) => {
                    queue(
                        &tx,
                        FromEngine::IntentOutcome {
                            id: id.clone(),
                            accepted: result.is_ok(),
                            reason: result.err(),
                        },
                        &running,
                    );
                    completed.push(id.clone());
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    queue(
                        &tx,
                        FromEngine::IntentOutcome {
                            id: id.clone(),
                            accepted: false,
                            reason: Some("MM closed before intent admission".into()),
                        },
                        &running,
                    );
                    completed.push(id.clone());
                }
                Err(_) => {}
            }
        }
        for id in completed {
            pending_intents.remove(&id);
        }
        for dispatcher in dispatchers.values() {
            for _ in 0..64 {
                let Some((lease, response)) = dispatcher.try_recv_session_response() else {
                    break;
                };
                let handle = response_handle(&response);
                if let Some((id, admitted_lease, _)) = handle.and_then(|handle| pending.remove(&handle)) {
                    queue(
                        &tx,
                        FromEngine::Response {
                            id,
                            lease: admitted_lease,
                            payload: response,
                        },
                        &running,
                    );
                } else if lease != 0 {
                    tracing::warn!(lease, ?handle, "late response after control custody expired; not replayed");
                }
            }
        }
        for _ in 0..512 {
            let Some((created, payload)) = recording.try_recv() else { break };
            let observed_ms = ipc::monotonic_ms().saturating_sub(created.elapsed().as_millis() as u64);
            queue(&tx, FromEngine::Record { payload, observed_ms }, &running);
        }
        let lost = recording.take_dropped();
        if lost != 0 {
            queue(&tx, FromEngine::Gap { count: lost }, &running);
        }
        let (outcomes, dropped) = config.take_operator_outcomes();
        if dropped > outcomes_dropped {
            queue(
                &tx,
                FromEngine::Gap {
                    count: dropped - outcomes_dropped,
                },
                &running,
            );
            outcomes_dropped = dropped;
            for (_, id) in operations.drain() {
                queue(
                    &tx,
                    FromEngine::Rejected {
                        id,
                        code: "operator_outcome_gap_unknown".into(),
                    },
                    &running,
                );
            }
        }
        for outcome in outcomes {
            let operation_id = operations.get(&outcome.context.handle).cloned();
            recent_operations.push_back(serde_json::json!({"operation_id":operation_id.as_deref().map(|id|id.split_once(':').map_or(id,|(_,id)|id)),"outcome":outcome}));
            if recent_operations.len() > 64 {
                recent_operations.pop_front();
            }
            if outcome.status != tetra_core::control::OperatorStatus::Running {
                operations.remove(&outcome.context.handle);
            }
            queue(
                &tx,
                FromEngine::Operation {
                    payload: outcome,
                    operation_id,
                },
                &running,
            );
        }
        while let Some(payload) = side.try_frame() {
            if !initialized && matches!(payload, ServerFrame::Snapshot { .. }) {
                initialized = true;
                queue(
                    &tx,
                    FromEngine::Ready {
                        backend: backend.clone(),
                        identity: identity.clone(),
                    },
                    &running,
                );
            }
            queue(&tx, FromEngine::Frame { payload }, &running);
        }
        while let Ok(voice) = speech.try_recv() {
            if voice.lease == current_lease
                && current_lease != 0
                && ipc::fresh(voice.created_ms)
                && matches!(voice.payload, ControlCommand::MsUplinkSpeech { .. })
                && let Some(dispatcher) = dispatchers.get(&tetra_core::tetra_entities::TetraEntity::Cmce)
            {
                let _ = dispatcher.try_send_session(voice.payload, voice.lease);
            }
        }
        while let Some((created, payload)) = side.try_speech() {
            if created.elapsed() <= Duration::from_millis(ipc::SPEECH_MAX_AGE_MS) {
                let _ = voice_tx.try_send(ipc::DownlinkSpeech {
                    lease: current_lease,
                    engine_generation,
                    created_ms: ipc::monotonic_ms().saturating_sub(created.elapsed().as_millis() as u64),
                    payload,
                });
            }
        }
        let expired = pending
            .iter()
            .filter(|(_, (_, _, created))| created.elapsed() > Duration::from_secs(3))
            .map(|(handle, _)| *handle)
            .collect::<Vec<_>>();
        for handle in expired {
            if let Some((id, _, _)) = pending.remove(&handle) {
                queue(
                    &tx,
                    FromEngine::Rejected {
                        id,
                        code: "response_timeout_outcome_unknown".into(),
                    },
                    &running,
                );
            }
        }
        if side.failed() {
            queue(
                &tx,
                FromEngine::Fault {
                    reason: "critical radio boundary overflow".into(),
                },
                &running,
            );
            running.store(false, Ordering::Release);
        }
        if snapshot_at.elapsed() >= Duration::from_millis(250) {
            if side.request_snapshot("host".into()).is_err() {
                running.store(false, Ordering::Release);
            }
            snapshot_at = Instant::now();
            match serde_json::to_value(config.state_read().clone()) {
                Ok(mut state) => {
                    state["pending_operations"] = serde_json::json!(
                        operations
                            .iter()
                            .map(|(handle, id)| serde_json::json!({
                                "handle":handle,"operation_id":id.split_once(':').map_or(id.as_str(),|(_,id)|id)
                            }))
                            .collect::<Vec<_>>()
                    );
                    state["recent_operations"] = serde_json::json!(recent_operations);
                    queue(&tx, FromEngine::OperatorSnapshot { state }, &running);
                }
                Err(_) => {
                    running.store(false, Ordering::Release);
                }
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    side.set_controller(0);
}

pub fn forbidden(command: &ControlCommand) -> bool {
    matches!(
        command,
        ControlCommand::Management(
            ManagementCommand::SetConfig { .. }
                | ManagementCommand::ApplyConfig { .. }
                | ManagementCommand::ActivateScanlist { .. }
                | ManagementCommand::SetCellSelectionMode { .. }
        ) | ControlCommand::MsUplinkSpeech { .. }
            | ControlCommand::CommandA { .. }
            | ControlCommand::TestCmdB { .. }
            | ControlCommand::SendSds { .. }
            | ControlCommand::TnsdsSendMessage { .. }
            | ControlCommand::TnsdsUnitdata { .. }
            | ControlCommand::TnsdsStatus { .. }
            | ControlCommand::TnsdsSendReport { .. }
            | ControlCommand::TnmmAttachDetachGroupIdentity { .. }
    )
}

pub fn replace_handle(command: &mut ControlCommand, new_handle: u32) -> bool {
    let handle = match command {
        ControlCommand::SendSds { handle, .. }
        | ControlCommand::CommandA { handle, .. }
        | ControlCommand::TestCmdB { handle, .. }
        | ControlCommand::TnmmRegistration { handle, .. }
        | ControlCommand::TnmmDeregistration { handle, .. }
        | ControlCommand::TnmmAttachDetachGroupIdentity { handle, .. }
        | ControlCommand::TnmmStatus { handle, .. }
        | ControlCommand::TnmmEnergySaving { handle, .. }
        | ControlCommand::TnccSetup { handle, .. }
        | ControlCommand::TnccSetupResponse { handle, .. }
        | ControlCommand::TnccComplete { handle, .. }
        | ControlCommand::TnccTx { handle, .. }
        | ControlCommand::TnccDtmf { handle, .. }
        | ControlCommand::TnccRelease { handle, .. }
        | ControlCommand::TnsdsUnitdata { handle, .. }
        | ControlCommand::TnsdsStatus { handle, .. }
        | ControlCommand::TnsdsSendMessage { handle, .. }
        | ControlCommand::TnsdsSendReport { handle, .. }
        | ControlCommand::TnsdsCancel { handle, .. } => handle,
        ControlCommand::Management(command) => match command {
            ManagementCommand::GetState { handle }
            | ManagementCommand::GetInterfaceVersion { handle }
            | ManagementCommand::GetConfig { handle }
            | ManagementCommand::SetConfig { handle, .. }
            | ManagementCommand::ApplyConfig { handle }
            | ManagementCommand::ActivateScanlist { handle, .. }
            | ManagementCommand::SetCellSelectionMode { handle, .. }
            | ManagementCommand::StartCellScan { handle }
            | ManagementCommand::StopCellScan { handle }
            | ManagementCommand::CampOnCell { handle, .. } => handle,
        },
        ControlCommand::MsUplinkSpeech { .. } => return false,
    };
    *handle = new_handle;
    true
}

fn response_handle(response: &tetra_entities::net_control::ControlResponse) -> Option<u32> {
    let value = serde_json::to_value(response).ok()?;
    let outer = value.as_object()?.values().next()?;
    let inner = if value.get("Management").is_some() {
        outer.as_object()?.values().next()?
    } else {
        outer
    };
    inner.get("handle")?.as_u64().and_then(|v| u32::try_from(v).ok())
}

pub fn run() -> Result<(), String> {
    let token = std::env::var("MAGENTASTATION_ENGINE_TOKEN").map_err(|_| "engine mode requires private host IPC")?;
    let fence: Fence =
        serde_json::from_str(&std::env::var("MAGENTASTATION_ENGINE_FENCE").map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut stream = connect("control", &fence, &token)?;
    let speech_stream = connect("speech", &fence, &token)?;
    stream.set_read_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
    let ToEngine::Initialize {
        engine_toml,
        network_duplex,
        frequency_limits,
        intent,
        identity,
        logging,
        radio_authentication,
    } = ipc::read(&mut stream, &fence).map_err(|e| e.to_string())?
    else {
        return Err("engine initialization required".into());
    };
    stream.set_read_timeout(None).map_err(|e| e.to_string())?;
    let mut config = parsing::from_toml_str(&engine_toml).map_err(|_| "compiled radio configuration is invalid")?;
    config.interface.mode = InterfaceMode::Server;
    config.telemetry = None;
    config.control = None;
    let backend = format!("{:?}", config.phy_io.backend);
    let policies = network_duplex
        .into_iter()
        .map(|network| {
            let mut table = tetra_core::freqs::DuplexTable::default();
            for (index, spacing) in network.overrides {
                if index > 7 || table.entries()[usize::from(index)].is_some() {
                    return Err("duplicate or invalid compiled network duplex index".to_string());
                }
                table.set(index, Some(spacing));
            }
            Ok((network.mcc, network.mnc, table))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut config = SharedConfig::from_parts(config, None)
        .with_network_duplex_policies(policies)?
        .with_frequency_limits(frequency_limits.0, frequency_limits.1)?;
    if let Some(authentication) = radio_authentication {
        let identity = config.config();
        if identity.ms.as_ref().is_none_or(|ms| ms.issi != authentication.issi)
            || identity.net.mcc != authentication.mcc
            || identity.net.mnc != authentication.mnc
        {
            return Err("radio authentication key is bound to a different ITSI".into());
        }
        use std::io::Read;
        let mut file = std::fs::File::open(&authentication.key_file).map_err(|_| "radio authentication key file is unavailable")?;
        let metadata = file
            .metadata()
            .map_err(|_| "radio authentication key file metadata is unavailable")?;
        if !metadata.is_file() || metadata.len() != 16 {
            return Err("radio authentication requires a regular file with exactly 16 binary key bytes".into());
        }
        let mut key = [0u8; 16];
        let read = file.read_exact(&mut key);
        let key = tetra_config::magentastation::config::RadioAuthentication::from_key_bytes(&mut key, authentication.authenticate_network);
        read.map_err(|_| "radio authentication requires a 16-byte TAA1 key")?;
        let mut extra = [0u8; 1];
        if file.read(&mut extra).map_err(|_| "radio authentication key file cannot be read")? != 0 {
            return Err("radio authentication requires exactly 16 binary key bytes".into());
        }
        config = config.with_radio_authentication(key);
    }
    let _logs = super::logging::initialize(&logging, "radio.log")?;
    let running = Arc::new(AtomicBool::new(true));
    let signal = running.clone();
    ctrlc::set_handler(move || {
        signal.store(false, Ordering::Release);
    })
    .map_err(|e| e.to_string())?;
    let (command_tx, command_rx) = bounded(64);
    let (speech_tx, speech_rx) = bounded(2);
    let (event_tx, event_rx) = bounded(512);
    let mut reader = stream.try_clone().map_err(|e| e.to_string())?;
    let read_fence = fence.clone();
    let read_running = running.clone();
    thread::spawn(move || {
        while let Ok(command) = ipc::read::<ToEngine>(&mut reader, &read_fence) {
            if command_tx.try_send(command).is_err() {
                break;
            }
        }
        read_running.store(false, Ordering::Release);
    });
    let mut voice_reader = speech_stream.try_clone().map_err(|e| e.to_string())?;
    let voice_fence = fence.clone();
    let voice_running = running.clone();
    thread::spawn(move || {
        while let Ok(voice) = ipc::read::<Speech>(&mut voice_reader, &voice_fence) {
            let _ = speech_tx.try_send(voice);
        }
        voice_running.store(false, Ordering::Release);
    });
    let write_fence = fence.clone();
    let write_running = running.clone();
    let writer = thread::spawn(move || {
        while let Ok(event) = event_rx.recv() {
            if ipc::write(&mut stream, &write_fence, &event).is_err() {
                break;
            }
        }
        write_running.store(false, Ordering::Release);
        let _ = stream.shutdown(Shutdown::Both);
    });
    let crate::legacy::BuiltStack {
        mut router,
        dispatchers,
        network: side,
        recording,
        ..
    } = crate::legacy::build_ms_stack(&mut config, "", Arc::new(AtomicBool::new(false)), running.clone(), true, intent);
    let bridge_running = running.clone();
    let final_tx = event_tx.clone();
    let bridge = thread::spawn(move || {
        bridge(
            BridgeIo {
                commands: command_rx,
                speech: speech_rx,
                tx: event_tx,
                speech_stream,
                fence,
                identity,
            },
            side.expect("persistent engine observer"),
            dispatchers,
            recording.expect("persistent engine recorder"),
            bridge_running,
            backend,
            config,
        )
    });
    router.run_stack(None, Some(running.clone()));
    running.store(false, Ordering::Release);
    drop(router);
    bridge.join().map_err(|_| "engine bridge panicked")?;
    let _ = final_tx.send_timeout(FromEngine::Stopped, Duration::from_millis(250));
    drop(final_tx);
    writer.join().map_err(|_| "engine writer panicked")?;
    Ok(())
}

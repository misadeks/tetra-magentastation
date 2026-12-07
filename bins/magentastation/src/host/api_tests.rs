use super::*;
use tetra_station::bootstrap::*;
use tetra_station::compile;

#[test]
fn selected_group_follows_receive_intent_without_replacing_explicit_groups() {
    let mut document: StationDocument = serde_json::from_str(include_str!("../../../../example_config/codeplug.json")).unwrap();
    document.codeplug.startup.attach_talkgroups.clear();
    document.codeplug.startup.raw_attach_groups.clear();
    document.codeplug.talkgroups = serde_json::from_value(json!([
        {"id":"a","name":"A","order":0,"gssi":101,"folder":null,"class_of_usage_hint":null},
        {"id":"b","name":"B","order":1,"gssi":102,"folder":null,"class_of_usage_hint":null},
        {"id":"c","name":"C","order":2,"gssi":103,"folder":null,"class_of_usage_hint":null}
    ]))
    .unwrap();
    document.codeplug.scanlists = serde_json::from_value(json!([
        {"id":"scan","name":"Scan","order":0,"talkgroups":["c"]}
    ]))
    .unwrap();
    let mut state = tetra_station::shared::OperatorState {
        selected_talkgroup: Some("a".into()),
        manual_talkgroups: vec!["b".into()],
        enabled_scanlists: vec!["scan".into()],
        ..Default::default()
    };
    let first = runtime_intent(&document, &state, 3).unwrap();
    assert_eq!(first.manual_groups, vec![101, 102]);
    assert_eq!(first.enabled_scanlists, vec!["scan"]);
    assert_eq!(runtime_intent(&document, &state, 2).unwrap_err().code, "validation_failed");
    state.selected_talkgroup = Some("c".into());
    assert_eq!(runtime_intent(&document, &state, 3).unwrap().manual_groups, vec![102, 103]);
    state.manual_talkgroups.push("c".into());
    assert_eq!(runtime_intent(&document, &state, 3).unwrap().manual_groups, vec![102, 103]);
    state.selected_talkgroup = None;
    state.manual_talkgroups = vec!["b".into()];
    assert_eq!(runtime_intent(&document, &state, 3).unwrap().manual_groups, vec![102]);
}

#[test]
fn durable_reports_use_recorded_context_and_read_receipts_commit_before_handoff() {
    let directory = std::env::temp_dir().join(format!("station-report-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let mut config: HostConfig = toml::from_str(include_str!("../../../../example_config/host.toml")).unwrap();
    config.storage.database = directory.join("station.sqlite");
    config.storage.binding = directory.join("station.binding");
    let document: StationDocument = serde_json::from_str(include_str!("../../../../example_config/codeplug.json")).unwrap();
    let store = Store::initialize(
        &config.storage.database,
        &config.storage.binding,
        &document,
        &TargetProfile::default(),
    )
    .unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let (supervisor, _, _, thread) =
        super::super::supervisor::Supervisor::spawn("reports".into(), running.clone(), 0, 1, 1000, Default::default());
    {
        let mut state = supervisor.state.lock().unwrap();
        state.state = "ready".into();
        state.generation = 7;
        state.runtime = Some(json!({"registration_state":"Registered","service_status":"InService"}));
    }
    let (requests, _) = crossbeam_channel::bounded(1);
    let service = Service::new("reports".into(), supervisor, requests, &config.storage.database);
    let mut worker = Worker {
        config,
        store: Some(store),
        service,
        stages: HashMap::new(),
        target: TargetProfile::default(),
        history: Default::default(),
        current_intent: None,
        initial_operator_pending: false,
        minimum_engine_generation: 0,
        fallback_attempted: false,
        recording_generation_ready: Some(7),
    };
    let epoch = worker.store().unwrap().sync_status().unwrap().submission_epoch;
    let sent = worker
        .shared_request(
            "messages.submit",
            json!({
                "submission_key":{"epoch":epoch,"key":"reported"},"destination":1000002,
                "pid":130,"payload":[65],"bit_length":8,"delivery_report_request":"ReceivedAndConsumed"
            }),
        )
        .unwrap();
    let id = sent["id"].as_str().unwrap();
    worker.history.dispatch(worker.store.as_mut().unwrap(), &worker.service).unwrap();
    let attempt = worker.store().unwrap().attempts(id).unwrap().remove(0);
    let reference = attempt.evidence.remote_reference.unwrap();
    for acknowledgement in [true, false] {
        worker.notice(Notice::Event {
            generation: 7,
            event: ipc::FromEngine::Record {
                observed_ms: 100,
                payload: tetra_entities::net_telemetry::channel::RecordingEvent::SdsReport {
                    peer: 1000002,
                    group: false,
                    protocol_id: Some(130),
                    reference,
                    status: 2,
                    short: false,
                    acknowledgement,
                },
            },
        });
        assert_eq!(
            worker.store().unwrap().message(id).unwrap().remote_report,
            if acknowledgement {
                None
            } else {
                Some(tetra_station::shared::RemoteReport::Read)
            }
        );
    }
    worker.notice(Notice::Event {
        generation: 7,
        event: ipc::FromEngine::Response {
            id: attempt.id,
            lease: tetra_entities::net_control::channel::STATION_SESSION,
            payload: tetra_entities::net_control::ControlResponse::TnsdsAck {
                handle: 1,
                accepted: true,
                detail: None,
            },
        },
    });
    assert_eq!(
        worker.store().unwrap().message(id).unwrap().remote_report,
        Some(tetra_station::shared::RemoteReport::Read)
    );
    worker.notice(Notice::Event {
        generation: 7,
        event: ipc::FromEngine::Record {
            observed_ms: 101,
            payload: tetra_entities::net_telemetry::channel::RecordingEvent::Telemetry {
                payload: tetra_entities::net_telemetry::TelemetryEvent::TnsdsMessageIndication(tetra_saps::tnsds::TnsdsMessageIndication {
                    calling_party_ssi: 777,
                    called_party_is_group: false,
                    protocol_id: 133,
                    delivery_report_request: tetra_saps::tnsds::DeliveryReportRequest::ReceivedAndConsumed,
                    message_reference: 9,
                    user_data: vec![66],
                    user_data_bits: 8,
                }),
            },
        },
    });
    let page = worker
        .shared_request("history.page", json!({"entity":"message","limit":100}))
        .unwrap();
    let received = page["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["body"]["peer"] == 777)
        .unwrap();
    let read = worker
        .shared_request(
            "history.read",
            json!({
                "id":received["id"],"expected_version":received["version"],"is_read":true
            }),
        )
        .unwrap();
    assert_eq!(read["read_receipt"]["state"], "queued");
    let jobs = worker.store().unwrap().queued_read_reports(10).unwrap();
    assert_eq!((jobs[0].destination, jobs[0].protocol_id, jobs[0].reference), (777, 133, 9));
    worker.history.dispatch(worker.store.as_mut().unwrap(), &worker.service).unwrap();
    worker.notice(Notice::Event {
        generation: 7,
        event: ipc::FromEngine::Response {
            id: format!("read-report-{}", read["id"].as_str().unwrap()),
            lease: tetra_entities::net_control::channel::STATION_SESSION,
            payload: tetra_entities::net_control::ControlResponse::TnsdsAck {
                handle: 2,
                accepted: true,
                detail: None,
            },
        },
    });
    assert_eq!(
        worker
            .store()
            .unwrap()
            .message(read["id"].as_str().unwrap())
            .unwrap()
            .read_receipt
            .unwrap()
            .state,
        tetra_station::shared::OutboxState::Admitted
    );
    running.store(false, Ordering::Release);
    thread.join().unwrap();
    drop(worker);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn documented_async_radio_rejection_matches_the_actual_event() {
    let config: HostConfig = toml::from_str(include_str!("../../../../example_config/host.toml")).unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let (supervisor, _, _, thread) =
        super::super::supervisor::Supervisor::spawn("contract-test".into(), running.clone(), 0, 1, 1000, Default::default());
    let (requests, _) = crossbeam_channel::bounded(1);
    let service = Service::new("contract-test".into(), supervisor, requests, &config.storage.database);
    let (output, received) = crossbeam_channel::bounded(4);
    let (speech, _) = crossbeam_channel::bounded(1);
    service
        .add(
            "session".into(),
            super::super::service::Peer::new(std::collections::HashSet::new(), output, speech, Arc::new(AtomicBool::new(false))),
        )
        .unwrap();
    service.bootstrap("session").unwrap();
    let mut worker = Worker {
        config,
        store: None,
        service,
        stages: HashMap::new(),
        target: TargetProfile::default(),
        history: Default::default(),
        current_intent: None,
        initial_operator_pending: true,
        minimum_engine_generation: 0,
        fallback_attempted: false,
        recording_generation_ready: None,
    };
    worker.notice(Notice::Event {
        generation: 1,
        event: ipc::FromEngine::Rejected {
            id: "session:command-uuid".into(),
            code: "command_rejected".into(),
        },
    });
    let guide = include_str!("../../../../docs/MMI_PROTOCOL.md").replace("\r\n", "\n");
    let literal = guide
        .split_once("<!-- host:radio-error -->")
        .unwrap()
        .1
        .trim_start()
        .strip_prefix("```json\n")
        .unwrap()
        .split_once("\n```")
        .unwrap()
        .0;
    let documented: Value = serde_json::from_str(literal).unwrap();
    assert_eq!(received.recv_timeout(Duration::from_secs(1)).unwrap(), documented);
    running.store(false, Ordering::Release);
    thread.join().unwrap();
}

#[test]
fn child_acknowledgement_waits_for_the_host_to_save_initial_operator_choices() {
    let directory = std::env::temp_dir().join(format!("station-ready-order-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let mut config: HostConfig = toml::from_str(include_str!("../../../../example_config/host.toml")).unwrap();
    config.storage.database = directory.join("station.sqlite");
    config.storage.binding = directory.join("station.binding");
    let document: StationDocument = serde_json::from_str(include_str!("../../../../example_config/codeplug.json")).unwrap();
    let mut store = Store::initialize(
        &config.storage.database,
        &config.storage.binding,
        &document,
        &TargetProfile::default(),
    )
    .unwrap();
    let revision = store.heads().unwrap().boot_selected;
    let selection = store.select_apply(&revision, "startup-order").unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let (supervisor, _, _, thread) =
        super::super::supervisor::Supervisor::spawn("test-host".into(), running.clone(), 0, 1, 1000, Default::default());
    let (requests, _) = crossbeam_channel::bounded(1);
    let service = Service::new("test-host".into(), supervisor, requests, &config.storage.database);
    let mut worker = Worker {
        config,
        store: Some(store),
        service,
        stages: HashMap::new(),
        target: TargetProfile::default(),
        history: Default::default(),
        current_intent: None,
        initial_operator_pending: true,
        minimum_engine_generation: 0,
        fallback_attempted: false,
        recording_generation_ready: None,
    };
    let (target, intent) = worker.target(&revision, selection.operation_id).unwrap();
    worker.current_intent = Some(intent);
    {
        let mut engine = worker.service.supervisor.state.lock().unwrap();
        engine.state = "starting".into();
        engine.generation = 7;
        engine.applying = Some(json!({"revision":revision,"operation_id":target.operation_id}));
    }
    let (notices, ready) = crossbeam_channel::bounded(1);
    super::super::supervisor::notify_ready(&worker.service.supervisor.state, &target, 7, "None", &notices).unwrap();
    assert_eq!(worker.service.status()["engine"]["state"], "starting");
    assert!(worker.service.status()["engine"]["active"].is_null());
    assert!(worker.shared_request("operator.read", json!({})).unwrap()["state"]["selected_talkgroup"].is_null());
    worker.notice(ready.try_recv().unwrap());
    assert_eq!(worker.service.status()["engine"]["state"], "ready");
    assert_eq!(
        worker.shared_request("operator.read", json!({})).unwrap()["state"]["selected_talkgroup"],
        "dispatch"
    );
    assert_eq!(worker.store().unwrap().heads().unwrap().last_good, Some(revision));
    assert!(worker.store().unwrap().applying().unwrap().is_none());
    running.store(false, Ordering::Release);
    thread.join().unwrap();
    drop(worker);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn metadata_apply_during_active_call_never_requests_radio_shutdown() {
    let directory = std::env::temp_dir().join(format!("station-metadata-call-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("station.sqlite");
    let binding = directory.join("station.binding");
    let mut document = tetra_station::import_legacy(
        r#"
config_version = "0.7"
stack_mode = "Ms"
[phy_io]
backend = "None"
[net_info]
mcc = 901
mnc = 9999
[ms]
issi = 1000001
[[contact]]
name = "Before"
issi = 1000002
"#,
    )
    .unwrap()
    .document;
    document.codeplug.talkgroups = serde_json::from_value(json!([
        {"id":"a","name":"A","order":0,"gssi":101,"folder":null,"class_of_usage_hint":null},
        {"id":"b","name":"B","order":1,"gssi":102,"folder":null,"class_of_usage_hint":null}
    ]))
    .unwrap();
    document.codeplug.scanlists = serde_json::from_value(json!([
        {"id":"listen-a","name":"A","order":0,"talkgroups":["a"]},
        {"id":"listen-b","name":"B","order":1,"talkgroups":["b"]}
    ]))
    .unwrap();
    document.codeplug.startup.choice = serde_json::from_value(json!({
        "mode":"programmed","home":{"talkgroup":"a","folder":null,"scanlist":"listen-a"}
    }))
    .unwrap();
    let mut store = Store::initialize(&database, &binding, &document, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap().saved;
    let compiled = compile(&document, &TargetProfile::default()).unwrap();
    let device = tetra_station::model::DeviceConfig {
        backend: tetra_config::magentastation::PhyBackend::None,
        soapysdr: None,
    };
    let mut changed = document.clone();
    changed.codeplug.networks[0].name = Some("During a call".into());
    changed.codeplug.startup.choice = serde_json::from_value(json!({
        "mode":"programmed","home":{"talkgroup":"b","folder":null,"scanlist":"listen-b"}
    }))
    .unwrap();
    let current_intent: tetra_station::shared::OperatorState = serde_json::from_value(json!({
        "selected_talkgroup":"b","enabled_scanlists":["listen-b"]
    }))
    .unwrap();
    let revision = store
        .commit(&original, &changed, &TargetProfile::default(), "metadata-call")
        .unwrap();
    let running = Arc::new(AtomicBool::new(true));
    let (supervisor, _, _, thread) =
        super::super::supervisor::Supervisor::spawn("test-host".into(), running.clone(), 0, 1, 1000, Default::default());
    {
        let mut engine = supervisor.state.lock().unwrap();
        engine.state = "ready".into();
        engine.generation = 7;
        engine.calls = vec![json!({"state":"CallActive","call_identifier":42})];
        engine.pending_originations = 1;
        engine.active = Some(json!({"revision":original,"engine_loaded_revision":original,"engine_generation":7}));
        engine.loaded_settings = Some(Arc::new(json!({"programming":compiled.engine_settings,"host_device":device})));
    }
    let (requests, _) = crossbeam_channel::bounded(1);
    let service = Service::new("test-host".into(), supervisor, requests, &database);
    let config = HostConfig {
        schema_version: 1,
        device: Some(device),
        radio_limits: None,
        storage: StorageConfig {
            database: database.clone(),
            binding,
        },
        management: ManagementConfig {
            bind: "127.0.0.1".parse().unwrap(),
            port: 9100,
            editor_enabled: false,
            allow_insecure_http: false,
            allow_unauthenticated: false,
            allowed_origins: Vec::new(),
            served_authorities: vec!["127.0.0.1:9100".into()],
            token_file: None,
            tls: None,
            discovery: Default::default(),
        },
        logging: Default::default(),
        recovery: Default::default(),
        supervisor: Default::default(),
        radio_authentication: None,
    };
    let mut worker = Worker {
        config,
        store: Some(store),
        service,
        stages: HashMap::new(),
        target: TargetProfile::default(),
        history: Default::default(),
        current_intent: Some(current_intent.clone()),
        initial_operator_pending: false,
        minimum_engine_generation: 0,
        fallback_attempted: false,
        recording_generation_ready: Some(7),
    };
    let result = worker
        .apply(ApplyArgs {
            revision: revision.clone(),
            allow_disruption: false,
        })
        .unwrap();
    assert_eq!(result["state"], "active");
    let engine = worker.service.supervisor.snapshot();
    assert_eq!(engine.state, "ready");
    assert_eq!(engine.generation, 7);
    assert_eq!(engine.calls.len(), 1);
    assert_eq!(engine.pending_originations, 1);
    assert_eq!(engine.active.as_ref().unwrap()["revision"], json!(revision));
    assert_eq!(engine.active.as_ref().unwrap()["engine_loaded_revision"], json!(original));
    assert_eq!(worker.store().unwrap().heads().unwrap().last_good, Some(revision));
    assert_eq!(worker.current_intent.as_ref(), Some(&current_intent));
    assert!(compile(&changed, &TargetProfile::default()).is_ok());
    let configured = worker.config.device.clone();
    worker.config.device = tetra_station::import_legacy(include_str!("../../../../example_config/config-ms.toml"))
        .unwrap()
        .host_device;
    let original_target = worker.target.clone();
    let mut candidate = changed.clone();
    candidate.codeplug.frequency_lists = serde_json::from_value(json!([{
        "id":"rx","name":"RX","order":0,"source":{"kind":"list","frequencies_hz":[439825000]},"dwell_ms_hint":800
    }]))
    .unwrap();
    candidate.codeplug.acquisition = vec!["rx".into()];
    assert_eq!(worker.validation(&candidate)["errors"][0]["path"], "$host.radio_limits");
    let soapy = worker.config.device.as_ref().unwrap().soapysdr.as_ref().unwrap();
    let mut limits = TargetProfile {
        target_id: "configured-test-radio".into(),
        min_frequency_hz: 430_000_000,
        max_frequency_hz: 450_000_000,
        allowed_sample_rates: vec![600000],
        ..Default::default()
    };
    for (direction, gains) in [("rx", &soapy.rx_gains), ("tx", &soapy.tx_gains)] {
        for name in gains.keys() {
            limits.gain_limits.insert(format!("{direction}:{name}"), (-1000.0, 1000.0));
        }
    }
    let gain = soapy
        .rx_gains
        .iter()
        .find(|(_, value)| **value != 0.0)
        .map(|(name, _)| format!("rx:{name}"))
        .unwrap();
    worker.target = limits.clone();
    worker.config.radio_limits = Some(limits.clone());
    assert_eq!(worker.validation(&candidate)["valid"], true);
    assert_eq!(
        worker.validation(&changed)["valid"],
        false,
        "save must validate the configured hardware's RX-source requirement"
    );
    let current_revision = worker.store().unwrap().heads().unwrap().saved;
    assert_eq!(
        worker.stage("test", changed.clone(), current_revision).unwrap_err().code,
        "validation_failed"
    );
    let mut outside = candidate.clone();
    outside.codeplug.frequency_lists[0].source = tetra_station::model::FrequencySource::List {
        frequencies_hz: vec![429_000_000],
    };
    assert_eq!(worker.validation(&outside)["valid"], false);
    for bad in [
        {
            let mut p = limits.clone();
            p.allowed_sample_rates = vec![480000];
            p
        },
        {
            let mut p = limits.clone();
            p.gain_limits.remove(&gain);
            p
        },
        {
            let mut p = limits.clone();
            p.gain_limits.insert(gain.clone(), (0.0, 0.0));
            p
        },
    ] {
        worker.target = bad.clone();
        worker.config.radio_limits = Some(bad);
        assert_eq!(worker.validation(&candidate)["valid"], false);
    }
    worker.config.device = configured;
    worker.config.radio_limits = None;
    worker.target = original_target;
    worker.target.max_initial_groups = 1;
    let operator_before = worker.store().unwrap().operator_state().unwrap();
    let too_many = worker
        .shared_request(
            "operator.update",
            json!({
                "expected_version":operator_before.version,
                "state":{"selected_talkgroup":"b","enabled_scanlists":["listen-b"],"manual_talkgroups":["a"]}
            }),
        )
        .unwrap_err();
    assert_eq!(too_many.code, "validation_failed");
    assert_eq!(worker.store().unwrap().operator_state().unwrap().version, operator_before.version);
    worker.target.max_initial_groups = 63;
    let active_revision = worker.store().unwrap().heads().unwrap().saved;
    let mut cold_only = changed.clone();
    cold_only.codeplug.scanlists.clear();
    cold_only.codeplug.startup.choice = serde_json::from_value(json!({
        "mode":"programmed","home":{"talkgroup":"b","folder":null,"scanlist":null}
    }))
    .unwrap();
    let cold = worker
        .store_mut()
        .unwrap()
        .commit(&active_revision, &cold_only, &TargetProfile::default(), "future-cold-target")
        .unwrap();
    worker.store_mut().unwrap().select_startup(&cold).unwrap();
    let operator = worker.store().unwrap().operator_state().unwrap();
    let update = worker
        .shared_request(
            "operator.update",
            json!({
                "expected_version":operator.version,"state":{"selected_talkgroup":"b","enabled_scanlists":["listen-b"],"manual_talkgroups":["a"]}
            }),
        )
        .unwrap_err();
    assert_eq!(
        update.code, "busy",
        "intent must validate against live metadata projection, not a future cold-boot head"
    );
    assert_eq!(update.details.unwrap()["intent_saved"], true);
    let saved_intent = worker.store().unwrap().operator_state().unwrap();
    assert_eq!(saved_intent.state.manual_talkgroups, vec!["a".to_string()]);
    let (next_target, next_intent) = worker.target(&active_revision, "rejected-intent-restart".into()).unwrap();
    assert!(
        next_intent.manual_talkgroups.is_empty(),
        "restart preserves last accepted radio intent"
    );
    worker
        .store_mut()
        .unwrap()
        .select_apply(&active_revision, &next_target.operation_id)
        .unwrap();
    {
        let mut engine = worker.service.supervisor.state.lock().unwrap();
        engine.state = "starting".into();
        engine.generation = 8;
        engine.applying = Some(json!({"revision":active_revision,"operation_id":next_target.operation_id}));
    }
    worker.notice(Notice::Ready {
        target: next_target,
        generation: 8,
    });
    let after_restart = worker.store().unwrap().operator_state().unwrap();
    assert_eq!(after_restart.version, saved_intent.version);
    assert_eq!(
        after_restart.state, saved_intent.state,
        "readiness must not overwrite saved-but-not-admitted choices"
    );
    running.store(false, Ordering::Release);
    thread.join().unwrap();
    drop(worker);
    std::fs::remove_dir_all(directory).unwrap();
}

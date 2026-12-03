use super::*;
use tetra_station::bootstrap::*;
use tetra_station::compile;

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
    changed.codeplug.contacts[0].name = "During a call".into();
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
        storage: StorageConfig {
            database: database.clone(),
            binding,
        },
        management: ManagementConfig {
            bind: "127.0.0.1".parse().unwrap(),
            port: 9100,
            editor_enabled: false,
            allowed_origins: Vec::new(),
            served_authorities: vec!["127.0.0.1:9100".into()],
            token_file: None,
            tls: None,
        },
        logging: Default::default(),
        recovery: Default::default(),
        supervisor: Default::default(),
    };
    let mut worker = Worker {
        config,
        store: Some(store),
        service,
        stages: HashMap::new(),
        target: TargetProfile::default(),
        history: Default::default(),
        current_intent: Some(current_intent.clone()),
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
    worker.config.device = configured;
    let active_revision = worker.store().unwrap().heads().unwrap().saved;
    let mut cold_only = changed.clone();
    cold_only.codeplug.contacts.clear();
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
                "expected_version":operator.version,"state":{"selected_contact":changed.codeplug.contacts[0].id}
            }),
        )
        .unwrap_err();
    assert_eq!(
        update.code, "busy",
        "intent must validate against live metadata projection, not a future cold-boot head"
    );
    assert_eq!(update.details.unwrap()["intent_saved"], true);
    running.store(false, Ordering::Release);
    thread.join().unwrap();
    drop(worker);
    std::fs::remove_dir_all(directory).unwrap();
}

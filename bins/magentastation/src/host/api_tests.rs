use super::*;
use tetra_station::bootstrap::*;

#[test]
fn metadata_apply_during_active_call_never_requests_radio_shutdown() {
    let directory = std::env::temp_dir().join(format!("station-metadata-call-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let database = directory.join("station.sqlite");
    let binding = directory.join("station.binding");
    let document = tetra_station::import_legacy(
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
    let mut store = Store::initialize(&database, &binding, &document, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap().saved;
    let compiled = compile(&document, &TargetProfile::default()).unwrap();
    let mut changed = document.clone();
    changed.codeplug.contacts[0].name = "During a call".into();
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
        engine.active = Some(
            json!({"revision":original,"engine_loaded_revision":original,"engine_fingerprint":compiled.engine_fingerprint,"engine_generation":7}),
        );
    }
    let (requests, _) = crossbeam_channel::bounded(1);
    let service = Service::new("test-host".into(), supervisor, requests, &database);
    let config = HostConfig {
        schema_version: 1,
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
        current_intent: None,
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

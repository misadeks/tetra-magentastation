use tetra_station::bootstrap::HostConfig;
use tetra_station::model::Folder;
use tetra_station::store::{BindingState, StoreBinding};
use tetra_station::{Error, Store, TargetProfile, import_legacy};

fn document() -> tetra_station::StationDocument {
    import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document
}
fn pending(path: &std::path::Path, new_epoch: bool) -> StoreBinding {
    let mut binding: StoreBinding = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    binding.state = BindingState::Pending;
    if new_epoch {
        binding.recovery_epoch = uuid::Uuid::new_v4().to_string();
    }
    std::fs::write(path, serde_json::to_vec(&binding).unwrap()).unwrap();
    binding
}

#[test]
fn host_paths_are_anchored_to_toml_and_status_excludes_credential_references() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("host.toml");
    std::fs::write(
        &path,
        r#"
schema_version=1
[storage]
database="data/station.db"
binding="data/station.binding"
[management]
bind="127.0.0.1"
port=9100
editor_enabled=true
served_authorities=["localhost:9100"]
token_file="secrets/access-token"
[management.tls]
certificate_file="secrets/certificate"
private_key_file="secrets/private-key"
[logging]
directory="logs"
"#,
    )
    .unwrap();
    let cfg = HostConfig::load(&path).unwrap();
    assert!(cfg.radio_limits.is_none());
    let root = path.canonicalize().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(cfg.storage.database, root.join("data").join("station.db"));
    assert_eq!(
        cfg.management.token_file.as_ref().unwrap(),
        &root.join("secrets").join("access-token")
    );
    let status = serde_json::to_string(&cfg.status()).unwrap();
    assert!(!status.contains("private-key"));
    assert!(!status.contains("access-token"));
    let mut public = cfg.clone();
    public.management.bind = "0.0.0.0".parse().unwrap();
    public.management.tls = None;
    assert!(public.validate().is_err());
    public.management.bind = "127.0.0.1".parse().unwrap();
    public.management.served_authorities = vec!["*".into()];
    assert!(public.validate().is_err());
}

#[test]
fn private_http_requires_explicit_opt_in_a_specific_local_bind_and_authentication() {
    let mut config: HostConfig = toml::from_str(include_str!("../../../example_config/host.toml")).unwrap();
    assert!(!config.management.allow_insecure_http);
    for bind in [
        "10.0.0.2",
        "172.16.0.2",
        "172.31.255.254",
        "192.168.7.2",
        "169.254.10.2",
        "fc00::2",
        "fd12::2",
        "fe80::2",
    ] {
        config.management.bind = bind.parse().unwrap();
        config.management.allow_insecure_http = false;
        assert!(config.validate().is_err(), "plaintext {bind} must not be a default");
        config.management.allow_insecure_http = true;
        config.validate().unwrap();
        let token = config.management.token_file.take();
        assert!(config.validate().is_err(), "plaintext {bind} must still require credentials");
        config.management.token_file = token;
    }
    for bind in [
        "0.0.0.0",
        "::",
        "8.8.8.8",
        "100.64.0.2",
        "172.15.0.2",
        "172.32.0.2",
        "192.0.2.2",
        "224.0.0.1",
        "255.255.255.255",
        "2001:4860::2",
        "ff02::1",
        "::ffff:192.168.7.2",
    ] {
        config.management.bind = bind.parse().unwrap();
        assert!(config.validate().is_err(), "opt-in must not allow plaintext {bind}");
    }
    config.management.allow_insecure_http = false;
    for bind in ["127.0.0.1", "::1"] {
        config.management.bind = bind.parse().unwrap();
        config.validate().unwrap();
    }
    config.management.bind = "0.0.0.0".parse().unwrap();
    config.management.tls = Some(tetra_station::bootstrap::TlsConfig {
        certificate_file: "certificate".into(),
        private_key_file: "private-key".into(),
    });
    config.validate().unwrap();
    config.management.bind = "8.8.8.8".parse().unwrap();
    config.validate().unwrap();
}

#[test]
fn private_http_does_not_relax_authority_or_origin_validation() {
    let mut config: HostConfig = toml::from_str(include_str!("../../../example_config/host.toml")).unwrap();
    config.management.bind = "192.168.7.2".parse().unwrap();
    config.management.allow_insecure_http = true;
    config.management.served_authorities = vec!["*".into()];
    assert!(config.validate().is_err());
    config.management.served_authorities = vec!["192.168.7.2:9100".into()];
    config.management.allowed_origins = vec!["http://*".into()];
    assert!(config.validate().is_err());
    config.management.allowed_origins = vec!["http://192.168.7.2:9100".into()];
    config.validate().unwrap();
}

#[test]
fn unauthenticated_management_is_explicit_private_and_cannot_hide_a_token_file() {
    let mut config: HostConfig = toml::from_str(include_str!("../../../example_config/host.toml")).unwrap();
    assert!(!config.management.allow_unauthenticated);
    config.management.allow_unauthenticated = true;
    assert!(config.validate().is_err(), "do not silently ignore a configured token");
    config.management.token_file = None;
    config.management.allow_insecure_http = true;
    for bind in ["127.0.0.1", "::1", "192.168.7.2", "10.1.2.3", "169.254.1.2", "fd12::2", "fe80::2"] {
        config.management.bind = bind.parse().unwrap();
        config.validate().unwrap();
    }
    config.management.tls = Some(tetra_station::bootstrap::TlsConfig {
        certificate_file: "certificate".into(),
        private_key_file: "key".into(),
    });
    for bind in [
        "0.0.0.0",
        "::",
        "8.8.8.8",
        "100.64.0.2",
        "224.0.0.1",
        "ff02::1",
        "::ffff:192.168.7.2",
    ] {
        config.management.bind = bind.parse().unwrap();
        assert!(config.validate().is_err(), "open management must reject {bind}");
    }
    config.management.bind = "192.168.7.2".parse().unwrap();
    config.management.tls = None;
    config.management.allow_insecure_http = false;
    assert!(config.validate().is_err(), "HTTP still needs its separate explicit opt-in");
    config.management.allow_insecure_http = true;
    config.management.served_authorities = vec!["*".into()];
    assert!(config.validate().is_err());
}

#[test]
fn host_radio_limits_load_without_hiding_semantic_errors_from_management() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("host.toml");
    std::fs::write(
        &path,
        r#"
schema_version=1
[storage]
database="station.db"
binding="binding.json"
[management]
bind="127.0.0.1"
port=9100
editor_enabled=true
served_authorities=["localhost:9100"]
[radio_limits]
target_id=""
max_scan_candidates=0
max_initial_groups=0
min_frequency_hz=0
max_frequency_hz=0
allowed_sample_rates=[]
gain_limits={"tx:dac"=[5.0,-5.0]}
"#,
    )
    .unwrap();
    let config = HostConfig::load(&path).unwrap();
    let limits = config.radio_limits.as_ref().unwrap();
    assert_eq!(limits.gain_limits.get("tx:dac"), Some(&(5.0, -5.0)));
    assert!(tetra_station::compile(&document(), limits).is_err());
    assert!(config.status().editor_enabled);
}

#[test]
fn pending_publication_requires_explicit_finalization_not_normal_open() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    let expected = store.heads().unwrap().saved;
    drop(store);
    pending(&binding, false);
    assert!(matches!(Store::open(&db, &binding), Err(Error::ProvisioningPending)));
    let finished = Store::finalize_initialization(&db, &binding).unwrap();
    assert_eq!(finished.heads().unwrap().saved, expected);
}

#[test]
fn explicit_resume_after_missing_db_preserves_pending_station_identity() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    drop(store);
    let expected = pending(&binding, false);
    std::fs::remove_file(&db).unwrap();
    assert!(Store::open(&db, &binding).is_err());
    let resumed = Store::resume_initialization(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    assert_eq!(resumed.identity().store_id, expected.store_id);
    assert_eq!(resumed.identity().recovery_epoch, expected.recovery_epoch);
}

#[test]
fn interrupted_restore_resumes_same_pending_epoch_and_missing_store_can_be_recovered() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let backup = dir.path().join("backup.db");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    store.backup(&backup).unwrap();
    drop(store);
    let expected = pending(&binding, true);
    assert!(matches!(Store::finalize_initialization(&db, &binding), Err(Error::BindingMismatch)));
    let resumed = Store::resume_restore(&db, &binding, &backup).unwrap();
    assert_eq!(resumed.identity().recovery_epoch, expected.recovery_epoch);
    drop(resumed);
    std::fs::remove_file(&db).unwrap();
    let recovered = Store::restore(&db, &binding, &backup).unwrap();
    assert_ne!(recovered.identity().recovery_epoch, expected.recovery_epoch);
    assert_eq!(recovered.read_revision(&recovered.heads().unwrap().saved).unwrap(), document());
}

#[test]
fn invalid_document_references_are_rejected_without_changing_saved_revision() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = document();
    doc.codeplug.folders.push(Folder {
        id: "old-folder".into(),
        name: "Old".into(),
        order: 0,
    });
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let old = store.heads().unwrap().saved;
    doc.codeplug.folders.clear();
    let new = store.commit(&old, &doc, &TargetProfile::default(), "remove-folder").unwrap();
    doc.codeplug.talkgroups.push(tetra_station::model::Talkgroup {
        id: "bad-group".into(),
        name: "Bad".into(),
        order: 0,
        gssi: 123,
        folder: Some("old-folder".into()),
        class_of_usage_hint: None,
    });
    assert!(matches!(
        store.commit(&new, &doc, &TargetProfile::default(), "invalid-reference"),
        Err(Error::Validation(_))
    ));
    assert_eq!(store.heads().unwrap().saved, new);
    assert_eq!(store.read_revision(&old).unwrap().codeplug.folders[0].id, "old-folder");
    assert!(store.read_revision(&new).unwrap().codeplug.talkgroups.is_empty());
}

#[test]
fn bounded_revision_retention_preserves_selected_heads_and_shared_data() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = document();
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap().saved;
    let apply = store.select_apply(&original, "good").unwrap();
    store.record_initialized(&apply).unwrap();
    let mut saved = original.clone();
    for i in 0..40 {
        doc.subscriber.issi += 1;
        saved = store.commit(&saved, &doc, &TargetProfile::default(), &format!("save-{i}")).unwrap();
    }
    assert_eq!(store.heads().unwrap().boot_selected, original);
    assert_eq!(store.heads().unwrap().last_good, Some(original.clone()));
    assert!(store.read_revision(&original).is_ok());
    assert_eq!(store.read_revision(&saved).unwrap(), doc);
    drop(store);
    let connection = rusqlite::Connection::open(&db).unwrap();
    let retained: i64 = connection.query_row("SELECT count(*) FROM revisions", [], |r| r.get(0)).unwrap();
    assert!(retained <= 32);
    assert!(retained >= 16);
}

#[test]
fn a_second_writer_is_refused_and_mismatched_backup_does_not_change_binding() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let db = first.path().join("station.db");
    let binding = first.path().join("binding");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    assert!(Store::open(&db, &binding).is_err());
    let other = Store::initialize(
        &second.path().join("station.db"),
        &second.path().join("binding"),
        &document(),
        &TargetProfile::default(),
    )
    .unwrap();
    let wrong = second.path().join("wrong-backup.db");
    other.backup(&wrong).unwrap();
    let before = std::fs::read(&binding).unwrap();
    drop(store);
    assert!(matches!(Store::restore(&db, &binding, &wrong), Err(Error::BindingMismatch)));
    assert_eq!(std::fs::read(&binding).unwrap(), before);
}

#[test]
fn adoption_of_an_unbound_copy_rotates_epoch_instead_of_reusing_old_cursors() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    let old = store.heads().unwrap().saved;
    drop(store);
    std::fs::remove_file(&binding).unwrap();
    let adopted = Store::adopt(&db, &binding).unwrap();
    assert_eq!(adopted.identity().store_id, old.store_id);
    assert_ne!(adopted.identity().recovery_epoch, old.recovery_epoch);
    drop(adopted);
    let expected = pending(&binding, true);
    let resumed = Store::resume_adoption(&db, &binding).unwrap();
    assert_eq!(resumed.identity().recovery_epoch, expected.recovery_epoch);
}

#[test]
fn explicitly_pinned_engine_loaded_revision_survives_metadata_apply_and_many_saves() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = document();
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let loaded = store.heads().unwrap().saved;
    store.pin_engine_revision(Some(&loaded)).unwrap();
    doc.codeplug.id = "metadata-only".into();
    let selected = store.commit(&loaded, &doc, &TargetProfile::default(), "metadata").unwrap();
    let apply = store.select_apply(&selected, "metadata-apply").unwrap();
    store.record_initialized(&apply).unwrap();
    let mut saved = selected;
    for i in 0..35 {
        doc.subscriber.issi += 1;
        saved = store
            .commit(&saved, &doc, &TargetProfile::default(), &format!("later-{i}"))
            .unwrap();
    }
    assert!(store.read_revision(&loaded).is_ok());
    store.pin_engine_revision(None).unwrap();
    store.commit(&saved, &doc, &TargetProfile::default(), "release-pin").unwrap();
    assert!(matches!(store.read_revision(&loaded), Err(Error::NotFound)));
}

#[test]
fn explicit_restore_can_replace_corruption_without_guessing_a_new_identity() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let backup = dir.path().join("backup.db");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    let id = store.identity().store_id.clone();
    store.backup(&backup).unwrap();
    drop(store);
    std::fs::write(&db, b"intentionally corrupted station database").unwrap();
    assert!(Store::open(&db, &binding).is_err());
    let restored = Store::restore(&db, &binding, &backup).unwrap();
    assert_eq!(restored.identity().store_id, id);
}

use tetra_station::model::*;
use tetra_station::{Error, Store, TargetProfile, compile, import_legacy};

fn document() -> StationDocument {
    import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document
}

#[test]
fn legacy_empty_defaults_and_frequency_direction_are_preserved() {
    let doc = document();
    assert!(doc.codeplug.startup.raw_attach_groups.is_empty());
    assert!(doc.codeplug.startup.enabled_scanlists.is_empty());
    let input = r#"
config_version="0.6"
stack_mode="Ms"
[phy_io]
backend="SoapySdr"
[phy_io.soapysdr]
tx_freq=439825000
rx_freq=430425000
[net_info]
mcc=901
mnc=9999
[ms]
issi=1000001
attach_groups=[0,25]
"#;
    let migrated = import_legacy(input).unwrap();
    assert_eq!(migrated.document.legacy_seeds.initial_downlink_hz, Some(439825000.0));
    assert_eq!(migrated.document.legacy_seeds.initial_uplink_hz, Some(430425000.0));
    assert_eq!(migrated.document.codeplug.startup.raw_attach_groups, vec![0, 25]);
    let cfg = tetra_station::materialize_engine(
        &migrated.document,
        &TargetProfile::default(),
        migrated.host_device.as_ref().unwrap(),
        None,
    )
    .unwrap()
    .stack_config()
    .unwrap();
    assert_eq!(cfg.phy_io.soapysdr.unwrap().dl_freq, 439825000.0);
    assert!(migrated.warnings.iter().any(|w| w.contains("zero")));
    assert_eq!(import_legacy(input).unwrap().document, migrated.document);
}

#[test]
fn fingerprints_separate_metadata_from_engine_semantics() {
    let mut doc = document();
    doc.codeplug.folders.push(Folder {
        id: "f".into(),
        name: "Before".into(),
        order: 0,
    });
    let before = compile(&doc, &TargetProfile::default()).unwrap();
    doc.codeplug.folders[0].name = "After".into();
    doc.codeplug.features.home_display = Some(HomeDisplay { enabled: true, pid: 130 });
    assert_eq!(
        before.engine_fingerprint,
        compile(&doc, &TargetProfile::default()).unwrap().engine_fingerprint
    );
    doc.subscriber.issi += 1;
    assert_ne!(
        before.engine_fingerprint,
        compile(&doc, &TargetProfile::default()).unwrap().engine_fingerprint
    );
    assert_ne!(
        before.engine_fingerprint,
        compile(&document(), &TargetProfile::handset()).unwrap().engine_fingerprint
    );
}

#[test]
fn references_and_target_bounds_fail_before_commit() {
    let mut doc = document();
    doc.codeplug.acquisition.push("missing".into());
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    doc.codeplug.acquisition.clear();
    doc.codeplug.frequency_lists.push(FrequencyList {
        id: "list".into(),
        name: "List".into(),
        order: 0,
        dwell_ms_hint: 1000,
        source: FrequencySource::Range {
            band: 4,
            start_carrier: 0,
            stop_carrier: 16,
            step: 1,
            offsets_hz: vec![0],
        },
    });
    doc.codeplug.acquisition.push("list".into());
    assert!(compile(&doc, &TargetProfile::handset()).is_err());
    assert_eq!(compile(&doc, &TargetProfile::default()).unwrap().scan_candidates_hz.len(), 17);
    doc.codeplug.startup.raw_attach_groups = (0..64).collect();
    assert!(compile(&doc, &TargetProfile::default()).is_err());
}

#[test]
fn saved_boot_and_last_good_are_distinct_and_apply_pins_exact_target() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("station.binding");
    let mut doc = document();
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap();
    doc.subscriber.issi += 1;
    let saved = store.commit(&original.saved, &doc, &TargetProfile::default(), "save-1").unwrap();
    assert_eq!(store.read_revision(&saved).unwrap(), doc);
    assert_eq!(store.heads().unwrap().boot_selected, original.boot_selected);
    assert!(store.heads().unwrap().last_good.is_none());
    assert_eq!(
        store.commit(&original.saved, &doc, &TargetProfile::default(), "save-1").unwrap(),
        saved
    );
    assert!(matches!(
        store.commit(&original.saved, &doc, &TargetProfile::default(), "save-stale"),
        Err(Error::Conflict)
    ));
    let applying = store.select_apply(&saved, "apply-1").unwrap();
    doc.subscriber.issi += 1;
    let later = store.commit(&saved, &doc, &TargetProfile::default(), "save-2").unwrap();
    assert_eq!(store.applying().unwrap().unwrap().revision, saved);
    assert_eq!(store.heads().unwrap().boot_selected, saved);
    store.record_initialized(&applying).unwrap();
    assert_eq!(store.heads().unwrap().last_good, Some(saved.clone()));
    drop(store);
    let reopened = Store::open(&db, &binding).unwrap();
    assert_eq!(reopened.heads().unwrap().saved, later);
    assert_eq!(reopened.heads().unwrap().boot_selected, saved);
}

#[test]
fn initialized_engine_ack_preserves_a_different_future_boot_selection() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("station.binding");
    let mut doc = document();
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let active = store.heads().unwrap().saved;
    let observed = store.select_apply(&active, "active-engine").unwrap();
    store.record_initialized(&observed).unwrap();
    doc.subscriber.issi += 1;
    let future = store
        .commit(&active, &doc, &TargetProfile::default(), "future-programming")
        .unwrap();
    store.select_startup(&future).unwrap();

    let mut wrong = observed.clone();
    wrong.engine_fingerprint = "not-the-observed-fingerprint".into();
    assert!(matches!(store.record_initialized(&wrong), Err(Error::Conflict)));
    store.record_initialized(&observed).unwrap();
    let heads = store.heads().unwrap();
    assert_eq!(heads.boot_selected, future);
    assert_eq!(heads.saved, future);
    assert_eq!(heads.last_good, Some(active));
    assert!(store.applying().unwrap().is_none());
    drop(store);
    assert_eq!(Store::open(&db, &binding).unwrap().heads().unwrap().boot_selected, future);
}

#[test]
fn missing_corrupt_and_newer_stores_never_initialize_implicitly() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("station.binding");
    assert!(Store::open(&db, &binding).is_err());
    assert!(!db.exists());
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    drop(store);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.pragma_update(None, "user_version", 999).unwrap();
    drop(c);
    assert!(matches!(Store::open(&db, &binding), Err(Error::Schema(999))));
    std::fs::write(&db, b"broken SQLite").unwrap();
    assert!(Store::open(&db, &binding).is_err());
    assert_eq!(std::fs::read(&db).unwrap(), b"broken SQLite");
}

#[test]
fn backup_restore_changes_tokens_without_erasing_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("station.binding");
    let backup = dir.path().join("backup.db");
    let store = Store::initialize(&db, &binding, &document(), &TargetProfile::default()).unwrap();
    let token = store.heads().unwrap().saved;
    store.backup(&backup).unwrap();
    drop(store);
    let restored = Store::restore(&db, &binding, &backup).unwrap();
    assert_ne!(restored.heads().unwrap().saved.recovery_epoch, token.recovery_epoch);
    assert!(matches!(restored.read_revision(&token), Err(Error::BindingMismatch)));
    assert_eq!(restored.read_revision(&restored.heads().unwrap().saved).unwrap(), document());
}

use std::collections::BTreeMap;

use tetra_station::{
    Error, Store, TargetProfile, compile, import_legacy, materialize_engine, materialize_with_intent, migrate_document_v1, model::*,
    resolve_startup, shared::*,
};

fn document() -> StationDocument {
    let mut document = import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document;
    let cp = &mut document.codeplug;
    cp.networks[0].duplex.insert(7, 9_400_000);
    cp.networks.push(Network {
        id: "visited".into(),
        name: Some("Visited".into()),
        order: 1,
        mcc: 902,
        mnc: 100,
        priority_hint: 0,
        duplex: BTreeMap::from([(7, 10_000_000)]),
    });
    cp.folders.push(Folder {
        id: "home".into(),
        name: "Home".into(),
        order: 0,
    });
    cp.talkgroups = vec![
        Talkgroup {
            id: "second".into(),
            name: "Second".into(),
            order: 2,
            gssi: 102,
            folder: Some("home".into()),
            class_of_usage_hint: None,
        },
        Talkgroup {
            id: "first".into(),
            name: "First".into(),
            order: 1,
            gssi: 101,
            folder: Some("home".into()),
            class_of_usage_hint: None,
        },
    ];
    cp.scanlists.push(Scanlist {
        id: "monitor".into(),
        name: "Monitor".into(),
        order: 0,
        talkgroups: vec!["second".into(), "first".into()],
    });
    cp.talkgroups.sort_by_key(|g| g.order);
    document
}

fn device() -> DeviceConfig {
    DeviceConfig {
        backend: PhyBackend::None,
        soapysdr: None,
    }
}
fn stamp() -> EventTime {
    EventTime {
        boot_id: "v2-test".into(),
        monotonic_ms: 0,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}

#[test]
fn network_duplex_is_explicit_scoped_and_part_of_the_effective_snapshot() {
    let doc = document();
    let compiled = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(
        compiled.duplex_for_network(901, 9999).unwrap().overrides,
        Some(vec![(7, 9_400_000)])
    );
    assert_eq!(
        compiled.duplex_for_network(902, 100).unwrap().overrides,
        Some(vec![(7, 10_000_000)])
    );
    assert!(compiled.duplex_for_network(1, 1).is_err());
    let mut edited = doc.clone();
    edited.codeplug.networks[1].duplex.insert(7, 11_000_000);
    let changed = materialize_engine(&edited, &TargetProfile::default(), &device(), None).unwrap();
    assert_ne!(compiled.engine_fingerprint, changed.engine_fingerprint);
    edited.codeplug.networks[1].duplex.insert(8, 12_000_000);
    assert!(compile(&edited, &TargetProfile::default()).is_err());
    assert!(tetra_station::export_legacy(&doc).is_err());
    let mut json = serde_json::to_value(&doc).unwrap();
    json["device"] = serde_json::json!({"backend":"SoapySdr","soapysdr":null});
    assert!(serde_json::from_value::<StationDocument>(json).is_err());
}

#[test]
fn host_hardware_changes_only_effective_fingerprint_and_bootstrap_may_inhibit_engine() {
    let imported = import_legacy(include_str!("../../../example_config/config-ms.toml")).unwrap();
    let hardware = imported.host_device.unwrap();
    let compiled = compile(&imported.document, &TargetProfile::default()).unwrap();
    assert!(compiled.stack_config().unwrap().phy_io.soapysdr.is_none());
    let actual = materialize_engine(&imported.document, &TargetProfile::default(), &hardware, None).unwrap();
    let mut changed_hardware = hardware.clone();
    changed_hardware.soapysdr.as_mut().unwrap().ppm_error += 1.0;
    let changed = materialize_engine(&imported.document, &TargetProfile::default(), &changed_hardware, None).unwrap();
    assert_eq!(actual.programming_fingerprint, changed.programming_fingerprint);
    assert_ne!(actual.engine_fingerprint, changed.engine_fingerprint);
    assert!(actual.stack_config().unwrap().phy_io.soapysdr.is_some());
    assert!(!serde_json::to_string(&imported.document).unwrap().contains("\"device\""));
    let fragment = tetra_station::host_device_toml(&hardware).unwrap();
    assert!(fragment.contains("[device]"));
    assert!(fragment.contains("[device.soapysdr]"));
}

#[test]
fn programmed_folder_scanlist_and_explicit_group_resolve_deterministically_without_ptt() {
    let mut doc = document();
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            folder: Some("home".into()),
            ..Default::default()
        },
    };
    let folder = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(folder.startup_operator.selected_talkgroup.as_deref(), Some("first"));
    assert_eq!(folder.initial_groups, vec![101]);
    assert_eq!(folder.startup_operator.manual_talkgroups, vec!["first"]);
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            scanlist: Some("monitor".into()),
            ..Default::default()
        },
    };
    let scanlist = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(scanlist.startup_operator.selected_talkgroup.as_deref(), Some("second"));
    assert_eq!(scanlist.initial_groups, vec![101, 102]);
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            folder: Some("home".into()),
            scanlist: Some("monitor".into()),
            ..Default::default()
        },
    };
    assert_eq!(resolve_startup(&doc, None).unwrap().0.selected_talkgroup.as_deref(), Some("first"));
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            talkgroup: Some("second".into()),
            ..Default::default()
        },
    };
    let explicit = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(explicit.startup_operator.selected_talkgroup.as_deref(), Some("second"));
    assert_eq!(explicit.initial_groups, vec![102]);
    assert!(!serde_json::to_string(&explicit.startup_operator).unwrap().contains("ptt"));
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            talkgroup: Some("deleted".into()),
            ..Default::default()
        },
    };
    assert!(compile(&doc, &TargetProfile::default()).is_err());
}

#[test]
fn last_valid_falls_back_explicitly_but_same_host_restart_preserves_current_intent() {
    let mut doc = document();
    let fallback = HomeSelection {
        talkgroup: Some("first".into()),
        ..Default::default()
    };
    doc.codeplug.startup.choice = StartupChoice::LastValid {
        fallback: fallback.clone(),
    };
    let remembered = OperatorState {
        selected_talkgroup: Some("second".into()),
        enabled_scanlists: vec!["monitor".into()],
        ..Default::default()
    };
    let chosen = materialize_engine(&doc, &TargetProfile::default(), &device(), Some(&remembered)).unwrap();
    assert_eq!(chosen.startup_operator, remembered);
    assert_eq!(chosen.initial_groups, vec![101, 102]);
    let invalid = OperatorState {
        selected_talkgroup: Some("removed".into()),
        ..remembered.clone()
    };
    let fallback_result = materialize_engine(&doc, &TargetProfile::default(), &device(), Some(&invalid)).unwrap();
    assert_eq!(fallback_result.startup_operator.selected_talkgroup.as_deref(), Some("first"));
    assert!(!fallback_result.warnings.is_empty());
    assert!(materialize_with_intent(&doc, &TargetProfile::default(), &device(), &invalid).is_err());
    doc.codeplug.startup.choice = StartupChoice::Programmed { home: fallback };
    let carry = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &remembered).unwrap();
    assert_eq!(carry.startup_operator, remembered);
    assert_eq!(carry.engine_fingerprint, chosen.engine_fingerprint);
    let metadata = OperatorState {
        selected_talkgroup: Some("first".into()),
        ..remembered
    };
    let metadata_only = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &metadata).unwrap();
    assert_eq!(carry.engine_fingerprint, metadata_only.engine_fingerprint);
    assert_eq!(metadata_only.startup_operator.selected_talkgroup.as_deref(), Some("first"));
}

#[test]
fn startup_home_references_and_affiliation_capacity_fail_before_save() {
    let mut doc = document();
    doc.codeplug.folders.push(Folder {
        id: "empty".into(),
        name: "Empty".into(),
        order: 2,
    });
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            folder: Some("empty".into()),
            ..Default::default()
        },
    };
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            talkgroup: Some("first".into()),
            folder: Some("empty".into()),
            ..Default::default()
        },
    };
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            scanlist: Some("monitor".into()),
            ..Default::default()
        },
    };
    doc.codeplug.startup.raw_attach_groups = (1..=62).collect();
    assert!(compile(&doc, &TargetProfile::default()).is_err());
}

#[test]
fn explicit_v1_json_migration_preserves_hardware_and_global_duplex_as_separate_authorities() {
    let mut legacy = serde_json::to_value(document()).unwrap();
    legacy["schema_version"] = 1.into();
    legacy["device"] = serde_json::to_value(device()).unwrap();
    legacy["codeplug"]["duplex"] = serde_json::json!({"7":9_400_000});
    for network in legacy["codeplug"]["networks"].as_array_mut().unwrap() {
        network.as_object_mut().unwrap().remove("duplex");
    }
    legacy["codeplug"]["startup"].as_object_mut().unwrap().remove("choice");
    let migrated = migrate_document_v1(&legacy.to_string()).unwrap();
    assert_eq!(migrated.document.schema_version, 2);
    assert_eq!(migrated.host_device, Some(device()));
    assert!(
        migrated
            .document
            .codeplug
            .networks
            .iter()
            .all(|n| n.duplex.get(&7) == Some(&9_400_000))
    );
    assert_eq!(migrated.document.codeplug.startup.choice, StartupChoice::default());
    assert_eq!(migrated.document.codeplug.talkgroups[0].id, "first");
    legacy["codeplug"]["networks"] = serde_json::json!([]);
    assert!(migrate_document_v1(&legacy.to_string()).is_err());
}

#[test]
fn per_network_settings_and_effective_activation_roundtrip_without_mutating_shared_data() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = document();
    doc.codeplug.startup.choice = StartupChoice::LastValid {
        fallback: HomeSelection {
            folder: Some("home".into()),
            ..Default::default()
        },
    };
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let head = store.heads().unwrap();
    let effective = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    let selection = store.select_apply_effective(&head.saved, "effective-apply", &effective).unwrap();
    assert_eq!(selection.engine_fingerprint, effective.engine_fingerprint);
    store.record_initialized(&selection).unwrap();
    store
        .record_gap(&RecordingGap {
            started: stamp(),
            ended: None,
            known_dropped: None,
            unknown_tail: true,
            reason: "test tail".into(),
        })
        .unwrap();
    let cursor = store.sync_status().unwrap().head;
    assert_eq!(store.read_revision(&head.saved).unwrap(), doc);
    let mut other = effective.clone();
    other.programming_fingerprint = "different".into();
    assert!(matches!(
        store.select_apply_effective(&head.saved, "bad", &other),
        Err(Error::Validation(_))
    ));
    drop(store);
    let reopened = Store::open(&db, &binding).unwrap();
    assert_eq!(reopened.read_revision(&head.saved).unwrap(), doc);
    assert_eq!(reopened.sync_status().unwrap().head, cursor);
    assert!(reopened.legacy_devices().unwrap().is_empty());
}

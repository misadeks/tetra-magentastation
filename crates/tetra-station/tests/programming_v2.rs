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
    assert_ne!(compiled.engine_settings, changed.engine_settings);
    edited.codeplug.networks[1].duplex.insert(8, 12_000_000);
    assert!(compile(&edited, &TargetProfile::default()).is_err());
    assert!(tetra_station::export_legacy(&doc).is_err());
    let mut json = serde_json::to_value(&doc).unwrap();
    json["device"] = serde_json::json!({"backend":"SoapySdr","soapysdr":null});
    assert!(serde_json::from_value::<StationDocument>(json).is_err());
}

#[test]
fn host_hardware_changes_actual_settings_without_modifying_programming() {
    let imported = import_legacy(include_str!("../../../example_config/config-ms.toml")).unwrap();
    let hardware = imported.host_device.unwrap();
    let compiled = compile(&imported.document, &TargetProfile::default()).unwrap();
    assert!(compiled.stack_config().unwrap().phy_io.soapysdr.is_none());
    let actual = materialize_engine(&imported.document, &TargetProfile::default(), &hardware, None).unwrap();
    let mut changed_hardware = hardware.clone();
    changed_hardware.soapysdr.as_mut().unwrap().ppm_error += 1.0;
    let changed = materialize_engine(&imported.document, &TargetProfile::default(), &changed_hardware, None).unwrap();
    assert_eq!(actual.engine_settings["programming"], changed.engine_settings["programming"]);
    assert_ne!(actual.engine_settings, changed.engine_settings);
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
    assert_eq!(carry.engine_settings, chosen.engine_settings);
    assert_eq!(carry.initial_groups, chosen.initial_groups);
    let metadata = OperatorState {
        selected_talkgroup: Some("first".into()),
        ..remembered
    };
    let metadata_only = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &metadata).unwrap();
    assert_eq!(carry.engine_settings, metadata_only.engine_settings);
    assert_eq!(metadata_only.startup_operator.selected_talkgroup.as_deref(), Some("first"));
}

#[test]
fn operator_home_and_manual_groups_do_not_become_permanent_engine_base_affiliations() {
    let mut doc = document();
    doc.codeplug.startup.raw_attach_groups = vec![42];
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            talkgroup: Some("first".into()),
            ..Default::default()
        },
    };
    let home = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(home.initial_groups, vec![42, 101]);
    assert_eq!(home.stack_config().unwrap().ms.unwrap().attach_groups, vec![42]);
    let manual = OperatorState {
        selected_talkgroup: Some("second".into()),
        manual_talkgroups: vec!["second".into()],
        ..Default::default()
    };
    let running = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &manual).unwrap();
    assert_eq!(running.initial_groups, vec![42, 102]);
    assert_eq!(running.stack_config().unwrap().ms.unwrap().attach_groups, vec![42]);
    let detached = OperatorState {
        manual_talkgroups: Vec::new(),
        ..manual
    };
    let after = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &detached).unwrap();
    assert_eq!(after.initial_groups, vec![42]);
    assert_eq!(after.stack_config().unwrap().ms.unwrap().attach_groups, vec![42]);
    assert_eq!(running.engine_settings, after.engine_settings);
}

#[test]
fn live_intent_and_future_startup_changes_do_not_change_immutable_radio_identity() {
    let mut doc = document();
    let initialized = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    let current = OperatorState {
        selected_talkgroup: Some("second".into()),
        enabled_scanlists: vec!["monitor".into()],
        manual_talkgroups: vec!["second".into()],
        ..Default::default()
    };
    let with_live_intent = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &current).unwrap();
    assert_eq!(with_live_intent.engine_settings, initialized.engine_settings);
    assert_ne!(with_live_intent.initial_groups, initialized.initial_groups);
    doc.codeplug.folders[0].name = "Renamed while active".into();
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            talkgroup: Some("first".into()),
            ..Default::default()
        },
    };
    let metadata_apply = materialize_with_intent(&doc, &TargetProfile::default(), &device(), &current).unwrap();
    assert_eq!(metadata_apply.engine_settings, initialized.engine_settings);
    assert_eq!(metadata_apply.startup_operator, current);
    assert_eq!(metadata_apply.initial_groups, with_live_intent.initial_groups);
    let cold = materialize_engine(&doc, &TargetProfile::default(), &device(), Some(&current)).unwrap();
    assert_eq!(cold.startup_operator.selected_talkgroup.as_deref(), Some("first"));
    assert_eq!(cold.engine_settings, metadata_apply.engine_settings);
    assert_ne!(
        cold.startup_operator.manual_talkgroups,
        metadata_apply.startup_operator.manual_talkgroups
    );
    doc.codeplug.startup.enabled_scanlists = vec!["monitor".into()];
    assert_ne!(
        materialize_with_intent(&doc, &TargetProfile::default(), &device(), &current)
            .unwrap()
            .engine_settings,
        initialized.engine_settings
    );
    doc.codeplug.startup.enabled_scanlists.clear();
    doc.codeplug.networks[1].duplex.insert(7, 12_000_000);
    assert_ne!(
        materialize_with_intent(&doc, &TargetProfile::default(), &device(), &current)
            .unwrap()
            .engine_settings,
        initialized.engine_settings
    );
}

#[test]
fn legacy_offline_home_network_and_contacts_are_authored_not_invented() {
    let source = format!(
        "{}\n[[contact]]\nname='Dispatcher'\nissi=42\n",
        include_str!("../../../example_config/config-offline.toml")
    );
    let imported = import_legacy(&source).unwrap();
    assert_eq!(imported.host_device, Some(device()));
    assert_eq!(imported.document.codeplug.networks.len(), 1);
    let home = &imported.document.codeplug.networks[0];
    assert_eq!((home.mcc, home.mnc), (901, 9999));
    assert_eq!(home.id, imported.document.codeplug.home_network);
    assert_eq!(imported.contacts.len(), 1);
    assert_eq!(imported.contacts[0].target, ContactTarget::Issi { issi: 42 });
    let mut older = serde_json::to_value(imported.document).unwrap();
    older["codeplug"]["contacts"] = serde_json::to_value(&imported.contacts).unwrap();
    older["schema_version"] = 1.into();
    older["device"] = serde_json::to_value(device()).unwrap();
    older["codeplug"]["networks"] = serde_json::json!([]);
    older["codeplug"]["home_network"] = "".into();
    older["codeplug"]["duplex"] = serde_json::json!({});
    assert!(matches!(migrate_document_v1(&older.to_string()),Err(Error::Validation(message)) if message.contains("explicit home network")));
    assert_eq!(older["codeplug"]["contacts"].as_array().unwrap().len(), 1);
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
fn home_folder_affiliates_only_one_group_even_when_the_folder_exceeds_mm_capacity() {
    let mut doc = document();
    doc.codeplug.talkgroups.clear();
    for gssi in 1..=200 {
        doc.codeplug.talkgroups.push(Talkgroup {
            id: format!("tg-{gssi}"),
            name: format!("Group {gssi}"),
            order: gssi,
            gssi,
            folder: Some("home".into()),
            class_of_usage_hint: None,
        });
    }
    doc.codeplug.scanlists.clear();
    doc.codeplug.startup.choice = StartupChoice::Programmed {
        home: HomeSelection {
            folder: Some("home".into()),
            ..Default::default()
        },
    };
    let effective = materialize_engine(&doc, &TargetProfile::default(), &device(), None).unwrap();
    assert_eq!(effective.initial_groups, vec![1]);
    assert_eq!(effective.startup_operator.selected_talkgroup.as_deref(), Some("tg-1"));
    assert_eq!(effective.startup_operator.manual_talkgroups, vec!["tg-1"]);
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
fn portable_v1_import_uses_real_station_identity_without_any_host_hardware_input() {
    let mut actual = document();
    actual.subscriber.issi = 42;
    let before = actual.subscriber.clone();
    let mut old = serde_json::to_value(actual.portable_codeplug()).unwrap();
    old["schema_version"] = 1.into();
    old["codeplug"]["duplex"] = serde_json::json!({"7":9_400_000});
    for network in old["codeplug"]["networks"].as_array_mut().unwrap() {
        network.as_object_mut().unwrap().remove("duplex");
    }
    old["codeplug"]["startup"].as_object_mut().unwrap().remove("choice");
    let migrated = tetra_station::migrate_codeplug_v1(&old.to_string()).unwrap();
    actual.codeplug = migrated.codeplug;
    assert_eq!(actual.subscriber, before);
    assert!(
        actual
            .codeplug
            .networks
            .iter()
            .all(|network| network.duplex.get(&7) == Some(&9_400_000))
    );
    assert!(!migrated.warnings.is_empty());
    compile(&actual, &TargetProfile::default()).unwrap();
    old["device"] = serde_json::json!({"backend":"None"});
    assert!(tetra_station::migrate_codeplug_v1(&old.to_string()).is_err());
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
    let selection = store.select_apply(&head.saved, "apply-settings").unwrap();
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
    assert_eq!(selection.revision, head.saved);
    assert_eq!(
        store.compiled_revision(&head.saved).unwrap().initial_groups,
        effective.initial_groups
    );
    drop(store);
    let reopened = Store::open(&db, &binding).unwrap();
    assert_eq!(reopened.read_revision(&head.saved).unwrap(), doc);
    assert_eq!(reopened.sync_status().unwrap().head, cursor);
}

#[test]
fn relational_revision_preserves_complete_document_order_and_compiles_only_when_requested() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = document();
    doc.codeplug.talkgroups.reverse();
    doc.codeplug.networks.reverse();
    let store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let saved = store.heads().unwrap().saved;
    assert_eq!(store.read_revision(&saved).unwrap(), doc);
    let expected = compile(&doc, &TargetProfile::default()).unwrap();
    assert_eq!(store.compiled_revision(&saved).unwrap().engine_settings, expected.engine_settings);
    drop(store);
    let c = rusqlite::Connection::open(&db).unwrap();
    let names = c
        .prepare("SELECT id FROM networks WHERE revision_id=? ORDER BY position")
        .unwrap()
        .query_map([&saved.revision_id], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(names, doc.codeplug.networks.iter().map(|n| n.id.clone()).collect::<Vec<_>>());
    assert_eq!(
        c.query_row(
            "SELECT target_id FROM target_profiles WHERE revision_id=?",
            [&saved.revision_id],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        TargetProfile::default().target_id
    );
}

use tetra_station::{Error, Store, TargetProfile, import_legacy, model::*, shared::*};

fn relational_store(database: &std::path::Path, hardware: &DeviceConfig, version: i64) {
    let c = rusqlite::Connection::open(database).unwrap();
    c.pragma_update(None, "foreign_keys", false).unwrap();
    let tx = c.unchecked_transaction().unwrap();
    tx.execute_batch(include_str!("fixtures/relational_v1.sql")).unwrap();
    let backend = match hardware.backend {
        PhyBackend::None => "None",
        PhyBackend::SoapySdr => "SoapySdr",
        _ => panic!(),
    };
    tx.execute(
        "UPDATE device SET backend=?,programming=?",
        rusqlite::params![backend, hardware.soapysdr.as_ref().map(|d| serde_json::to_string(d).unwrap())],
    )
    .unwrap();
    if version == 2 {
        tx.execute_batch("
            CREATE TABLE revision_settings AS SELECT revision_id,seeds,features FROM device;
            CREATE TABLE legacy_host_devices AS SELECT revision_id,json_object('backend',backend,'soapysdr',json(programming)) programming FROM device;
            CREATE TABLE network_duplex AS SELECT r.id revision_id,n.value->>'$.id' network_id,
                CAST(d.key AS INTEGER) idx,d.value hz FROM old_documents r,json_each(r.document,'$.codeplug.networks') n,json_each(n.value,'$.duplex') d;
            CREATE TABLE startup_home AS SELECT id revision_id,document->>'$.codeplug.startup.choice.mode' mode,
                COALESCE(document->>'$.codeplug.startup.choice.home.talkgroup',document->>'$.codeplug.startup.choice.fallback.talkgroup') talkgroup_id,
                COALESCE(document->>'$.codeplug.startup.choice.home.folder',document->>'$.codeplug.startup.choice.fallback.folder') folder_id,
                COALESCE(document->>'$.codeplug.startup.choice.home.scanlist',document->>'$.codeplug.startup.choice.fallback.scanlist') scanlist_id
                FROM old_documents;
            DROP TABLE device;
            DROP TABLE duplex;
            PRAGMA user_version=2;
        ").unwrap();
    }
    tx.commit().unwrap();
}

fn time() -> EventTime {
    EventTime {
        boot_id: "migration-test".into(),
        monotonic_ms: 0,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}

#[test]
fn offline_schema_migration_keeps_revision_identity_heads_shared_data_and_hardware_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let import = import_legacy(include_str!("../../../example_config/config-ms.toml")).unwrap();
    let mut doc = import.document;
    doc.codeplug.networks.push(Network {
        id: "other-network".into(),
        name: None,
        order: 1,
        mcc: 902,
        mnc: 100,
        priority_hint: 0,
        duplex: doc.codeplug.networks[0].duplex.clone(),
    });
    let hardware = import.host_device.unwrap();
    let imported_contacts = import.contacts;
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap();
    let activation = store.select_apply(&original.saved, "apply-before-migration").unwrap();
    store.record_initialized(&activation).unwrap();
    doc.subscriber.issi += 1;
    let saved = store
        .commit(&original.saved, &doc, &TargetProfile::default(), "pending-save")
        .unwrap();
    let key = SubmissionKey {
        epoch: store.sync_status().unwrap().submission_epoch,
        key: "pending-outbox".into(),
    };
    let message = store
        .submit_outgoing(
            &key,
            &MessageBody {
                kind: MessageKind::Unitdata,
                peer: None,
                destination: Some(42),
                group: false,
                mcc: None,
                mnc: None,
                pid: None,
                sds_reference: None,
                report_status: None,
                payload: vec![0x80],
                bit_length: 1,
                observed: time(),
            },
        )
        .unwrap();
    let operator = store.update_operator(0, &OperatorState::default(), &doc).unwrap();
    let cursor = store.sync_status().unwrap();
    let binding_before = std::fs::read(&binding).unwrap();
    drop(store);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute(
        "UPDATE revisions SET document=json_set(document,'$.codeplug.contacts',json(?)) WHERE id=?",
        rusqlite::params![serde_json::to_string(&imported_contacts).unwrap(), saved.revision_id],
    )
    .unwrap();
    drop(c);
    relational_store(&db, &hardware, 1);
    assert!(matches!(Store::open(&db, &binding), Err(Error::Schema(1))));
    let migration = Store::migrate_v1(&db, &binding, &TargetProfile::default()).unwrap();
    assert!(migration.backup.is_file());
    assert_eq!(migration.legacy_devices.len(), 2);
    assert!(migration.legacy_devices.iter().all(|d| d.device == hardware));
    assert_eq!(std::fs::read(&binding).unwrap(), binding_before);
    let backup = rusqlite::Connection::open(&migration.backup).unwrap();
    assert_eq!(backup.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(
        backup.query_row("SELECT count(*) FROM device", [], |r| r.get::<_, i64>(0)).unwrap(),
        2
    );
    drop(backup);
    let mut reopened = Store::open(&db, &binding).unwrap();
    let heads = reopened.heads().unwrap();
    assert_eq!(heads.saved, saved);
    assert_eq!(heads.boot_selected, original.boot_selected);
    assert_eq!(heads.last_good, Some(original.saved.clone()));
    assert_eq!(reopened.read_revision(&saved).unwrap(), doc);
    assert_eq!(
        reopened.compiled_revision(&saved).unwrap().stack_config().unwrap().ms.unwrap().issi,
        doc.subscriber.issi
    );
    assert_eq!(reopened.message(&message.id).unwrap().body, message.body);
    assert_eq!(reopened.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Queued);
    assert_eq!(reopened.operator_state().unwrap().version, operator.version);
    let contact_changes = reopened.changes(&cursor.head, 200).unwrap();
    assert_eq!(contact_changes.entries.len(), imported_contacts.len());
    assert!(contact_changes.entries.iter().all(|entry| entry.entity == Entity::Contact));
    for imported in &imported_contacts {
        assert_eq!(reopened.contact(&imported.id).unwrap().contact, *imported);
    }
    assert_eq!(reopened.sync_status().unwrap().submission_epoch, cursor.submission_epoch);
    assert_eq!(
        reopened
            .commit(&original.saved, &doc, &TargetProfile::default(), "pending-save")
            .unwrap(),
        saved
    );
}

#[test]
fn invalid_v1_network_graph_is_not_silently_reset_or_stripped_of_global_duplex() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let import = import_legacy(include_str!("../../../example_config/config-offline.toml")).unwrap();
    let store = Store::initialize(&db, &binding, &import.document, &TargetProfile::default()).unwrap();
    drop(store);
    relational_store(&db, import.host_device.as_ref().unwrap(), 1);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.pragma_update(None, "foreign_keys", false).unwrap();
    c.execute("DELETE FROM networks", []).unwrap();
    c.execute("INSERT INTO duplex SELECT id,7,9400000 FROM revisions", []).unwrap();
    drop(c);
    assert!(Store::migrate_v1(&db, &binding, &TargetProfile::default()).is_err());
    let c = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(c.query_row("SELECT count(*) FROM duplex", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(c.query_row("SELECT count(*) FROM device", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn early_relational_v2_migration_preserves_network_startup_and_user_records_without_old_caches() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let imported = import_legacy(include_str!("../../../example_config/config-ms.toml")).unwrap();
    let mut doc = imported.document;
    let first = doc.codeplug.talkgroups[0].clone();
    doc.codeplug.startup.choice = StartupChoice::LastValid {
        fallback: HomeSelection {
            talkgroup: Some(first.id),
            folder: first.folder,
            scanlist: None,
        },
    };
    doc.codeplug.networks.push(Network {
        id: "independent".into(),
        name: None,
        order: 1,
        mcc: 902,
        mnc: 100,
        priority_hint: 0,
        duplex: std::collections::BTreeMap::from([(7, 10_000_000)]),
    });
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let saved = store.heads().unwrap().saved;
    let selection = store.select_apply(&saved, "pending-operation").unwrap();
    let gap = store
        .record_gap(&RecordingGap {
            started: time(),
            ended: None,
            known_dropped: Some(3),
            unknown_tail: false,
            reason: "known pre-migration drops".into(),
        })
        .unwrap();
    let cursor = store.sync_status().unwrap().head;
    drop(store);
    relational_store(&db, imported.host_device.as_ref().unwrap(), 2);
    assert!(matches!(Store::open(&db, &binding), Err(Error::Validation(_))));
    let migrated = Store::migrate_v1(&db, &binding, &TargetProfile::default()).unwrap();
    assert!(migrated.backup.is_file());
    let mut restored = Store::open(&db, &binding).unwrap();
    assert_eq!(restored.read_revision(&saved).unwrap(), doc);
    assert_eq!(restored.applying().unwrap(), Some(selection.clone()));
    assert_eq!(restored.recording_gaps(1).unwrap()[0].0, gap);
    assert_eq!(restored.sync_status().unwrap().head, cursor);
    assert_eq!(migrated.legacy_devices[0].device, imported.host_device.unwrap());
    restored.record_initialized(&selection).unwrap();
    assert_eq!(restored.heads().unwrap().last_good, Some(saved));
}

#[test]
fn v1_resume_flag_becomes_the_single_startup_policy_with_legacy_defaults_preserved() {
    for resume in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("station.db");
        let binding = dir.path().join("binding");
        let imported = import_legacy(include_str!("../../../example_config/config-offline.toml")).unwrap();
        let mut doc = imported.document;
        doc.codeplug.startup.raw_attach_groups = vec![42];
        let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
        let saved = store.heads().unwrap().saved;
        let operator = store.update_operator(0, &OperatorState::default(), &doc).unwrap();
        drop(store);
        relational_store(&db, imported.host_device.as_ref().unwrap(), 1);
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute(
            "UPDATE operator_state SET body=json_set(body,'$.resume_on_cold_boot',json(?))",
            [if resume { "true" } else { "false" }],
        )
        .unwrap();
        drop(c);
        let receipt = Store::migrate_v1(&db, &binding, &TargetProfile::default()).unwrap();
        assert!(
            receipt
                .warnings
                .iter()
                .any(|message| message.contains(&format!("resume_on_cold_boot={resume}")))
        );
        let restored = Store::open(&db, &binding).unwrap();
        let changed = restored.read_revision(&saved).unwrap();
        assert_eq!(changed.codeplug.startup.raw_attach_groups, vec![42]);
        assert_eq!(
            changed.codeplug.startup.choice,
            if resume {
                StartupChoice::LastValid {
                    fallback: HomeSelection::default(),
                }
            } else {
                StartupChoice::default()
            }
        );
        assert_eq!(restored.operator_state().unwrap().version, operator.version);
        assert!(
            !serde_json::to_string(&restored.operator_state().unwrap())
                .unwrap()
                .contains("resume_on_cold_boot")
        );
        let old = rusqlite::Connection::open(&receipt.backup).unwrap();
        assert_eq!(
            old.query_row("SELECT json_extract(body,'$.resume_on_cold_boot') FROM operator_state", [], |row| {
                row.get::<_, bool>(0)
            })
            .unwrap(),
            resume
        );
    }
}

#[test]
fn snapshot_cleanup_keeps_authored_home_policy_and_moves_old_hardware_out_of_runtime_db() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let imported = import_legacy(include_str!("../../../example_config/config-offline.toml")).unwrap();
    let doc = imported.document;
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let saved = store.heads().unwrap().saved;
    let state = store.update_operator(0, &OperatorState::default(), &doc).unwrap();
    let cursor = store.sync_status().unwrap().head;
    drop(store);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute_batch("CREATE TABLE legacy_host_devices(revision_id TEXT PRIMARY KEY REFERENCES revisions(id),programming TEXT NOT NULL);")
        .unwrap();
    c.execute(
        "INSERT INTO legacy_host_devices VALUES(?,?)",
        rusqlite::params![
            saved.revision_id,
            serde_json::to_string(imported.host_device.as_ref().unwrap()).unwrap()
        ],
    )
    .unwrap();
    c.execute(
        "UPDATE operator_state SET body=json_set(body,'$.resume_on_cold_boot',json('true'))",
        [],
    )
    .unwrap();
    drop(c);
    assert!(matches!(Store::open(&db, &binding), Err(Error::Validation(_))));
    let receipt = Store::migrate_v1(&db, &binding, &TargetProfile::default()).unwrap();
    assert_eq!(receipt.legacy_devices[0].device, imported.host_device.unwrap());
    assert!(
        receipt
            .warnings
            .iter()
            .any(|message| message.contains("authored v2 startup.choice preserved"))
    );
    let restored = Store::open(&db, &binding).unwrap();
    assert_eq!(restored.read_revision(&saved).unwrap(), doc);
    assert_eq!(restored.operator_state().unwrap().version, state.version);
    assert_eq!(restored.sync_status().unwrap().head, cursor);
    drop(restored);
    let c = rusqlite::Connection::open(&db).unwrap();
    assert!(
        !c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='legacy_host_devices')",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );
    let backup = rusqlite::Connection::open(&receipt.backup).unwrap();
    assert_eq!(
        backup
            .query_row("SELECT count(*) FROM legacy_host_devices", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn address_book_migration_uses_only_saved_contacts_and_removes_them_from_every_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let mut doc = import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document;
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let original = store.heads().unwrap();
    doc.subscriber.issi += 1;
    let saved = store
        .commit(&original.saved, &doc, &TargetProfile::default(), "later-programming")
        .unwrap();
    let cursor = store.sync_status().unwrap().head;
    drop(store);
    let old = serde_json::json!([
        {"id":"same","name":"Old name","callsign":null,"order":10,"target":{"kind":"issi","issi":42}},
        {"id":"removed","name":"Removed before saved revision","callsign":null,"order":20,"target":{"kind":"issi","issi":43}}
    ]);
    let latest = serde_json::json!([
        {"id":"same","name":"Saved name","callsign":"DISPATCH","order":99,"target":{"kind":"issi","issi":44}}
    ]);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute(
        "UPDATE revisions SET document=json_set(document,'$.codeplug.contacts',json(?)) WHERE id=?",
        rusqlite::params![old.to_string(), original.saved.revision_id],
    )
    .unwrap();
    c.execute(
        "UPDATE revisions SET document=json_set(document,'$.codeplug.contacts',json(?)) WHERE id=?",
        rusqlite::params![latest.to_string(), saved.revision_id],
    )
    .unwrap();
    c.execute_batch("DROP TABLE address_book;").unwrap();
    drop(c);
    assert!(matches!(Store::open(&db, &binding), Err(Error::Validation(_))));
    let receipt = Store::migrate_v1(&db, &binding, &TargetProfile::default()).unwrap();
    assert!(
        receipt
            .warnings
            .iter()
            .any(|message| message.contains("moved 1 contacts from the saved revision"))
    );
    let restored = Store::open(&db, &binding).unwrap();
    let contacts = restored.contacts_page(None, None, 10).unwrap();
    assert_eq!(contacts.contacts.len(), 1);
    assert_eq!(contacts.contacts[0].contact.id, "same");
    assert_eq!(contacts.contacts[0].contact.name, "Saved name");
    assert!(contacts.contacts[0].version > cursor.sequence as u64);
    assert!(matches!(restored.contact("removed"), Err(Error::NotFound)));
    assert_eq!(restored.heads().unwrap().saved, saved);
    assert_eq!(restored.heads().unwrap().boot_selected, original.boot_selected);
    let changes = restored.changes(&cursor, 10).unwrap();
    assert_eq!(changes.entries.len(), 1);
    assert_eq!(changes.entries[0].entity, Entity::Contact);
    assert_eq!(changes.entries[0].version, changes.entries[0].sequence as u64);
    assert_eq!(contacts.contacts[0].version, changes.entries[0].version);
    drop(restored);
    let c = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM revisions WHERE json_type(document,'$.codeplug.contacts') IS NOT NULL",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    let backup = rusqlite::Connection::open(&receipt.backup).unwrap();
    assert_eq!(
        backup
            .query_row(
                "SELECT json_extract(document,'$.codeplug.contacts[1].id') FROM revisions WHERE id=?",
                [&original.saved.revision_id],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "removed"
    );
}

#[test]
fn saved_contact_conflicts_roll_back_migration_without_overwriting_existing_book_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let doc = import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document;
    let mut store = Store::initialize(&db, &binding, &doc, &TargetProfile::default()).unwrap();
    let existing = Contact {
        id: "conflicting".into(),
        name: "Current shared name".into(),
        callsign: None,
        target: ContactTarget::Issi { issi: 42 },
    };
    let record = store.save_contact(&store.address_book_scope(), 0, &existing, &doc).unwrap();
    let saved = store.heads().unwrap().saved;
    let cursor = store.sync_status().unwrap().head;
    drop(store);
    let legacy = serde_json::json!([
        {"id":"new-before-conflict","name":"Must roll back too","callsign":null,"target":{"kind":"issi","issi":44}},
        {"id":"conflicting","name":"Old codeplug name","callsign":null,"target":{"kind":"issi","issi":43}}
    ]);
    let c = rusqlite::Connection::open(&db).unwrap();
    c.execute(
        "UPDATE revisions SET document=json_set(document,'$.codeplug.contacts',json(?)) WHERE id=?",
        rusqlite::params![legacy.to_string(), saved.revision_id],
    )
    .unwrap();
    drop(c);
    assert!(
        matches!(Store::migrate_v1(&db,&binding,&TargetProfile::default()),Err(Error::Validation(message)) if message.contains("conflicting"))
    );
    let c = rusqlite::Connection::open(&db).unwrap();
    let (version, body): (u32, String) = c
        .query_row("SELECT version,body FROM address_book WHERE id='conflicting'", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(u64::from(version), record.version);
    assert_eq!(serde_json::from_str::<Contact>(&body).unwrap(), existing);
    assert_eq!(
        c.query_row("SELECT count(*) FROM address_book", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(
        c.query_row(
            "SELECT json_array_length(document,'$.codeplug.contacts') FROM revisions WHERE id=?",
            [&saved.revision_id],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        c.query_row("SELECT seq FROM sqlite_sequence WHERE name='journal'", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        cursor.sequence
    );
}

use tetra_station::{Error, Store, TargetProfile, import_legacy, model::*, shared::*};

/// Reconstruct the released schema-1 programming tables around a real populated store.
fn schema_one(database: &std::path::Path, hardware: &DeviceConfig) {
    let c = rusqlite::Connection::open(database).unwrap();
    c.pragma_update(None, "foreign_keys", false).unwrap();
    let tx = c.unchecked_transaction().unwrap();
    tx.execute_batch("
        CREATE TABLE device (
            revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
            backend TEXT NOT NULL CHECK(backend IN ('None','SoapySdr')),
            programming TEXT CHECK(programming IS NULL OR json_valid(programming)),
            seeds TEXT NOT NULL CHECK(json_valid(seeds)), features TEXT NOT NULL CHECK(json_valid(features))
        ) STRICT;
        INSERT INTO device SELECT revision_id,'None',NULL,seeds,features FROM revision_settings;
        DROP TABLE revision_settings;
        DROP TABLE legacy_host_devices;
        CREATE TABLE duplex (
            revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
            idx INTEGER NOT NULL CHECK(idx BETWEEN 0 AND 7), hz INTEGER NOT NULL CHECK(hz>=0),
            PRIMARY KEY(revision_id,idx)
        ) STRICT;
        INSERT INTO duplex SELECT revision_id,idx,MAX(hz) FROM network_duplex GROUP BY revision_id,idx;
        DROP TABLE network_duplex;
        DROP TABLE startup_home;
        CREATE TABLE revisions_v1 (
            id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL UNIQUE,
            parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
            model_version INTEGER NOT NULL CHECK(model_version=1),
            codeplug_id TEXT NOT NULL, home_network TEXT NOT NULL, engine_fingerprint TEXT NOT NULL,
            compiled TEXT NOT NULL CHECK(json_valid(compiled)),
            FOREIGN KEY(id,home_network) REFERENCES networks(revision_id,id) DEFERRABLE INITIALLY DEFERRED
        ) STRICT;
        INSERT INTO revisions_v1 SELECT id,ordinal,parent,1,codeplug_id,home_network,engine_fingerprint,compiled FROM revisions;
        DROP TABLE revisions;
        ALTER TABLE revisions_v1 RENAME TO revisions;
        UPDATE revisions SET engine_fingerprint='v1-stale-cache',compiled=json_set(compiled,'$.compiler_version','tetra-station-engine/1','$.engine_fingerprint','v1-stale-cache');
        UPDATE applies SET engine_fingerprint='v1-stale-cache';
        PRAGMA user_version=1;
    ").unwrap();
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
    schema_one(&db, &hardware);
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
    let reopened = Store::open(&db, &binding).unwrap();
    let heads = reopened.heads().unwrap();
    assert_eq!(heads.saved, saved);
    assert_eq!(heads.boot_selected, original.boot_selected);
    assert_eq!(heads.last_good, Some(original.saved));
    assert_eq!(reopened.read_revision(&saved).unwrap(), doc);
    assert_ne!(reopened.compiled_revision(&saved).unwrap().engine_fingerprint, "v1-stale-cache");
    assert_eq!(reopened.message(&message.id).unwrap().body, message.body);
    assert_eq!(reopened.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Queued);
    assert_eq!(reopened.operator_state().unwrap().version, operator.version);
    assert_eq!(reopened.sync_status().unwrap().head, cursor.head);
    assert_eq!(reopened.sync_status().unwrap().submission_epoch, cursor.submission_epoch);
    assert_eq!(reopened.legacy_devices().unwrap().len(), 2);
}

#[test]
fn invalid_v1_network_graph_is_not_silently_reset_or_stripped_of_global_duplex() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("station.db");
    let binding = dir.path().join("binding");
    let import = import_legacy(include_str!("../../../example_config/config-offline.toml")).unwrap();
    let store = Store::initialize(&db, &binding, &import.document, &TargetProfile::default()).unwrap();
    drop(store);
    schema_one(&db, import.host_device.as_ref().unwrap());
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

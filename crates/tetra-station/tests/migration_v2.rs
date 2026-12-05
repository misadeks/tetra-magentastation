use rusqlite::{Connection, params};
use tetra_station::{
    Error, Store, TargetProfile, import_legacy,
    model::*,
    shared::*,
    store::{BindingState, SCHEMA_VERSION, StoreBinding},
};

const ID: &str = "migration-store";
const EPOCH: &str = "migration-epoch";

fn time() -> EventTime {
    EventTime {
        boot_id: "original-boot".into(),
        monotonic_ms: u64::MAX,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}

fn fixture(directory: &std::path::Path, version: i64) -> (StationDocument, MessageBody, CallBody, AttemptEvidence) {
    let imported = import_legacy(include_str!("../../../example_config/config-ms.toml")).unwrap();
    let doc = imported.document;
    let c = Connection::open(directory.join("station.db")).unwrap();
    c.execute_batch(include_str!("fixtures/published_v2.sql")).unwrap();
    c.execute("INSERT INTO identity VALUES(1,?,?,0,'submission-epoch')", params![ID, EPOCH])
        .unwrap();
    let document = serde_json::to_string(&doc).unwrap();
    let target = serde_json::to_string(&TargetProfile::default()).unwrap();
    c.execute("INSERT INTO revisions VALUES('boot',1,NULL,2,?,?)", params![document, target])
        .unwrap();
    c.execute("INSERT INTO revisions VALUES('saved',2,'boot',2,?,?)", params![document, target])
        .unwrap();
    c.execute("INSERT INTO station_head VALUES(1,'saved','boot','boot')", []).unwrap();
    c.execute("INSERT INTO applies VALUES('exact-apply','saved',0)", []).unwrap();
    let receipt = format!("{:x}", {
        use sha2::{Digest, Sha256};
        Sha256::digest(
            serde_json::to_vec(&(
                tetra_station::RevisionToken {
                    store_id: ID.into(),
                    recovery_epoch: EPOCH.into(),
                    revision_id: "boot".into(),
                },
                &doc,
                TargetProfile::default(),
            ))
            .unwrap(),
        )
    });
    c.execute("INSERT INTO commits VALUES('save-key',?,'boot','saved')", [receipt])
        .unwrap();
    let message = MessageBody {
        kind: MessageKind::SdsTl,
        peer: Some(42),
        destination: Some(43),
        group: false,
        mcc: Some(901),
        mnc: Some(9999),
        pid: Some(130),
        sds_reference: Some(7),
        report_status: None,
        delivery_report_request: None,
        payload: vec![0x80],
        bit_length: 1,
        observed: time(),
    };
    c.execute(
        "INSERT INTO messages VALUES(10,'message',4,'outgoing',?,1,0)",
        [serde_json::to_string(&message).unwrap()],
    )
    .unwrap();
    c.execute("INSERT INTO messages VALUES(11,'deleted-message',9,'incoming','null',0,1)", [])
        .unwrap();
    c.execute(
        "INSERT INTO outbox VALUES('message','submission-epoch','send-key','original-payload-digest','admitted',?)",
        [serde_json::to_string(&time()).unwrap()],
    )
    .unwrap();
    let evidence = AttemptEvidence {
        observed: time(),
        engine_generation: "engine".into(),
        local_handle: Some(u64::MAX),
        local_admission: Some(true),
        admission_reason: None,
        uncertainty_reason: Some("waiting after handoff".into()),
        remote_reference: Some(7),
        remote_peer: None,
        remote_protocol: None,
        local_result: Some(LocalTransferResult::Delayed),
        remote_report: None,
    };
    c.execute(
        "INSERT INTO attempts VALUES('attempt','message','admitted',?)",
        [serde_json::to_string(&evidence).unwrap()],
    )
    .unwrap();
    let call = CallBody {
        direction: Direction::Incoming,
        kind: CallKind::Group,
        peer: Some(99),
        group: Some(101),
        started: time(),
        connected: Some(time()),
        ended: Some(time()),
        end_reason: Some("released".into()),
        interrupted: false,
        live_call_id: Some(1),
        engine_generation: Some("engine".into()),
    };
    c.execute("INSERT INTO calls VALUES(20,'call',3,?,0)", [serde_json::to_string(&call).unwrap()])
        .unwrap();
    c.execute("INSERT INTO calls VALUES(21,'deleted-call',6,'null',1)", []).unwrap();
    let operator = OperatorState {
        selected_contact: Some("contact".into()),
        selected_folder: doc.codeplug.folders.first().map(|f| f.id.clone()),
        enabled_scanlists: doc.codeplug.scanlists.iter().map(|s| s.id.clone()).collect(),
        manual_talkgroups: doc.codeplug.talkgroups.iter().take(1).map(|g| g.id.clone()).collect(),
        selection_mode: SelectionMode::Manual,
        ..Default::default()
    };
    c.execute(
        "INSERT INTO operator_state VALUES(1,8,?)",
        [serde_json::to_string(&operator).unwrap()],
    )
    .unwrap();
    let contact = Contact {
        id: "contact".into(),
        name: "Dispatcher".into(),
        callsign: Some("OPS".into()),
        target: ContactTarget::External {
            gateway: doc.codeplug.gateways[0].id.clone(),
            number: "1234".into(),
        },
    };
    c.execute(
        "INSERT INTO address_book VALUES('contact',7,?,0)",
        [serde_json::to_string(&contact).unwrap()],
    )
    .unwrap();
    let gap = RecordingGap {
        started: time(),
        ended: Some(time()),
        known_dropped: Some(u64::MAX),
        unknown_tail: true,
        reason: "known and unknown loss".into(),
    };
    c.execute(
        "INSERT INTO recording_gaps VALUES(30,'gap',?)",
        [serde_json::to_string(&gap).unwrap()],
    )
    .unwrap();
    c.execute("INSERT INTO journal VALUES(50,'contact','contact',7,'upsert')", [])
        .unwrap();
    c.execute("UPDATE sqlite_sequence SET seq=100 WHERE name='journal'", []).unwrap();
    if version == 1 {
        c.pragma_update(None, "foreign_keys", false).unwrap();
        c.execute_batch(include_str!("fixtures/relational_v1.sql")).unwrap();
        c.execute(
            "UPDATE device SET backend='SoapySdr',programming=?",
            [serde_json::to_string(&imported.host_device.unwrap().soapysdr.unwrap()).unwrap()],
        )
        .unwrap();
        c.execute(
            "UPDATE operator_state SET body=json_set(body,'$.resume_on_cold_boot',json('true'))",
            [],
        )
        .unwrap();
    }
    drop(c);
    std::fs::write(
        directory.join("binding"),
        serde_json::to_vec(&StoreBinding {
            store_id: ID.into(),
            recovery_epoch: EPOCH.into(),
            state: BindingState::Ready,
        })
        .unwrap(),
    )
    .unwrap();
    (doc, message, call, evidence)
}

#[test]
fn migration_preserves_programming_shared_fields_retry_and_pending_activation_for_both_sources() {
    for version in [1, 2] {
        let directory = tempfile::tempdir().unwrap();
        let (mut doc, message, call, evidence) = fixture(directory.path(), version);
        let database = directory.path().join("station.db");
        let binding = directory.path().join("binding");
        let binding_bytes = std::fs::read(&binding).unwrap();
        assert!(matches!(Store::open(&database,&binding),Err(Error::Schema(v)) if v==version));
        let receipt = Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
        let backup = Connection::open(&receipt.backup).unwrap();
        assert_eq!(
            backup.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
            version
        );
        assert_eq!(
            backup
                .query_row("SELECT seq FROM sqlite_sequence WHERE name='journal'", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            100
        );
        drop(backup);
        if version == 1 {
            doc.codeplug.startup.choice = StartupChoice::LastValid {
                fallback: HomeSelection::default(),
            };
        }
        let mut store = Store::open(&database, &binding).unwrap();
        let heads = store.heads().unwrap();
        assert_eq!(heads.saved.revision_id, "saved");
        assert_eq!(heads.boot_selected.revision_id, "boot");
        assert_eq!(heads.last_good.as_ref().unwrap().revision_id, "boot");
        assert_eq!(store.read_revision(&heads.saved).unwrap(), doc);
        assert_eq!(store.message("message").unwrap().body, Some(message));
        assert_eq!(store.message("message").unwrap().version, 4);
        assert_eq!(store.message("message").unwrap().outbox.unwrap().state, OutboxState::Admitted);
        assert_eq!(store.attempts("message").unwrap()[0].evidence, evidence);
        assert_eq!(store.call("call").unwrap().body, Some(call));
        assert!(store.message("deleted-message").unwrap().deleted);
        assert!(store.message("deleted-message").unwrap().body.is_none());
        assert_eq!(store.message("deleted-message").unwrap().version, 9);
        assert!(store.call("deleted-call").unwrap().deleted);
        assert!(store.call("deleted-call").unwrap().body.is_none());
        assert_eq!(store.call("deleted-call").unwrap().version, 6);
        assert_eq!(store.operator_state().unwrap().version, 8);
        assert_eq!(store.operator_state().unwrap().state.selected_contact.as_deref(), Some("contact"));
        assert_eq!(store.contact("contact").unwrap().version, 7);
        assert_eq!(store.contact("contact").unwrap().contact.name, "Dispatcher");
        assert_eq!(store.recording_gaps(1).unwrap()[0].1.known_dropped, Some(u64::MAX));
        assert_eq!(store.sync_status().unwrap().head.sequence, 100);
        let applying = store.applying().unwrap().unwrap();
        assert_eq!(applying.operation_id, "exact-apply");
        store.record_initialized(&applying).unwrap();
        assert!(store.applying().unwrap().is_none());
        assert_eq!(std::fs::read(&binding).unwrap(), binding_bytes);
        if version == 2 {
            let token = store
                .commit(&heads.boot_selected, &doc, &TargetProfile::default(), "save-key")
                .unwrap();
            assert_eq!(token, heads.saved);
        }
        drop(store);
        let c = Connection::open(&database).unwrap();
        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(),
            SCHEMA_VERSION
        );
        assert_eq!(
            c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn initialized_activation_stays_historical_instead_of_becoming_pending_again() {
    let directory = tempfile::tempdir().unwrap();
    fixture(directory.path(), 2);
    let database = directory.path().join("station.db");
    let binding = directory.path().join("binding");
    let c = Connection::open(&database).unwrap();
    c.execute("UPDATE applies SET initialized=1", []).unwrap();
    drop(c);
    Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
    let mut store = Store::open(&database, &binding).unwrap();
    assert!(store.applying().unwrap().is_none());
    let saved = store.heads().unwrap().saved;
    let repeated = store.select_apply(&saved, "exact-apply").unwrap();
    assert!(store.applying().unwrap().is_none());
    store.record_initialized(&repeated).unwrap();
    assert_eq!(store.heads().unwrap().last_good, Some(saved));
}

#[test]
fn legacy_revision_contacts_come_from_saved_only_and_do_not_overwrite_shared_rows() {
    let directory = tempfile::tempdir().unwrap();
    fixture(directory.path(), 1);
    let database = directory.path().join("station.db");
    let binding = directory.path().join("binding");
    let c = Connection::open(&database).unwrap();
    c.execute("INSERT INTO contacts VALUES('boot','removed','Removed',0,NULL,42,NULL,NULL)", [])
        .unwrap();
    c.execute(
        "INSERT INTO contacts VALUES('saved','saved-only','Saved only',0,NULL,43,NULL,NULL)",
        [],
    )
    .unwrap();
    drop(c);
    Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
    let store = Store::open(&database, &binding).unwrap();
    assert!(matches!(store.contact("removed"), Err(Error::NotFound)));
    assert_eq!(
        store.contact("saved-only").unwrap().contact.target,
        ContactTarget::Issi { issi: 43 }
    );
    assert_eq!(store.contact("contact").unwrap().contact.name, "Dispatcher");

    let conflicting = tempfile::tempdir().unwrap();
    fixture(conflicting.path(), 1);
    let db = conflicting.path().join("station.db");
    let c = Connection::open(&db).unwrap();
    c.execute(
        "INSERT INTO contacts VALUES('saved','contact','Different old name',0,NULL,43,NULL,NULL)",
        [],
    )
    .unwrap();
    drop(c);
    assert!(
        matches!(Store::migrate_v1(&db,&conflicting.path().join("binding"),&TargetProfile::default()),
        Err(Error::Validation(message)) if message.contains("contact"))
    );
    let c = Connection::open(&db).unwrap();
    assert_eq!(c.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(
        c.query_row(
            "SELECT json_extract(body,'$.name') FROM address_book WHERE id='contact'",
            [],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "Dispatcher"
    );
}

#[test]
fn invalid_legacy_graph_is_preserved_instead_of_reset() {
    let directory = tempfile::tempdir().unwrap();
    fixture(directory.path(), 1);
    let database = directory.path().join("station.db");
    let c = Connection::open(&database).unwrap();
    c.pragma_update(None, "foreign_keys", false).unwrap();
    c.execute("DELETE FROM networks", []).unwrap();
    drop(c);
    assert!(Store::migrate_v1(&database, &directory.path().join("binding"), &TargetProfile::default()).is_err());
    let c = Connection::open(database).unwrap();
    assert_eq!(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(
        c.query_row("SELECT count(*) FROM revisions", [], |r| r.get::<_, i64>(0)).unwrap(),
        2
    );
}

#[test]
fn migration_keeps_pruned_sequence_high_water_and_recreated_contact_rejects_stale_draft() {
    let directory = tempfile::tempdir().unwrap();
    fixture(directory.path(), 2);
    let database = directory.path().join("station.db");
    let binding = directory.path().join("binding");
    let c = Connection::open(&database).unwrap();
    c.execute("DELETE FROM address_book WHERE id='contact'", []).unwrap();
    c.execute("DELETE FROM journal", []).unwrap();
    c.execute("UPDATE sqlite_sequence SET seq=1000 WHERE name='journal'", []).unwrap();
    c.execute("UPDATE identity SET journal_floor=1000", []).unwrap();
    c.execute("UPDATE operator_state SET body=json_set(body,'$.selected_contact',NULL)", [])
        .unwrap();
    // Simulate older deleted history whose sequence is no longer present in any row.
    c.execute(
        "UPDATE sqlite_sequence SET seq=1000 WHERE name IN ('messages','calls','recording_gaps')",
        [],
    )
    .unwrap();
    drop(c);
    Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
    let mut store = Store::open(&database, &binding).unwrap();
    assert_eq!(store.sync_status().unwrap().head.sequence, 1000);
    let doc = store.read_revision(&store.heads().unwrap().saved).unwrap();
    let contact = Contact {
        id: "contact".into(),
        name: "Recreated".into(),
        callsign: None,
        target: ContactTarget::Issi { issi: 42 },
    };
    let scope = store.address_book_scope();
    let created = store.save_contact(&scope, 0, &contact, &doc).unwrap();
    assert!(created.version > 1000);
    assert!(matches!(store.save_contact(&scope, 7, &contact, &doc), Err(Error::Conflict)));
    let message = MessageBody {
        kind: MessageKind::Unitdata,
        peer: None,
        destination: None,
        group: false,
        mcc: None,
        mnc: None,
        pid: None,
        sds_reference: None,
        report_status: None,
        delivery_report_request: None,
        payload: vec![],
        bit_length: 0,
        observed: time(),
    };
    assert!(store.append_incoming(&message).unwrap().sequence > 1000);
}

#[test]
fn migration_preserves_historical_programs_and_profiles_despite_new_hardware_limits() {
    let directory = tempfile::tempdir().unwrap();
    let (doc, _, _, _) = fixture(directory.path(), 2);
    let database = directory.path().join("station.db");
    let binding = directory.path().join("binding");
    let new_limits = TargetProfile {
        min_frequency_hz: 100_000_000,
        max_frequency_hz: 200_000_000,
        ..Default::default()
    };
    assert!(tetra_station::compile(&doc, &new_limits).is_err());
    Store::migrate_v1(&database, &binding, &new_limits).unwrap();
    let store = Store::open(&database, &binding).unwrap();
    let saved = store.heads().unwrap().saved;
    assert_eq!(store.read_revision(&saved).unwrap(), doc);
    assert_eq!(store.compiled_revision(&saved).unwrap().target, TargetProfile::default());
}

#[test]
fn published_schema_fixture_is_exact_for_the_supported_source() {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch(include_str!("fixtures/published_v2.sql")).unwrap();
    assert_eq!(c.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(), 2);
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM pragma_table_info('revisions') WHERE name IN ('document','target')",
            [],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
}

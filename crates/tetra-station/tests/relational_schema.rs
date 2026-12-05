use rusqlite::{Connection, params};
use tetra_station::{Store, TargetProfile, import_legacy, model::*, shared::*, store::SCHEMA_VERSION};

fn time(value: u64) -> EventTime {
    EventTime {
        boot_id: "relational-tests".into(),
        monotonic_ms: value,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}
fn setup() -> (tempfile::TempDir, Store, StationDocument, TargetProfile) {
    let dir = tempfile::tempdir().unwrap();
    let mut doc = import_legacy(include_str!("../../../example_config/config-ms.toml"))
        .unwrap()
        .document;
    doc.codeplug.frequency_lists.push(FrequencyList {
        id: "range".into(),
        name: "Range".into(),
        order: u32::MAX,
        dwell_ms_hint: u32::MAX,
        source: FrequencySource::Range {
            band: 4,
            start_carrier: 0,
            stop_carrier: 1,
            step: 1,
            offsets_hz: vec![0, 6250, -6250, 12500],
        },
    });
    doc.codeplug.networks[0].priority_hint = u32::MAX;
    doc.codeplug.networks[0].order = u32::MAX;
    doc.codeplug.folders.reverse();
    doc.codeplug.talkgroups.reverse();
    doc.subscriber.registration.initial_mni = true;
    doc.legacy_seeds = LegacySeeds {
        initial_downlink_hz: Some(439_825_000.0),
        initial_uplink_hz: Some(430_425_000.0),
        cell: CellSeed {
            main_carrier: 1593,
            band: 4,
            offset_hz: -6250,
            duplex_index: 7,
            custom_duplex_spacing: Some(9_400_000),
            reverse_operation: true,
            location_area: 42,
            colour_code: 63,
        },
    };
    let target = TargetProfile {
        allowed_sample_rates: vec![600_000, 1_200_000],
        gain_limits: std::collections::BTreeMap::from([("rx:lna".into(), (-10.0, 48.0)), ("tx:dac".into(), (0.0, 10.0))]),
        ..Default::default()
    };
    let store = Store::initialize(&dir.path().join("station.db"), &dir.path().join("binding"), &doc, &target).unwrap();
    (dir, store, doc, target)
}

#[test]
fn all_programming_fields_are_named_relations_and_roundtrip_in_authored_order() {
    let (dir, store, doc, target) = setup();
    let saved = store.heads().unwrap().saved;
    assert_eq!(store.read_revision(&saved).unwrap(), doc);
    assert_eq!(store.compiled_revision(&saved).unwrap().target, target);
    drop(store);
    let c = Connection::open(dir.path().join("station.db")).unwrap();
    assert_eq!(
        c.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(),
        SCHEMA_VERSION
    );
    let names = c
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(names.len(), 38);
    assert!(!names.iter().any(|name| name == "commits" || name == "applies"));
    for table in names {
        let columns = c
            .prepare(&format!("PRAGMA table_info(\"{table}\")"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert!(
            !columns
                .iter()
                .any(|column| matches!(column.as_str(), "document" | "body" | "target" | "evidence" | "updated")),
            "serialized record column remains in {table}"
        );
    }
    let (mcc, mnc, priority): (u16, u16, u32) = c
        .query_row(
            "SELECT mcc,mnc,priority_hint FROM networks WHERE revision_id=?",
            [&saved.revision_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!((mcc, mnc, priority), (901, 9999, u32::MAX));
    assert_eq!(
        c.query_row(
            "SELECT hz FROM network_duplex WHERE revision_id=? AND idx=7",
            [&saved.revision_id],
            |r| r.get::<_, u32>(0)
        )
        .unwrap(),
        9_400_000
    );
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM frequency_offsets WHERE revision_id=?",
            [&saved.revision_id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        4
    );
    assert_eq!(
        c.query_row(
            "SELECT count(*) FROM target_gain_limits WHERE revision_id=?",
            [&saved.revision_id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
}

#[test]
fn foreign_keys_stay_in_one_version_and_numeric_constraints_reject_invalid_sql() {
    let (dir, mut store, mut doc, target) = setup();
    let original = store.heads().unwrap().saved;
    doc.codeplug.folders.push(Folder {
        id: "other-version-only".into(),
        name: "New".into(),
        order: 0,
    });
    let later = store.commit(&original, &doc, &target, "next").unwrap();
    drop(store);
    let c = Connection::open(dir.path().join("station.db")).unwrap();
    c.pragma_update(None, "foreign_keys", true).unwrap();
    assert!(
        c.execute(
            "INSERT INTO talkgroups VALUES(?,'bad',999,'Bad',0,800,'other-version-only',NULL)",
            [&original.revision_id]
        )
        .is_err()
    );
    assert!(
        c.execute(
            "UPDATE networks SET priority_hint=4294967296 WHERE revision_id=?",
            [&later.revision_id]
        )
        .is_err()
    );
    assert!(
        c.execute("UPDATE folders SET display_order=-1 WHERE revision_id=?", [&later.revision_id])
            .is_err()
    );
    assert!(
        c.execute(
            "UPDATE frequency_lists SET dwell_ms_hint=4294967296 WHERE revision_id=?",
            [&later.revision_id]
        )
        .is_err()
    );
    assert!(
        c.execute(
            "INSERT INTO network_duplex VALUES(?,'missing-network',7,9400000)",
            [&later.revision_id]
        )
        .is_err()
    );
    assert!(
        c.execute(
            "INSERT INTO scan_members VALUES(?,'missing-list',0,'missing-group')",
            [&later.revision_id]
        )
        .is_err()
    );
    assert_eq!(
        c.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn unsigned_scalars_use_fixed_big_endian_blobs_and_payloads_are_real_bytes() {
    let (dir, mut store, doc, _) = setup();
    for (index, value) in [0, u64::MAX, i64::MAX as u64 + 1].into_iter().enumerate() {
        let message = MessageBody {
            kind: MessageKind::Unitdata,
            peer: Some(42),
            destination: Some(43),
            group: false,
            mcc: None,
            mnc: None,
            pid: None,
            sds_reference: None,
            report_status: None,
            delivery_report_request: None,
            payload: vec![0x80],
            bit_length: 1,
            observed: time(value),
        };
        let key = SubmissionKey {
            epoch: store.sync_status().unwrap().submission_epoch,
            key: format!("send-{index}"),
        };
        let queued = store.submit_outgoing(&key, &message).unwrap();
        let attempt = store
            .begin_dispatch(&queued.id, &time(value), &format!("generation-{index}"))
            .unwrap();
        let admitted = store
            .record_admitted(&attempt.id, &format!("generation-{index}"), value, None, &time(value))
            .unwrap();
        assert_eq!(admitted.evidence.local_handle, Some(value));
        assert_eq!(store.message(&queued.id).unwrap().body, Some(message));
        store
            .record_gap(&RecordingGap {
                started: time(value),
                ended: Some(time(value)),
                known_dropped: Some(value),
                unknown_tail: false,
                reason: format!("gap-{index}"),
            })
            .unwrap();
    }
    let contact = Contact {
        id: "external".into(),
        name: "Phone".into(),
        callsign: None,
        target: ContactTarget::External {
            gateway: doc.codeplug.gateways[0].id.clone(),
            number: "1234".into(),
        },
    };
    store.save_contact(&store.address_book_scope(), 0, &contact, &doc).unwrap();
    drop(store);
    let c = Connection::open(dir.path().join("station.db")).unwrap();
    let clocks = c
        .prepare("SELECT observed_monotonic_ms FROM messages ORDER BY observed_monotonic_ms")
        .unwrap()
        .query_map([], |r| r.get::<_, Vec<u8>>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        clocks,
        vec![
            0u64.to_be_bytes().to_vec(),
            (i64::MAX as u64 + 1).to_be_bytes().to_vec(),
            u64::MAX.to_be_bytes().to_vec()
        ]
    );
    assert_eq!(
        c.query_row("SELECT typeof(payload) FROM messages LIMIT 1", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "blob"
    );
    assert_eq!(
        c.query_row("SELECT typeof(local_handle) FROM attempts LIMIT 1", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "blob"
    );
    assert!(c.execute("UPDATE attempts SET local_handle=x'01'", []).is_err());
    assert!(
        c.execute("UPDATE recording_gaps SET known_dropped='18446744073709551615'", [])
            .is_err()
    );
    assert!(c.execute("INSERT INTO address_book(id,version,name,target_kind,issi,gateway_id,number) VALUES('invalid',1,'Invalid','issi',42,'gateway','123')",[]).is_err());
    c.execute(
        "UPDATE address_book SET gateway_id='route-no-longer-in-programming' WHERE id='external'",
        [],
    )
    .unwrap();
    assert_eq!(
        c.query_row("SELECT gateway_id FROM address_book WHERE id=?", params!["external"], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "route-no-longer-in-programming"
    );
}

use tetra_station::shared::*;
use tetra_station::{Error, Store, TargetProfile, import_legacy};

fn time() -> EventTime {
    EventTime {
        boot_id: "test-boot".into(),
        monotonic_ms: 100,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}
fn body() -> MessageBody {
    MessageBody {
        kind: MessageKind::Unspecified,
        peer: Some(42),
        destination: Some(123),
        group: false,
        mcc: None,
        mnc: None,
        pid: Some(130),
        sds_reference: None,
        report_status: None,
        delivery_report_request: None,
        payload: vec![0x41],
        bit_length: 8,
        observed: time(),
    }
}
fn setup() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let doc = import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document;
    let store = Store::initialize(
        &dir.path().join("station.db"),
        &dir.path().join("binding"),
        &doc,
        &TargetProfile::default(),
    )
    .unwrap();
    (dir, store)
}
fn submission(store: &Store) -> SubmissionKey {
    SubmissionKey {
        epoch: store.sync_status().unwrap().submission_epoch,
        key: "persistent-client-key".into(),
    }
}

fn reported_body() -> MessageBody {
    MessageBody {
        kind: MessageKind::SdsTl,
        peer: None,
        delivery_report_request: Some(ReportRequest::ReceivedAndConsumed),
        ..body()
    }
}

#[test]
fn report_requests_are_durable_and_part_of_submission_identity() {
    let (dir, mut store) = setup();
    let key = submission(&store);
    let message = store.submit_outgoing(&key, &reported_body()).unwrap();
    let mut changed = reported_body();
    changed.delivery_report_request = Some(ReportRequest::Received);
    assert!(matches!(store.submit_outgoing(&key, &changed), Err(Error::Conflict)));
    drop(store);
    let reopened = Store::open(&dir.path().join("station.db"), &dir.path().join("binding")).unwrap();
    assert_eq!(
        reopened.message(&message.id).unwrap().body.unwrap().delivery_report_request,
        Some(ReportRequest::ReceivedAndConsumed)
    );
}

#[test]
fn delayed_reports_resolve_the_original_attempt_across_restart_without_ref_reuse() {
    let (dir, mut store) = setup();
    let first = store.submit_outgoing(&submission(&store), &reported_body()).unwrap();
    let attempt = store.begin_reported_dispatch(&first.id, &time(), "old-engine").unwrap();
    let reference = attempt.evidence.remote_reference.unwrap();
    store.record_admitted(&attempt.id, "old-engine", 7, None, &time()).unwrap();
    store.quarantine_inflight(&time()).unwrap();
    drop(store);
    let mut store = Store::open(&dir.path().join("station.db"), &dir.path().join("binding")).unwrap();
    assert!(
        !store
            .match_remote_report(124, reference, Some(130), RemoteReport::Read, &time())
            .unwrap()
    );
    assert!(
        !store
            .match_remote_report(123, reference, Some(131), RemoteReport::Read, &time())
            .unwrap()
    );
    assert!(
        store
            .match_remote_report(123, reference, Some(130), RemoteReport::Delivered, &time())
            .unwrap()
    );
    let delivered = store.message(&first.id).unwrap();
    assert_eq!(delivered.remote_report, Some(RemoteReport::Delivered));
    assert!(matches!(store.delete_message(&first.id, delivered.version), Err(Error::TooLate)));
    let next_key = SubmissionKey {
        key: "next-message".into(),
        ..submission(&store)
    };
    let next = store.submit_outgoing(&next_key, &reported_body()).unwrap();
    let next_attempt = store.begin_reported_dispatch(&next.id, &time(), "new-engine").unwrap();
    assert_ne!(next_attempt.evidence.remote_reference, Some(reference));
    assert!(
        store
            .match_remote_report(123, reference, None, RemoteReport::Read, &time())
            .unwrap()
    );
    assert!(
        store
            .match_remote_report(123, reference, Some(130), RemoteReport::Delivered, &time())
            .unwrap()
    );
    assert_eq!(store.message(&first.id).unwrap().remote_report, Some(RemoteReport::Read));
    assert_eq!(store.message(&next.id).unwrap().remote_report, None);
    let completed = store.message(&first.id).unwrap();
    store.delete_message(&first.id, completed.version).unwrap();
    let third = store
        .submit_outgoing(
            &SubmissionKey {
                key: "third".into(),
                ..submission(&store)
            },
            &reported_body(),
        )
        .unwrap();
    assert_ne!(
        store
            .begin_reported_dispatch(&third.id, &time(), "new-engine")
            .unwrap()
            .evidence
            .remote_reference,
        Some(reference)
    );
}

#[test]
fn early_reports_are_not_downgraded_by_later_local_admission() {
    let (_dir, mut store) = setup();
    let message = store.submit_outgoing(&submission(&store), &reported_body()).unwrap();
    let attempt = store.begin_reported_dispatch(&message.id, &time(), "engine").unwrap();
    assert!(
        store
            .match_remote_report(
                123,
                attempt.evidence.remote_reference.unwrap(),
                Some(130),
                RemoteReport::Read,
                &time()
            )
            .unwrap()
    );
    store.record_admitted(&attempt.id, "engine", 8, None, &time()).unwrap();
    assert_eq!(store.message(&message.id).unwrap().remote_report, Some(RemoteReport::Read));
    store.record_dispatch_unknown(&attempt.id, "lost local response", &time()).unwrap();
    assert_eq!(store.message(&message.id).unwrap().remote_report, Some(RemoteReport::Read));
    store
        .record_admission_rejected(&attempt.id, "engine", 8, "conflicting rejection", &time())
        .unwrap();
    let conflict = store.message(&message.id).unwrap();
    assert!(conflict.remote_report.is_none());
    assert_eq!(conflict.outbox.unwrap().state, OutboxState::Unknown);
}

#[test]
fn reused_ambiguous_reference_never_confirms_either_message() {
    let (_dir, mut store) = setup();
    let mut ids = Vec::new();
    for generation in ["a", "b"] {
        let key = SubmissionKey {
            key: generation.into(),
            ..submission(&store)
        };
        let message = store.submit_outgoing(&key, &reported_body()).unwrap();
        let attempt = store.begin_dispatch(&message.id, &time(), generation).unwrap();
        store.record_admitted(&attempt.id, generation, 1, Some(12), &time()).unwrap();
        ids.push(message.id);
    }
    assert!(!store.match_remote_report(123, 12, Some(130), RemoteReport::Read, &time()).unwrap());
    for id in ids {
        assert!(store.message(&id).unwrap().remote_report.is_none());
    }
}

#[test]
fn read_receipt_is_queued_once_and_unknown_handoff_is_not_replayed() {
    let (_dir, mut store) = setup();
    let incoming = MessageBody {
        peer: Some(777),
        destination: None,
        sds_reference: Some(9),
        ..reported_body()
    };
    let received = store.append_incoming(&incoming).unwrap();
    let read = store.mark_message_read(&received.id, received.version, true).unwrap();
    assert_eq!(read.read_receipt.unwrap().state, OutboxState::Queued);
    let unread = store.mark_message_read(&read.id, read.version, false).unwrap();
    let again = store.mark_message_read(&unread.id, unread.version, true).unwrap();
    assert_eq!(store.queued_read_reports(10).unwrap().len(), 1);
    store.begin_read_report(&again.id, "engine").unwrap();
    assert_eq!(store.quarantine_inflight(&time()).unwrap(), 1);
    assert_eq!(store.message(&again.id).unwrap().read_receipt.unwrap().state, OutboxState::Unknown);
    let latest = store.message(&again.id).unwrap();
    let unread = store.mark_message_read(&latest.id, latest.version, false).unwrap();
    store.mark_message_read(&unread.id, unread.version, true).unwrap();
    assert!(store.queued_read_reports(10).unwrap().is_empty());
}

#[test]
fn read_does_not_send_unrequested_or_group_receipts() {
    let (_dir, mut store) = setup();
    for (group, request) in [
        (false, None),
        (false, Some(ReportRequest::None)),
        (false, Some(ReportRequest::Received)),
        (true, Some(ReportRequest::ReceivedAndConsumed)),
    ] {
        let incoming = MessageBody {
            peer: Some(777),
            destination: None,
            sds_reference: Some(9),
            group,
            delivery_report_request: request,
            ..reported_body()
        };
        let received = store.append_incoming(&incoming).unwrap();
        let read = store.mark_message_read(&received.id, received.version, true).unwrap();
        assert!(read.is_read);
        assert!(read.read_receipt.is_none());
    }
    assert!(store.queued_read_reports(10).unwrap().is_empty());
}

#[test]
fn failed_read_receipt_write_rolls_back_the_read_flag_and_version() {
    for retry in [false, true] {
        let (dir, mut store) = setup();
        let received = store
            .append_incoming(&MessageBody {
                peer: Some(777),
                destination: None,
                sds_reference: Some(9),
                ..reported_body()
            })
            .unwrap();
        let current = if retry {
            let read = store.mark_message_read(&received.id, received.version, true).unwrap();
            store.begin_read_report(&read.id, "engine").unwrap();
            store
                .complete_read_report(&read.id, "engine", Some(7), Some("not admitted"))
                .unwrap();
            let rejected = store.message(&read.id).unwrap();
            store.mark_message_read(&read.id, rejected.version, false).unwrap()
        } else {
            received
        };
        drop(store);
        let connection = rusqlite::Connection::open(dir.path().join("station.db")).unwrap();
        let operation = if retry { "UPDATE" } else { "INSERT" };
        connection
            .execute_batch(&format!(
                "CREATE TRIGGER reject_receipt BEFORE {operation} ON read_reports BEGIN SELECT RAISE(ABORT,'receipt write failed'); END;"
            ))
            .unwrap();
        drop(connection);
        let mut store = Store::open(&dir.path().join("station.db"), &dir.path().join("binding")).unwrap();
        assert!(store.mark_message_read(&current.id, current.version, true).is_err());
        let unchanged = store.message(&current.id).unwrap();
        assert!(!unchanged.is_read);
        assert_eq!(unchanged.version, current.version);
        assert_eq!(
            unchanged.read_receipt.map(|receipt| receipt.state),
            if retry { Some(OutboxState::AdmissionRejected) } else { None }
        );
    }
}

#[test]
fn explicit_read_can_retry_known_rejection_but_not_unknown_custody() {
    let (_dir, mut store) = setup();
    let incoming = MessageBody {
        peer: Some(777),
        destination: None,
        sds_reference: Some(9),
        ..reported_body()
    };
    let received = store.append_incoming(&incoming).unwrap();
    let read = store.mark_message_read(&received.id, received.version, true).unwrap();
    store.begin_read_report(&read.id, "engine").unwrap();
    store
        .complete_read_report(&read.id, "engine", Some(7), Some("not admitted"))
        .unwrap();
    let rejected = store.message(&read.id).unwrap();
    assert!(matches!(
        store.mark_message_read(&rejected.id, read.version, true),
        Err(Error::Conflict)
    ));
    let retried = store.mark_message_read(&rejected.id, rejected.version, true).unwrap();
    assert_eq!(retried.read_receipt.unwrap().state, OutboxState::Queued);
    assert_eq!(store.queued_read_reports(10).unwrap().len(), 1);
    store.begin_read_report(&retried.id, "engine").unwrap();
    store.read_report_unknown(&retried.id, "uncertain handoff").unwrap();
    let unknown = store.message(&retried.id).unwrap();
    store.mark_message_read(&unknown.id, unknown.version, true).unwrap();
    assert!(store.queued_read_reports(10).unwrap().is_empty());
}

#[test]
fn receipt_retry_after_marking_unread_requeues_with_the_current_version() {
    let (_dir, mut store) = setup();
    let received = store
        .append_incoming(&MessageBody {
            peer: Some(777),
            destination: None,
            sds_reference: Some(9),
            ..reported_body()
        })
        .unwrap();
    let read = store.mark_message_read(&received.id, received.version, true).unwrap();
    store.begin_read_report(&read.id, "engine").unwrap();
    store
        .complete_read_report(&read.id, "engine", Some(7), Some("not admitted"))
        .unwrap();
    let rejected = store.message(&read.id).unwrap();
    let unread = store.mark_message_read(&read.id, rejected.version, false).unwrap();
    assert!(matches!(
        store.mark_message_read(&read.id, rejected.version, true),
        Err(Error::Conflict)
    ));
    let retried = store.mark_message_read(&read.id, unread.version, true).unwrap();
    assert!(retried.is_read);
    assert_eq!(retried.read_receipt.unwrap().state, OutboxState::Queued);
    assert_eq!(store.queued_read_reports(10).unwrap().len(), 1);
    store.begin_read_report(&read.id, "engine").unwrap();
    store.read_report_unknown(&read.id, "uncertain handoff").unwrap();
    let unknown = store.message(&read.id).unwrap();
    let unread = store.mark_message_read(&read.id, unknown.version, false).unwrap();
    let read = store.mark_message_read(&read.id, unread.version, true).unwrap();
    assert_eq!(read.read_receipt.unwrap().state, OutboxState::Unknown);
    assert!(store.queued_read_reports(10).unwrap().is_empty());
}

#[test]
fn retry_reports_do_not_settle_earlier_unresolved_attempts() {
    for (request, earlier, latest) in [
        (
            ReportRequest::ReceivedAndConsumed,
            Some(RemoteReport::Delivered),
            RemoteReport::Rejected,
        ),
        (
            ReportRequest::ReceivedAndConsumed,
            Some(RemoteReport::Delivered),
            RemoteReport::Read,
        ),
        (ReportRequest::ReceivedAndConsumed, None, RemoteReport::Read),
        (ReportRequest::Received, Some(RemoteReport::Delivered), RemoteReport::Rejected),
    ] {
        let (_dir, mut store) = setup();
        let message = store
            .submit_outgoing(
                &submission(&store),
                &MessageBody {
                    delivery_report_request: Some(request),
                    ..reported_body()
                },
            )
            .unwrap();
        let first = store.begin_reported_dispatch(&message.id, &time(), "engine").unwrap();
        store.record_admitted(&first.id, "engine", 1, None, &time()).unwrap();
        let reference = first.evidence.remote_reference.unwrap();
        if let Some(report) = earlier {
            assert!(store.match_remote_report(123, reference, Some(130), report, &time()).unwrap());
        } else {
            store
                .record_dispatch_unknown(&first.id, "uncertain first attempt", &time())
                .unwrap();
        }
        store.queue_retry(&message.id, true, &time()).unwrap();
        let retry = store.begin_reported_dispatch(&message.id, &time(), "engine").unwrap();
        store.record_admitted(&retry.id, "engine", 2, None, &time()).unwrap();
        assert!(
            store
                .match_remote_report(123, retry.evidence.remote_reference.unwrap(), Some(130), latest, &time())
                .unwrap()
        );
        let current = store.message(&message.id).unwrap();
        if request == ReportRequest::Received {
            assert!(store.delete_message(&message.id, current.version).unwrap().deleted);
            continue;
        }
        assert!(matches!(store.delete_message(&message.id, current.version), Err(Error::TooLate)));
        let outcome = store
            .retain(&RetentionPolicy {
                keep_read_messages: 0,
                keep_ended_calls: 0,
                journal_entries: 1,
                close_submission_epoch: true,
            })
            .unwrap();
        assert_eq!(outcome.messages_tombstoned, 0);
        assert!(store.message(&message.id).unwrap().body.is_some());
        assert_eq!(store.attempts(&message.id).unwrap().len(), 2);
        assert!(
            store
                .match_remote_report(123, reference, Some(130), RemoteReport::Read, &time())
                .unwrap()
        );
        let resolved = store.message(&message.id).unwrap();
        assert!(store.delete_message(&message.id, resolved.version).unwrap().deleted);
    }
}

#[test]
fn receipt_completion_after_message_deletion_keeps_the_body_deleted() {
    let (_dir, mut store) = setup();
    let incoming = MessageBody {
        peer: Some(777),
        destination: None,
        sds_reference: Some(9),
        ..reported_body()
    };
    let received = store.append_incoming(&incoming).unwrap();
    let read = store.mark_message_read(&received.id, received.version, true).unwrap();
    store.begin_read_report(&read.id, "engine").unwrap();
    let current = store.message(&read.id).unwrap();
    store.delete_message(&read.id, current.version).unwrap();
    store.complete_read_report(&read.id, "engine", Some(7), None).unwrap();
    let deleted = store.message(&read.id).unwrap();
    assert!(deleted.deleted);
    assert!(deleted.body.is_none());
    assert_eq!(deleted.read_receipt.unwrap().state, OutboxState::Admitted);
}

#[test]
fn reference_capacity_is_exact_and_does_not_mutate_unstarted_work() {
    let (_dir, mut store) = setup();
    for index in 0..256 {
        let key = SubmissionKey {
            key: format!("message-{index}"),
            ..submission(&store)
        };
        let message = store.submit_outgoing(&key, &reported_body()).unwrap();
        assert_eq!(
            store
                .begin_reported_dispatch(&message.id, &time(), "engine")
                .unwrap()
                .evidence
                .remote_reference,
            Some(index as u8)
        );
    }
    let message = store
        .submit_outgoing(
            &SubmissionKey {
                key: "overflow".into(),
                ..submission(&store)
            },
            &reported_body(),
        )
        .unwrap();
    assert!(matches!(
        store.begin_reported_dispatch(&message.id, &time(), "next-engine"),
        Err(Error::Quota(_))
    ));
    assert_eq!(store.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Queued);
    assert!(store.attempts(&message.id).unwrap().is_empty());
}

fn make_schema_three(path: &std::path::Path) {
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .execute_batch(
            "DROP INDEX read_report_queue; DROP INDEX attempt_report_reference; DROP TABLE read_reports; DROP TABLE sds_reference_guards;
         ALTER TABLE messages DROP COLUMN delivery_report_request;
         ALTER TABLE attempts DROP COLUMN remote_peer; ALTER TABLE attempts DROP COLUMN remote_protocol;
         PRAGMA user_version=3;",
        )
        .unwrap();
}

#[test]
fn schema_three_upgrade_preserves_data_keys_and_a_usable_backup() {
    let (dir, mut store) = setup();
    let key = submission(&store);
    let original = store.submit_outgoing(&key, &body()).unwrap();
    let heads = store.heads().unwrap();
    drop(store);
    let database = dir.path().join("station.db");
    make_schema_three(&database);
    assert!(matches!(Store::open(&database, &dir.path().join("binding")), Err(Error::Schema(3))));
    let migration = Store::migrate_v1(&database, &dir.path().join("binding"), &TargetProfile::default()).unwrap();
    let backup = rusqlite::Connection::open(&migration.backup).unwrap();
    assert_eq!(backup.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(), 3);
    drop(backup);
    let mut upgraded = Store::open(&database, &dir.path().join("binding")).unwrap();
    assert_eq!(upgraded.heads().unwrap().saved, heads.saved);
    assert_eq!(upgraded.sync_status().unwrap().submission_epoch, key.epoch);
    assert_eq!(upgraded.submit_outgoing(&key, &body()).unwrap().id, original.id);
    assert_eq!(upgraded.message(&original.id).unwrap().body.unwrap().delivery_report_request, None);
    assert!(upgraded.queued_read_reports(10).unwrap().is_empty());
}

#[test]
fn failed_schema_three_upgrade_rolls_back_columns_and_keeps_the_backup() {
    let (dir, store) = setup();
    drop(store);
    let database = dir.path().join("station.db");
    make_schema_three(&database);
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute_batch("CREATE VIEW read_reports AS SELECT id AS message_id FROM messages;")
        .unwrap();
    drop(connection);
    assert!(Store::migrate_v1(&database, &dir.path().join("binding"), &TargetProfile::default()).is_err());
    let connection = rusqlite::Connection::open(&database).unwrap();
    assert_eq!(
        connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0)).unwrap(),
        3
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT count(*) FROM pragma_table_info('messages') WHERE name='delivery_report_request'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        0
    );
    assert!(
        std::fs::read_dir(dir.path())
            .unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().contains(".schema3-"))
    );
}

#[test]
fn restore_preserves_lost_reference_guards_and_does_not_resend_old_read_receipts() {
    let (dir, mut store) = setup();
    let first = store.submit_outgoing(&submission(&store), &reported_body()).unwrap();
    let first_attempt = store.begin_reported_dispatch(&first.id, &time(), "engine-a").unwrap();
    let incoming = MessageBody {
        peer: Some(777),
        destination: None,
        sds_reference: Some(9),
        ..reported_body()
    };
    let received = store.append_incoming(&incoming).unwrap();
    let backup = dir.path().join("backup.db");
    store.backup(&backup).unwrap();
    let lost = store
        .submit_outgoing(
            &SubmissionKey {
                key: "lost-after-backup".into(),
                ..submission(&store)
            },
            &reported_body(),
        )
        .unwrap();
    let lost_attempt = store.begin_reported_dispatch(&lost.id, &time(), "engine-b").unwrap();
    store.mark_message_read(&received.id, received.version, true).unwrap();
    drop(store);
    let mut restored = Store::restore(&dir.path().join("station.db"), &dir.path().join("binding"), &backup).unwrap();
    let old_incoming = restored.message(&received.id).unwrap();
    let read = restored.mark_message_read(&received.id, old_incoming.version, true).unwrap();
    assert_eq!(read.read_receipt.unwrap().state, OutboxState::Unknown);
    assert!(restored.queued_read_reports(10).unwrap().is_empty());
    let new = restored
        .submit_outgoing(
            &SubmissionKey {
                key: "new-after-restore".into(),
                ..submission(&restored)
            },
            &reported_body(),
        )
        .unwrap();
    let fresh = restored
        .begin_reported_dispatch(&new.id, &time(), "engine-c")
        .unwrap()
        .evidence
        .remote_reference;
    assert_ne!(fresh, first_attempt.evidence.remote_reference);
    assert_ne!(fresh, lost_attempt.evidence.remote_reference);
    assert!(
        !restored
            .match_remote_report(
                123,
                first_attempt.evidence.remote_reference.unwrap(),
                Some(130),
                RemoteReport::Read,
                &time()
            )
            .unwrap()
    );
    assert!(
        !restored
            .match_remote_report(
                123,
                lost_attempt.evidence.remote_reference.unwrap(),
                Some(130),
                RemoteReport::Read,
                &time()
            )
            .unwrap()
    );
}

#[test]
fn outbox_deduplicates_before_ack_and_cancel_respects_custody() {
    let (_dir, mut store) = setup();
    let key = submission(&store);
    let accepted = store.submit_outgoing(&key, &body()).unwrap();
    let mut same = body();
    same.observed.monotonic_ms += 10;
    assert_eq!(store.submit_outgoing(&key, &same).unwrap().id, accepted.id);
    same.payload[0] = 0x42;
    assert!(matches!(store.submit_outgoing(&key, &same), Err(Error::Conflict)));
    let attempt = store.begin_dispatch(&accepted.id, &time(), "generation-a").unwrap();
    assert!(matches!(store.cancel_outgoing(&accepted.id, &time()), Err(Error::TooLate)));
    assert!(matches!(
        store.begin_dispatch(&accepted.id, &time(), "generation-a"),
        Err(Error::TooLate)
    ));
    assert_eq!(store.quarantine_inflight(&time()).unwrap(), 1);
    assert_eq!(store.message(&accepted.id).unwrap().outbox.unwrap().state, OutboxState::Unknown);
    assert!(store.queued_outgoing(10).unwrap().is_empty());
    assert_eq!(store.attempts(&accepted.id).unwrap()[0].id, attempt.id);
    assert!(store.queue_retry(&accepted.id, false, &time()).is_err());
    store.queue_retry(&accepted.id, true, &time()).unwrap();
    let cancelled = store.cancel_outgoing(&accepted.id, &time()).unwrap();
    assert_eq!(cancelled.outbox.unwrap().state, OutboxState::Cancelled);
    assert!(matches!(
        store.begin_dispatch(&accepted.id, &time(), "generation-a"),
        Err(Error::TooLate)
    ));
}

#[test]
fn exhausted_attempt_retry_is_rejected_without_mutating_or_blocking_later_messages() {
    let (_dir, mut store) = setup();
    let exhausted = store.submit_outgoing(&submission(&store), &body()).unwrap();
    for index in 0..16 {
        if index != 0 {
            store.queue_retry(&exhausted.id, true, &time()).unwrap();
        }
        let attempt = store.begin_dispatch(&exhausted.id, &time(), "g").unwrap();
        store
            .record_dispatch_unknown(&attempt.id, "handoff evidence lost", &time())
            .unwrap();
    }
    let next_key = SubmissionKey {
        key: "next-message".into(),
        ..submission(&store)
    };
    let next = store.submit_outgoing(&next_key, &body()).unwrap();
    let before = serde_json::to_value(store.message(&exhausted.id).unwrap()).unwrap();
    let cursor = store.sync_status().unwrap().head;
    assert!(matches!(
        store.queue_retry(&exhausted.id, true, &time()),
        Err(Error::Quota("message attempts"))
    ));
    assert_eq!(serde_json::to_value(store.message(&exhausted.id).unwrap()).unwrap(), before);
    assert_eq!(store.sync_status().unwrap().head, cursor);
    assert!(store.changes(&cursor, 10).unwrap().entries.is_empty());
    assert_eq!(store.attempts(&exhausted.id).unwrap().len(), 16);
    let queued = store.queued_outgoing(1).unwrap();
    assert_eq!(queued[0].id, next.id);
    store.begin_dispatch(&queued[0].id, &time(), "g").unwrap();
}

#[test]
fn rejecting_legacy_poisoned_queued_work_needs_no_attempt_or_forged_radio_evidence() {
    let (dir, mut store) = setup();
    let exhausted = store.submit_outgoing(&submission(&store), &body()).unwrap();
    for index in 0..16 {
        if index != 0 {
            store.queue_retry(&exhausted.id, true, &time()).unwrap();
        }
        let attempt = store.begin_dispatch(&exhausted.id, &time(), "g").unwrap();
        store
            .record_dispatch_unknown(&attempt.id, "handoff evidence lost", &time())
            .unwrap();
    }
    let next_key = SubmissionKey {
        key: "after-poisoned".into(),
        ..submission(&store)
    };
    let next = store.submit_outgoing(&next_key, &body()).unwrap();
    let attempts = serde_json::to_value(store.attempts(&exhausted.id).unwrap()).unwrap();
    drop(store);
    // Reproduce an already-persisted queued row written before retry budget validation.
    let db = dir.path().join("station.db");
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection
        .execute("UPDATE outbox SET state='queued' WHERE message_id=?", [&exhausted.id])
        .unwrap();
    drop(connection);
    let mut store = Store::open(&db, &dir.path().join("binding")).unwrap();
    assert_eq!(store.queued_outgoing(1).unwrap()[0].id, exhausted.id);
    let cursor = store.sync_status().unwrap().head;
    let old_version = store.message(&exhausted.id).unwrap().version;
    let rejected = store
        .reject_queued(&exhausted.id, "message attempt budget exhausted", &time())
        .unwrap();
    assert_eq!(rejected.outbox.unwrap().state, OutboxState::AdmissionRejected);
    assert_eq!(rejected.version, old_version + 1);
    assert_eq!(serde_json::to_value(store.attempts(&exhausted.id).unwrap()).unwrap(), attempts);
    let changes = store.changes(&cursor, 10).unwrap();
    assert_eq!(changes.entries.len(), 1);
    assert_eq!(changes.entries[0].id, exhausted.id);
    assert_eq!(
        store.reject_queued(&exhausted.id, "same rejection", &time()).unwrap().version,
        old_version + 1
    );
    assert_eq!(store.sync_status().unwrap().head, changes.next);
    let queued = store.queued_outgoing(1).unwrap();
    assert_eq!(queued[0].id, next.id);
    store.begin_dispatch(&next.id, &time(), "g").unwrap();
    let before_race = serde_json::to_value(store.message(&next.id).unwrap()).unwrap();
    assert!(matches!(store.reject_queued(&next.id, "too late", &time()), Err(Error::TooLate)));
    assert_eq!(serde_json::to_value(store.message(&next.id).unwrap()).unwrap(), before_race);
    drop(store);
    let reopened = Store::open(&db, &dir.path().join("binding")).unwrap();
    assert_eq!(
        reopened.message(&exhausted.id).unwrap().outbox.unwrap().state,
        OutboxState::AdmissionRejected
    );
}

#[test]
fn admission_local_result_and_peer_reports_are_different_evidence() {
    let (_dir, mut store) = setup();
    let message = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let attempt = store.begin_dispatch(&message.id, &time(), "g").unwrap();
    store.record_admitted(&attempt.id, "g", 99, Some(7), &time()).unwrap();
    assert!(matches!(
        store.record_local_result(&attempt.id, "wrong", 99, LocalTransferResult::Success, &time()),
        Err(Error::Conflict)
    ));
    let local = store
        .record_local_result(&attempt.id, "g", 99, LocalTransferResult::Success, &time())
        .unwrap();
    assert_eq!(local.state, OutboxState::LocalResult);
    assert!(local.evidence.remote_report.is_none());
    assert!(matches!(
        store.record_remote_report(&attempt.id, "g", 999, 7, RemoteReport::Delivered, &time()),
        Err(Error::Conflict)
    ));
    let remote = store
        .record_remote_report(&attempt.id, "g", 123, 7, RemoteReport::Delivered, &time())
        .unwrap();
    assert_eq!(remote.evidence.local_result, Some(LocalTransferResult::Success));
    assert_eq!(remote.evidence.remote_report, Some(RemoteReport::Delivered));
}

#[test]
fn restoring_a_pre_send_queued_snapshot_quarantines_even_old_queued_items() {
    let (dir, mut store) = setup();
    let key = submission(&store);
    let queued = store.submit_outgoing(&key, &body()).unwrap();
    let backup = dir.path().join("backup.db");
    let old_cursor = store.sync_status().unwrap().head;
    store.backup(&backup).unwrap();
    store.begin_dispatch(&queued.id, &time(), "after-backup").unwrap();
    drop(store);
    let mut restored = Store::restore(&dir.path().join("station.db"), &dir.path().join("binding"), &backup).unwrap();
    assert_eq!(restored.message(&queued.id).unwrap().outbox.unwrap().state, OutboxState::Unknown);
    assert!(restored.queued_outgoing(10).unwrap().is_empty());
    assert!(matches!(restored.changes(&old_cursor, 10), Err(Error::ResyncRequired)));
    assert!(matches!(restored.submit_outgoing(&key, &body()), Err(Error::ResyncRequired)));
    assert!(matches!(
        restored.begin_dispatch(&queued.id, &time(), "new-generation"),
        Err(Error::TooLate)
    ));
}

#[test]
fn shared_read_tombstones_keyset_boundary_and_change_journal_are_consistent() {
    let (_dir, mut store) = setup();
    let start = store.sync_status().unwrap().head;
    let first = store.append_incoming(&body()).unwrap();
    let second = store.append_incoming(&body()).unwrap();
    let page = store
        .messages_page(&PageRequest {
            boundary: None,
            after: None,
            limit: 1,
        })
        .unwrap();
    assert_eq!(page.records[0].id, first.id);
    let third = store.append_incoming(&body()).unwrap();
    let read = store.mark_message_read(&second.id, second.version, true).unwrap();
    assert!(matches!(
        store.mark_message_read(&second.id, second.version, false),
        Err(Error::Conflict)
    ));
    let deleted = store.delete_message(&second.id, read.version).unwrap();
    assert!(deleted.deleted && deleted.body.is_none());
    let remaining = store
        .messages_page(&PageRequest {
            boundary: Some(page.boundary),
            after: page.next,
            limit: 10,
        })
        .unwrap();
    assert_eq!(remaining.records.len(), 1);
    assert_eq!(remaining.records[0].id, second.id);
    assert!(remaining.records[0].deleted);
    assert_ne!(remaining.records[0].id, third.id);
    let changes = store.changes(&start, 10).unwrap();
    assert_eq!(changes.entries.len(), 5);
    assert!(changes.entries.last().unwrap().deleted);
    assert_eq!(changes.entries.last().unwrap().version, deleted.version);
}

#[test]
fn retention_expires_cursors_without_discarding_unread_or_uncertain_payloads() {
    let (_dir, mut store) = setup();
    let old = store.sync_status().unwrap().head;
    let unread = store.append_incoming(&body()).unwrap();
    let outgoing = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let read = store.append_incoming(&body()).unwrap();
    store.mark_message_read(&read.id, read.version, true).unwrap();
    let result = store
        .retain(&RetentionPolicy {
            keep_read_messages: 0,
            keep_ended_calls: 0,
            journal_entries: 1,
            close_submission_epoch: false,
        })
        .unwrap();
    assert_eq!(result.messages_tombstoned, 1);
    assert!(store.message(&unread.id).unwrap().body.is_some());
    assert!(store.message(&outgoing.id).unwrap().body.is_some());
    assert!(matches!(store.changes(&old, 10), Err(Error::ResyncRequired)));
    assert!(store.message(&read.id).unwrap().deleted);
}

#[test]
fn recording_gap_rotation_remains_bounded_and_reports_deleted_evidence_across_reopen() {
    let (dir, mut store) = setup();
    let unread = store.append_incoming(&body()).unwrap();
    let queued = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let gap = RecordingGap {
        started: time(),
        ended: None,
        known_dropped: None,
        unknown_tail: true,
        reason: "previous process tail was not durably observed".into(),
    };
    let first = store.record_gap(&gap).unwrap();
    for _ in 1..1024 {
        store.record_gap(&gap).unwrap();
    }
    let before_rotation = store.sync_status().unwrap().head;
    let newest = store.record_gap(&gap).unwrap();
    let changes = store.changes(&before_rotation, 10).unwrap();
    assert_eq!(changes.entries.len(), 2);
    assert!(
        changes
            .entries
            .iter()
            .any(|entry| entry.entity == Entity::Gap && entry.id == newest && !entry.deleted && entry.version == 1)
    );
    assert!(
        changes
            .entries
            .iter()
            .any(|entry| entry.entity == Entity::Gap && entry.id == first && entry.deleted && entry.version == 2)
    );
    assert_eq!(store.recording_gaps(1).unwrap()[0].0, newest);
    drop(store);

    let db = dir.path().join("station.db");
    let connection = rusqlite::Connection::open(&db).unwrap();
    let count: i64 = connection
        .query_row("SELECT count(*) FROM recording_gaps", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1024);
    let first_exists: bool = connection
        .query_row("SELECT EXISTS(SELECT 1 FROM recording_gaps WHERE id=?)", [&first], |row| row.get(0))
        .unwrap();
    assert!(!first_exists);
    drop(connection);
    let mut store = Store::open(&db, &dir.path().join("binding")).unwrap();
    let recovered_gap = store.record_gap(&gap).unwrap();
    assert_eq!(store.recording_gaps(1).unwrap()[0].0, recovered_gap);
    store
        .retain(&RetentionPolicy {
            keep_read_messages: 100,
            keep_ended_calls: 100,
            journal_entries: 1,
            close_submission_epoch: false,
        })
        .unwrap();
    assert!(matches!(store.changes(&before_rotation, 10), Err(Error::ResyncRequired)));
    assert!(store.message(&unread.id).unwrap().body.is_some());
    assert_eq!(store.message(&queued.id).unwrap().outbox.unwrap().state, OutboxState::Queued);
}

#[test]
fn operator_state_is_shared_cas_validated_and_not_startup_programming() {
    let (_dir, mut store) = setup();
    let heads = store.heads().unwrap();
    let doc = store.read_revision(&heads.saved).unwrap();
    let mut state = OperatorState {
        selection_mode: SelectionMode::Manual,
        ..Default::default()
    };
    let updated = store.update_operator(0, &state, &doc).unwrap();
    assert_eq!(store.operator_state().unwrap().version, updated.version);
    assert!(matches!(store.update_operator(0, &state, &doc), Err(Error::Conflict)));
    state.enabled_scanlists.push("removed".into());
    assert!(store.update_operator(updated.version, &state, &doc).is_err());
    assert_eq!(store.read_revision(&heads.saved).unwrap(), doc);
    assert_eq!(store.heads().unwrap().boot_selected, heads.boot_selected);
    assert!(serde_json::from_str::<OperatorState>(r#"{"ptt":true}"#).is_err());
    assert!(serde_json::from_str::<OperatorState>(r#"{"resume_on_cold_boot":true}"#).is_err());
}

#[test]
fn call_ids_are_observation_ids_and_clock_uncertainty_never_reorders_history() {
    let (_dir, mut store) = setup();
    let mut call = CallBody {
        direction: Direction::Incoming,
        kind: CallKind::Private,
        peer: Some(42),
        group: None,
        started: time(),
        connected: None,
        ended: None,
        end_reason: None,
        interrupted: false,
        live_call_id: Some(1),
        engine_generation: Some("g".into()),
    };
    let first = store.append_call(&call).unwrap();
    let second = store.append_call(&call).unwrap();
    assert_ne!(first.id, second.id);
    call.live_call_id = Some(2);
    call.ended = Some(EventTime {
        monotonic_ms: 200,
        utc_ms: Some(-1000),
        clock_quality: ClockQuality::Estimated,
        ..time()
    });
    let ended = store.update_call(&first.id, first.version, &call).unwrap();
    assert_eq!(ended.id, first.id);
    let page = store
        .calls_page(&PageRequest {
            limit: 10,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.records[0].id, first.id);
    assert_eq!(page.records[1].id, second.id);
    let deleted = store.delete_call(&ended.id, ended.version).unwrap();
    assert!(deleted.deleted && deleted.body.is_none());
}

#[test]
fn malformed_payloads_and_empty_pages_are_explicit_errors() {
    let (_dir, mut store) = setup();
    let mut bad = body();
    bad.bit_length = 1;
    assert!(store.append_incoming(&bad).is_err());
    assert!(store.messages_page(&PageRequest::default()).is_err());
    bad.payload = vec![0x80];
    store.append_incoming(&bad).unwrap();
    let gap = RecordingGap {
        started: time(),
        ended: None,
        known_dropped: Some(3),
        unknown_tail: false,
        reason: "bounded capture queue overflow".into(),
    };
    store.record_gap(&gap).unwrap();
    let unknown = RecordingGap {
        known_dropped: None,
        unknown_tail: true,
        reason: "previous process tail was not durably observed".into(),
        ..gap
    };
    store.record_gap(&unknown).unwrap();
    let gaps = store.recording_gaps(10).unwrap();
    assert_eq!(gaps.len(), 2);
    assert!(gaps[0].1.unknown_tail);
    assert_eq!(gaps[1].1.known_dropped, Some(3));
}

#[test]
fn rejected_admission_is_not_a_local_bearer_failure_and_unknown_dispatch_is_not_replayed() {
    let (_dir, mut store) = setup();
    let rejected = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let attempt = store.begin_dispatch(&rejected.id, &time(), "g").unwrap();
    let result = store
        .record_admission_rejected(&attempt.id, "g", 9, "radio queue rejected the request", &time())
        .unwrap();
    assert_eq!(result.state, OutboxState::AdmissionRejected);
    assert_eq!(result.evidence.local_admission, Some(false));
    assert!(result.evidence.local_result.is_none());
    store.queue_retry(&rejected.id, true, &time()).unwrap();
    let retry = store.begin_dispatch(&rejected.id, &time(), "g2").unwrap();
    let unknown = store
        .record_dispatch_unknown(&retry.id, "IPC disconnected after handoff window", &time())
        .unwrap();
    assert_eq!(unknown.state, OutboxState::Unknown);
    assert!(unknown.evidence.local_admission.is_none());
    assert!(store.queued_outgoing(10).unwrap().is_empty());
}

#[test]
fn delayed_local_results_preserve_payloads_until_resolved_and_become_unknown_after_loss() {
    let (_dir, mut store) = setup();
    let message = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let attempt = store.begin_dispatch(&message.id, &time(), "g").unwrap();
    store.record_admitted(&attempt.id, "g", 1, None, &time()).unwrap();
    store
        .record_local_result(&attempt.id, "g", 1, LocalTransferResult::Delayed, &time())
        .unwrap();
    let current = store.message(&message.id).unwrap();
    assert!(matches!(store.delete_message(&message.id, current.version), Err(Error::TooLate)));
    store
        .retain(&RetentionPolicy {
            keep_read_messages: 0,
            keep_ended_calls: 0,
            journal_entries: 10,
            close_submission_epoch: false,
        })
        .unwrap();
    assert!(store.message(&message.id).unwrap().body.is_some());
    assert_eq!(store.quarantine_inflight(&time()).unwrap(), 1);
    assert_eq!(store.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Unknown);
}

#[test]
fn late_old_attempt_reports_cannot_steal_new_retry_custody() {
    let (_dir, mut store) = setup();
    let message = store.submit_outgoing(&submission(&store), &body()).unwrap();
    let original = store.begin_dispatch(&message.id, &time(), "g").unwrap();
    store.record_admitted(&original.id, "g", 1, Some(3), &time()).unwrap();
    store
        .record_local_result(&original.id, "g", 1, LocalTransferResult::Success, &time())
        .unwrap();
    store.queue_retry(&message.id, true, &time()).unwrap();
    let retry = store.begin_dispatch(&message.id, &time(), "g").unwrap();
    store
        .record_remote_report(&original.id, "g", 123, 3, RemoteReport::Delivered, &time())
        .unwrap();
    assert_eq!(store.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Dispatching);
    assert!(matches!(store.cancel_outgoing(&message.id, &time()), Err(Error::TooLate)));
    assert_eq!(store.attempts(&message.id).unwrap().last().unwrap().id, retry.id);
}

#[test]
fn expired_submission_keys_cannot_be_accepted_as_new_after_receipt_pruning() {
    let (_dir, mut store) = setup();
    let key = submission(&store);
    let message = store.submit_outgoing(&key, &body()).unwrap();
    let cancelled = store.cancel_outgoing(&message.id, &time()).unwrap();
    store.delete_message(&message.id, cancelled.version).unwrap();
    store.close_submission_epoch().unwrap();
    // Advance the journal past the tombstone before explicitly pruning it.
    store.append_incoming(&body()).unwrap();
    store.append_incoming(&body()).unwrap();
    let retained = store
        .retain(&RetentionPolicy {
            keep_read_messages: 10,
            keep_ended_calls: 10,
            journal_entries: 1,
            close_submission_epoch: false,
        })
        .unwrap();
    assert_eq!(retained.tombstones_pruned, 1);
    assert!(matches!(store.submit_outgoing(&key, &body()), Err(Error::ResyncRequired)));
}

#[test]
fn unfinalized_call_history_closes_as_interrupted_not_a_successful_release() {
    let (_dir, mut store) = setup();
    let body = CallBody {
        direction: Direction::Incoming,
        kind: CallKind::Private,
        peer: Some(42),
        group: None,
        started: time(),
        connected: None,
        ended: None,
        end_reason: None,
        interrupted: false,
        live_call_id: Some(1),
        engine_generation: Some("g".into()),
    };
    let call = store.append_call(&body).unwrap();
    let after = EventTime {
        boot_id: "new-boot".into(),
        monotonic_ms: 0,
        ..time()
    };
    assert_eq!(store.interrupt_open_calls(&after).unwrap(), 1);
    let closed = store.call(&call.id).unwrap().body.unwrap();
    assert!(closed.interrupted);
    assert_eq!(closed.ended, Some(after));
    assert!(closed.end_reason.unwrap().contains("unknown"));
    assert_eq!(store.interrupt_open_calls(&time()).unwrap(), 0);
}

#[test]
fn unbound_database_adoption_quarantines_queued_sends_conservatively() {
    let (dir, mut store) = setup();
    let key = submission(&store);
    let message = store.submit_outgoing(&key, &body()).unwrap();
    drop(store);
    std::fs::remove_file(dir.path().join("binding")).unwrap();
    let adopted = Store::adopt(&dir.path().join("station.db"), &dir.path().join("binding")).unwrap();
    assert_eq!(adopted.message(&message.id).unwrap().outbox.unwrap().state, OutboxState::Unknown);
    assert!(adopted.queued_outgoing(10).unwrap().is_empty());
}

#[test]
fn typed_message_metadata_roundtrips_and_older_bodies_remain_unspecified() {
    let (_dir, mut store) = setup();
    let mut report = body();
    report.kind = MessageKind::UnmatchedTlsdsReport;
    report.sds_reference = Some(7);
    report.report_status = Some(2);
    let observed = store.append_incoming(&report).unwrap();
    assert_eq!(store.message(&observed.id).unwrap().body, Some(report.clone()));
    assert!(matches!(
        store.submit_outgoing(&submission(&store), &report),
        Err(Error::Validation(_))
    ));
    let mut untyped = serde_json::to_value(body()).unwrap();
    let object = untyped.as_object_mut().unwrap();
    object.remove("kind");
    object.remove("sds_reference");
    object.remove("report_status");
    assert_eq!(serde_json::from_value::<MessageBody>(untyped).unwrap(), body());
    report.kind = MessageKind::Unitdata;
    assert!(store.append_incoming(&report).is_err());
    report.kind = MessageKind::SdsTl;
    assert!(store.append_incoming(&report).is_err());
    report.report_status = None;
    store.append_incoming(&report).unwrap();
}

#[test]
fn submission_identity_includes_message_kind_and_transport_reference() {
    let (_dir, mut store) = setup();
    let key = submission(&store);
    let accepted = store.submit_outgoing(&key, &body()).unwrap();
    let mut typed = body();
    typed.kind = MessageKind::Unitdata;
    assert!(matches!(store.submit_outgoing(&key, &typed), Err(Error::Conflict)));
    let next = SubmissionKey {
        key: "typed-reference".into(),
        ..key.clone()
    };
    typed.kind = MessageKind::SdsTl;
    typed.sds_reference = Some(1);
    let original = store.submit_outgoing(&next, &typed).unwrap();
    assert_eq!(store.submit_outgoing(&next, &typed).unwrap().id, original.id);
    typed.sds_reference = Some(2);
    assert!(matches!(store.submit_outgoing(&next, &typed), Err(Error::Conflict)));
    assert_eq!(store.submit_outgoing(&key, &body()).unwrap().id, accepted.id);
}

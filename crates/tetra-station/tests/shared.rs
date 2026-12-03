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

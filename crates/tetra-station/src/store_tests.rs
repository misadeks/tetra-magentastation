use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Barrier, Mutex},
    time::Instant,
};

use super::*;
use crate::model::{Contact, ContactTarget};
use crate::shared::{ClockQuality, EventTime, OperatorState, RecordingGap};

const CRASH_EXIT: i32 = 91;
const CRASH_POINT: &str = "TETRA_STATION_TEST_CRASH_POINT";
const WORKSPACE: &str = "TETRA_STATION_TEST_WORKSPACE";

pub(super) fn crash_at(point: &str) {
    if std::env::var(CRASH_POINT).ok().as_deref() == Some(point) {
        std::process::exit(CRASH_EXIT);
    }
}

fn document() -> StationDocument {
    crate::import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document
}

fn paths(directory: &Path) -> (PathBuf, PathBuf) {
    (directory.join("station.db"), directory.join("binding.json"))
}

fn initialize(directory: &Path) -> Store {
    let (database, binding) = paths(directory);
    Store::initialize(&database, &binding, &document(), &TargetProfile::default()).unwrap()
}

fn changed_document() -> StationDocument {
    let mut document = document();
    document.subscriber.issi += 1;
    document.codeplug.folders.push(Folder {
        id: "large-save".into(),
        name: "test storage transaction ".repeat(8192),
        order: 0,
    });
    document
}

fn run_crash_worker(directory: &Path, point: &str) {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "store::tests::crash_worker", "--nocapture"])
        .env(WORKSPACE, directory)
        .env(CRASH_POINT, point)
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(CRASH_EXIT),
        "child did not reach {point}:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn crash_worker() {
    let Some(directory) = std::env::var_os(WORKSPACE) else {
        return;
    };
    let (database, binding) = paths(Path::new(&directory));
    let point = std::env::var(CRASH_POINT).unwrap();
    if point.starts_with("save-") {
        let mut store = Store::open(&database, &binding).unwrap();
        let original = store.heads().unwrap().saved;
        store
            .commit(&original, &changed_document(), &TargetProfile::default(), "crash-save")
            .unwrap();
    } else {
        Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
    }
    panic!("worker operation returned without reaching the requested crash point");
}

#[test]
fn abrupt_save_exit_recovers_old_or_committed_document_without_selecting_boot() {
    for (point, committed) in [("save-before-commit", false), ("save-after-commit", true)] {
        let directory = tempfile::tempdir().unwrap();
        let store = initialize(directory.path());
        let original = store.heads().unwrap();
        let binding_bytes = std::fs::read(paths(directory.path()).1).unwrap();
        drop(store);

        run_crash_worker(directory.path(), point);
        if !committed {
            assert!(directory.path().join("station.db-journal").is_file());
        }
        assert!(!directory.path().join("station.db-wal").exists());
        assert!(!directory.path().join("station.db-shm").exists());
        let (database, binding) = paths(directory.path());
        let mut recovered = Store::open(&database, &binding).unwrap();
        let heads = recovered.heads().unwrap();
        assert_eq!(heads.boot_selected, original.boot_selected);
        assert_eq!(heads.last_good, original.last_good);
        assert_eq!(std::fs::read(&binding).unwrap(), binding_bytes);
        assert_eq!(
            recovered.read_revision(&heads.saved).unwrap(),
            if committed { changed_document() } else { document() }
        );
        assert_eq!(heads.saved == original.saved, !committed);
        let revisions: i64 = recovered
            .connection
            .query_row("SELECT count(*) FROM revisions", [], |row| row.get(0))
            .unwrap();
        let receipts: i64 = recovered
            .connection
            .query_row("SELECT count(*) FROM revisions WHERE submission_key IS NOT NULL", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(revisions, if committed { 2 } else { 1 });
        assert_eq!(receipts, if committed { 1 } else { 0 });
        let retry = recovered
            .commit(&original.saved, &changed_document(), &TargetProfile::default(), "crash-save")
            .unwrap();
        assert_eq!(recovered.read_revision(&retry).unwrap(), changed_document());
        assert_eq!(
            recovered
                .connection
                .query_row("SELECT count(*) FROM revisions", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
}

fn legacy_database(directory: &Path) -> (Heads, Vec<u8>, crate::shared::ChangeCursor) {
    let (database, binding_path) = paths(directory);
    let connection = Connection::open(database).unwrap();
    connection
        .execute_batch(include_str!("../tests/fixtures/published_v2.sql"))
        .unwrap();
    let binding = StoreBinding {
        store_id: Uuid::new_v4().to_string(),
        recovery_epoch: Uuid::new_v4().to_string(),
        state: BindingState::Ready,
    };
    connection
        .execute(
            "INSERT INTO identity VALUES(1,?,?,0,'submission-epoch')",
            params![binding.store_id, binding.recovery_epoch],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO revisions VALUES('original',1,NULL,2,?,?)",
            params![
                serde_json::to_string(&document()).unwrap(),
                serde_json::to_string(&TargetProfile::default()).unwrap()
            ],
        )
        .unwrap();
    connection
        .execute("INSERT INTO station_head VALUES(1,'original','original',NULL)", [])
        .unwrap();
    connection
        .execute(
            "INSERT INTO operator_state VALUES(1,1,?)",
            [serde_json::to_string(&OperatorState::default()).unwrap()],
        )
        .unwrap();
    let gap = RecordingGap {
        started: EventTime {
            boot_id: "storage-test".into(),
            monotonic_ms: 0,
            utc_ms: None,
            clock_quality: ClockQuality::Unknown,
        },
        ended: None,
        known_dropped: None,
        unknown_tail: true,
        reason: "software crash test marker".into(),
    };
    connection
        .execute(
            "INSERT INTO recording_gaps(id,body) VALUES('gap',?)",
            [serde_json::to_string(&gap).unwrap()],
        )
        .unwrap();
    connection
        .execute("INSERT INTO journal(entity,id,version,mutation) VALUES('gap','gap',1,'upsert')", [])
        .unwrap();
    let token = RevisionToken {
        store_id: binding.store_id.clone(),
        recovery_epoch: binding.recovery_epoch.clone(),
        revision_id: "original".into(),
    };
    let heads = Heads {
        saved: token.clone(),
        boot_selected: token,
        last_good: None,
    };
    let cursor = crate::shared::ChangeCursor {
        store_id: binding.store_id.clone(),
        recovery_epoch: binding.recovery_epoch.clone(),
        sequence: 1,
    };
    std::fs::write(&binding_path, serde_json::to_vec(&binding).unwrap()).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    let tx = connection.unchecked_transaction().unwrap();
    tx.execute_batch(include_str!("../tests/fixtures/relational_v1.sql")).unwrap();
    tx.commit().unwrap();
    drop(connection);
    (heads, std::fs::read(binding_path).unwrap(), cursor)
}

fn migration_backups(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name().unwrap().to_string_lossy().contains(".schema1-") && path.extension().is_some_and(|ext| ext == "backup")
        })
        .collect()
}

#[test]
fn abrupt_migration_exit_preserves_legacy_backup_and_rolls_back_or_finishes_schema() {
    for (point, committed) in [("migration-before-commit", false), ("migration-after-commit", true)] {
        let directory = tempfile::tempdir().unwrap();
        let (original, binding_bytes, cursor) = legacy_database(directory.path());
        run_crash_worker(directory.path(), point);
        let (database, binding) = paths(directory.path());
        let backups = migration_backups(directory.path());
        assert_eq!(backups.len(), 1);
        let backup = connection(&backups[0]).unwrap();
        let expected = read_binding(&binding).unwrap();
        verify_version(&backup, &expected, 1).unwrap();
        assert!(!snapshot_schema(&backup).unwrap());
        drop(backup);
        let recovered = connection(&database).unwrap();
        verify_version(&recovered, &expected, if committed { SCHEMA_VERSION } else { 1 }).unwrap();
        assert!(!snapshot_schema(&recovered).unwrap());
        drop(recovered);
        if !committed {
            assert!(matches!(Store::open(&database, &binding), Err(Error::Schema(1))));
            Store::migrate_v1(&database, &binding, &TargetProfile::default()).unwrap();
        }
        let migrated = Store::open(&database, &binding).unwrap();
        let heads = migrated.heads().unwrap();
        assert_eq!(heads.saved, original.saved);
        assert_eq!(heads.boot_selected, original.boot_selected);
        assert_eq!(migrated.read_revision(&heads.saved).unwrap(), document());
        assert_eq!(migrated.sync_status().unwrap().head, cursor);
        assert_eq!(migrated.operator_state().unwrap().version, 1);
        assert_eq!(migrated.recording_gaps(1).unwrap().len(), 1);
        assert_eq!(std::fs::read(&binding).unwrap(), binding_bytes);
        drop(migrated);
        // A software rollback must pair its old binary with this old-schema backup.
        // Current software refuses to install it as an apparently current database.
        assert!(matches!(Store::restore(&database, &binding, &backups[0]), Err(Error::Schema(1))));
        assert_eq!(std::fs::read(&binding).unwrap(), binding_bytes);
        assert_eq!(Store::open(&database, &binding).unwrap().heads().unwrap().saved, original.saved);
    }
}

#[test]
fn sqlite_full_returns_error_and_leaves_heads_document_and_receipt_unchanged() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = initialize(directory.path());
    let original = store.heads().unwrap();
    let pages: i64 = store.connection.query_row("PRAGMA page_count", [], |row| row.get(0)).unwrap();
    store.connection.pragma_update(None, "max_page_count", pages).unwrap();
    let error = store
        .commit(&original.saved, &changed_document(), &TargetProfile::default(), "full-save")
        .unwrap_err();
    assert!(
        matches!(error, Error::Sql(ref error) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)),
        "{error:?}"
    );
    assert_eq!(store.heads().unwrap().saved, original.saved);
    assert_eq!(store.heads().unwrap().boot_selected, original.boot_selected);
    assert_eq!(store.read_revision(&original.saved).unwrap(), document());
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM revisions WHERE submission_key IS NOT NULL", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop(store);
    let (database, binding) = paths(directory.path());
    let recovered = Store::open(&database, &binding).unwrap();
    assert_eq!(recovered.heads().unwrap().saved, original.saved);
}

#[test]
fn failed_commit_returns_error_and_rolls_back_document_head_and_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = initialize(directory.path());
    let original = store.heads().unwrap();
    store
        .connection
        .execute_batch(
            "
        CREATE TABLE commit_failure_probe (
            revision_id TEXT REFERENCES revisions(id) DEFERRABLE INITIALLY DEFERRED
        );
        CREATE TRIGGER reject_test_commit AFTER UPDATE OF submission_key ON revisions BEGIN
            INSERT INTO commit_failure_probe VALUES('nonexistent-revision');
        END;
    ",
        )
        .unwrap();
    let error = store
        .commit(&original.saved, &changed_document(), &TargetProfile::default(), "failed-commit")
        .unwrap_err();
    assert!(
        matches!(error, Error::Sql(rusqlite::Error::SqliteFailure(ref failure, _))
        if failure.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
        "{error:?}"
    );
    assert_eq!(store.heads().unwrap().saved, original.saved);
    assert_eq!(store.heads().unwrap().boot_selected, original.boot_selected);
    assert_eq!(store.read_revision(&original.saved).unwrap(), document());
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM revisions WHERE submission_key IS NOT NULL", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM revisions", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn read_only_database_cannot_acknowledge_save_or_change_any_head() {
    let directory = tempfile::tempdir().unwrap();
    let store = initialize(directory.path());
    let original = store.heads().unwrap();
    drop(store);
    let (database, binding_path) = paths(directory.path());
    let binding = read_binding(&binding_path).unwrap();
    let readonly = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).unwrap();
    readonly.busy_timeout(Duration::from_secs(2)).unwrap();
    readonly.pragma_update(None, "foreign_keys", true).unwrap();
    let mut store = Store {
        connection: readonly,
        binding,
        live_pin: None,
    };
    let error = store
        .commit(&original.saved, &changed_document(), &TargetProfile::default(), "read-only-save")
        .unwrap_err();
    assert!(
        matches!(error, Error::Sql(ref error) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::ReadOnly)),
        "{error:?}"
    );
    assert_eq!(store.heads().unwrap().saved, original.saved);
    assert_eq!(store.heads().unwrap().boot_selected, original.boot_selected);
    assert_eq!(store.read_revision(&original.saved).unwrap(), document());
    drop(store);
    assert_eq!(
        Store::open(&database, &binding_path).unwrap().heads().unwrap().saved,
        original.saved
    );
}

#[cfg(windows)]
#[test]
fn read_only_database_file_attribute_is_an_explicit_failure_not_a_successful_save() {
    let directory = tempfile::tempdir().unwrap();
    let store = initialize(directory.path());
    let original = store.heads().unwrap();
    drop(store);
    let (database, binding) = paths(directory.path());
    let original_permissions = std::fs::metadata(&database).unwrap().permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    std::fs::set_permissions(&database, permissions).unwrap();
    let result = match Store::open(&database, &binding) {
        Ok(mut store) => store.commit(
            &original.saved,
            &changed_document(),
            &TargetProfile::default(),
            "readonly-file-save",
        ),
        Err(error) => Err(error),
    };
    std::fs::set_permissions(&database, original_permissions).unwrap();
    assert!(
        matches!(result,Err(Error::Sql(ref error)) if error.sqlite_error_code()==Some(rusqlite::ErrorCode::ReadOnly))
            || matches!(result,Err(Error::Io(ref error)) if error.kind()==std::io::ErrorKind::PermissionDenied),
        "{result:?}"
    );
    let recovered = Store::open(&database, &binding).unwrap();
    assert_eq!(recovered.heads().unwrap().saved, original.saved);
    assert_eq!(recovered.heads().unwrap().boot_selected, original.boot_selected);
}

#[test]
fn simultaneous_editor_saves_have_one_cas_winner_and_one_explicit_conflict() {
    let directory = tempfile::tempdir().unwrap();
    let store = initialize(directory.path());
    let original = store.heads().unwrap();
    let store = Arc::new(Mutex::new(store));
    let barrier = Arc::new(Barrier::new(3));
    let mut workers = Vec::new();
    for index in 0..2 {
        let store = Arc::clone(&store);
        let barrier = Arc::clone(&barrier);
        let expected = original.saved.clone();
        workers.push(std::thread::spawn(move || {
            let mut candidate = document();
            candidate.subscriber.issi += index + 1;
            barrier.wait();
            store
                .lock()
                .unwrap()
                .commit(&expected, &candidate, &TargetProfile::default(), &format!("editor-{index}"))
        }));
    }
    barrier.wait();
    let outcomes: Vec<_> = workers.into_iter().map(|worker| worker.join().unwrap()).collect();
    assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(outcomes.iter().filter(|result| matches!(result, Err(Error::Conflict))).count(), 1);
    let saved = outcomes.into_iter().find_map(|result| result.ok()).unwrap();
    let store = store.lock().unwrap();
    assert_eq!(store.heads().unwrap().saved, saved);
    assert_eq!(store.heads().unwrap().boot_selected, original.boot_selected);
}

#[test]
fn second_writer_lock_wait_is_bounded_and_does_not_replace_the_store() {
    let directory = tempfile::tempdir().unwrap();
    let store = initialize(directory.path());
    let original = store.heads().unwrap();
    let (database, binding) = paths(directory.path());
    let started = Instant::now();
    let result = Store::open(&database, &binding);
    assert!(
        matches!(result, Err(Error::Sql(ref error)) if error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)),
        "{:?}",
        result.err()
    );
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(store.heads().unwrap().saved, original.saved);
}

#[test]
fn contact_create_delete_churn_does_not_exhaust_an_empty_address_book() {
    let connection = Connection::open_in_memory().unwrap();
    connection.pragma_update(None, "foreign_keys", true).unwrap();
    connection.execute_batch(include_str!("schema.sql")).unwrap();
    let binding = StoreBinding {
        store_id: Uuid::new_v4().to_string(),
        recovery_epoch: Uuid::new_v4().to_string(),
        state: BindingState::Ready,
    };
    connection
        .execute(
            "INSERT INTO identity(singleton,store_id,recovery_epoch,submission_epoch) VALUES(1,?,?,?)",
            params![binding.store_id, binding.recovery_epoch, Uuid::new_v4().to_string()],
        )
        .unwrap();
    let mut store = Store {
        connection,
        binding,
        live_pin: None,
    };
    let scope = store.address_book_scope();
    let document = document();
    for index in 0..4097 {
        let contact = Contact {
            id: format!("contact-{index}"),
            name: "Short-lived contact".into(),
            callsign: None,
            target: ContactTarget::Issi { issi: 42 },
        };
        let created = store.save_contact(&scope, 0, &contact, &document).unwrap();
        store.delete_contact(&scope, &contact.id, created.version).unwrap();
    }
    assert!(store.contacts_page(None, None, 1).unwrap().contacts.is_empty());
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM address_book", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    let contact = Contact {
        id: "after-churn".into(),
        name: "Still usable".into(),
        callsign: None,
        target: ContactTarget::Issi { issi: 43 },
    };
    let first = store.save_contact(&scope, 0, &contact, &document).unwrap();
    let deleted = store.delete_contact(&scope, &contact.id, first.version).unwrap();
    store
        .retain(&crate::shared::RetentionPolicy {
            keep_read_messages: 0,
            keep_ended_calls: 0,
            journal_entries: 1,
            close_submission_epoch: false,
        })
        .unwrap();
    let reused = store.save_contact(&scope, 0, &contact, &document).unwrap();
    assert!(reused.version > deleted);
    assert!(matches!(
        store.save_contact(&scope, first.version, &contact, &document),
        Err(Error::Conflict)
    ));
    let current = store.sync_status().unwrap().head;
    assert_eq!(reused.version, current.sequence as u64);

    for index in 0..4095 {
        let contact = Contact {
            id: format!("live-{index}"),
            name: "Live contact".into(),
            callsign: None,
            target: ContactTarget::Issi { issi: 44 },
        };
        store.save_contact(&scope, 0, &contact, &document).unwrap();
    }
    let extra = Contact {
        id: "over-capacity".into(),
        name: "Extra contact".into(),
        callsign: None,
        target: ContactTarget::Issi { issi: 45 },
    };
    let full_cursor = store.sync_status().unwrap().head;
    assert!(matches!(
        store.save_contact(&scope, 0, &extra, &document),
        Err(Error::Quota("address book contacts"))
    ));
    assert_eq!(store.sync_status().unwrap().head, full_cursor);
    store.delete_contact(&scope, &contact.id, reused.version).unwrap();
    store.save_contact(&scope, 0, &extra, &document).unwrap();
    assert_eq!(
        store
            .connection
            .query_row("SELECT count(*) FROM address_book", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        4096
    );
}

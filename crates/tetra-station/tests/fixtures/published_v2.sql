CREATE TABLE identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    store_id TEXT NOT NULL,
    recovery_epoch TEXT NOT NULL,
    journal_floor INTEGER NOT NULL DEFAULT 0,
    submission_epoch TEXT NOT NULL
) STRICT;
CREATE TABLE revisions (
    id TEXT PRIMARY KEY,
    ordinal INTEGER NOT NULL UNIQUE,
    parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
    model_version INTEGER NOT NULL CHECK(model_version=2),
    document TEXT NOT NULL CHECK(json_valid(document)),
    target TEXT NOT NULL CHECK(json_valid(target))
) STRICT;
CREATE TABLE station_head (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    saved TEXT NOT NULL REFERENCES revisions(id),
    boot_selected TEXT NOT NULL REFERENCES revisions(id),
    last_good TEXT REFERENCES revisions(id)
) STRICT;
CREATE TABLE commits (
    submission_key TEXT PRIMARY KEY, payload_digest TEXT NOT NULL,
    base_id TEXT NOT NULL, revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE
) STRICT;
CREATE TABLE applies (
    operation_id TEXT PRIMARY KEY, revision_id TEXT NOT NULL REFERENCES revisions(id),
    initialized INTEGER NOT NULL DEFAULT 0 CHECK(initialized IN (0,1))
) STRICT;
CREATE TABLE journal (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, entity TEXT NOT NULL, id TEXT NOT NULL,
    version INTEGER NOT NULL, mutation TEXT NOT NULL CHECK(mutation IN ('upsert','delete'))
) STRICT;
CREATE TABLE messages (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, version INTEGER NOT NULL,
    direction TEXT NOT NULL CHECK(direction IN ('incoming','outgoing')),
    body TEXT NOT NULL CHECK(json_valid(body)), is_read INTEGER NOT NULL CHECK(is_read IN (0,1)),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1))
) STRICT;
CREATE TABLE outbox (
    message_id TEXT PRIMARY KEY REFERENCES messages(id),
    submission_epoch TEXT NOT NULL, submission_key TEXT NOT NULL, payload_digest TEXT NOT NULL,
    state TEXT NOT NULL, updated TEXT NOT NULL CHECK(json_valid(updated)),
    UNIQUE(submission_epoch,submission_key)
) STRICT;
CREATE TABLE attempts (
    id TEXT PRIMARY KEY, message_id TEXT NOT NULL REFERENCES outbox(message_id),
    state TEXT NOT NULL, evidence TEXT NOT NULL CHECK(json_valid(evidence))
) STRICT;
CREATE TABLE calls (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, version INTEGER NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body)), deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1))
) STRICT;
CREATE TABLE operator_state (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1), version INTEGER NOT NULL,
    body TEXT NOT NULL CHECK(json_valid(body))
) STRICT;
CREATE TABLE address_book (
    id TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK(version>0),
    body TEXT CHECK(body IS NULL OR json_valid(body)),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)),
    CHECK((deleted=0 AND body IS NOT NULL) OR (deleted=1 AND body IS NULL))
) STRICT;
CREATE TABLE recording_gaps (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL CHECK(json_valid(body))
) STRICT;
CREATE INDEX journal_entity_id ON journal(entity,id);
CREATE INDEX message_page ON messages(sequence,id);
CREATE INDEX call_page ON calls(sequence,id);
PRAGMA user_version=2;

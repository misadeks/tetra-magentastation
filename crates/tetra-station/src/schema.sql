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
    codeplug_id TEXT NOT NULL,
    home_network TEXT NOT NULL,
    engine_fingerprint TEXT NOT NULL,
    compiled TEXT NOT NULL CHECK(json_valid(compiled)),
    FOREIGN KEY(id,home_network) REFERENCES networks(revision_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE station_head (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    saved TEXT NOT NULL REFERENCES revisions(id),
    boot_selected TEXT NOT NULL REFERENCES revisions(id),
    last_good TEXT REFERENCES revisions(id)
) STRICT;
CREATE TABLE subscriber (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215),
    subscriber_class INTEGER NOT NULL CHECK(subscriber_class BETWEEN 1 AND 16),
    registration TEXT NOT NULL CHECK(json_valid(registration))
) STRICT;
CREATE TABLE revision_settings (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    seeds TEXT NOT NULL CHECK(json_valid(seeds)),
    features TEXT NOT NULL CHECK(json_valid(features))
) STRICT;
CREATE TABLE legacy_host_devices (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    programming TEXT NOT NULL CHECK(json_valid(programming))
) STRICT;
CREATE TABLE networks (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    name TEXT,
    position INTEGER NOT NULL,
    mcc INTEGER NOT NULL CHECK(mcc BETWEEN 0 AND 1023),
    mnc INTEGER NOT NULL CHECK(mnc BETWEEN 0 AND 16383),
    priority_hint INTEGER NOT NULL,
    PRIMARY KEY(revision_id,id),
    UNIQUE(revision_id,mcc,mnc)
) STRICT;
CREATE TABLE folders (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL,
    PRIMARY KEY(revision_id,id)
) STRICT;
CREATE TABLE talkgroups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL,
    gssi INTEGER NOT NULL CHECK(gssi BETWEEN 1 AND 16777215),
    folder_id TEXT, class_hint INTEGER CHECK(class_hint BETWEEN 0 AND 7),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,gssi),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id)
) STRICT;
CREATE TABLE frequency_lists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL,
    dwell_hint INTEGER NOT NULL CHECK(dwell_hint>0),
    source TEXT NOT NULL CHECK(json_valid(source)),
    PRIMARY KEY(revision_id,id)
) STRICT;
CREATE TABLE acquisition (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, list_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,list_id),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id)
) STRICT;
CREATE TABLE scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL,
    PRIMARY KEY(revision_id,id)
) STRICT;
CREATE TABLE scan_members (
    revision_id TEXT NOT NULL, scanlist_id TEXT NOT NULL, position INTEGER NOT NULL, talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,scanlist_id,position), UNIQUE(revision_id,scanlist_id,talkgroup_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id) ON DELETE CASCADE,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup_groups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,talkgroup_id),
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup_raw (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, gssi INTEGER NOT NULL CHECK(gssi BETWEEN 0 AND 16777215),
    PRIMARY KEY(revision_id,position)
) STRICT;
CREATE TABLE startup_scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, scanlist_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,scanlist_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE gateways (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL,
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215), prefix TEXT,
    PRIMARY KEY(revision_id,id)
) STRICT;
CREATE TABLE contacts (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, name TEXT NOT NULL, position INTEGER NOT NULL, callsign TEXT,
    issi INTEGER CHECK(issi BETWEEN 1 AND 16777215), gateway_id TEXT, number TEXT,
    PRIMARY KEY(revision_id,id),
    CHECK((issi IS NOT NULL AND gateway_id IS NULL AND number IS NULL) OR
          (issi IS NULL AND gateway_id IS NOT NULL AND number IS NOT NULL)),
    FOREIGN KEY(revision_id,gateway_id) REFERENCES gateways(revision_id,id)
) STRICT;
CREATE TABLE network_duplex (
    revision_id TEXT NOT NULL, network_id TEXT NOT NULL,
    idx INTEGER NOT NULL CHECK(idx BETWEEN 0 AND 7), hz INTEGER NOT NULL CHECK(hz>=0),
    PRIMARY KEY(revision_id,network_id,idx),
    FOREIGN KEY(revision_id,network_id) REFERENCES networks(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE startup_home (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    mode TEXT NOT NULL CHECK(mode IN ('programmed','last_valid')),
    talkgroup_id TEXT, folder_id TEXT, scanlist_id TEXT,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE carrier_hints (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, programming TEXT NOT NULL CHECK(json_valid(programming)),
    PRIMARY KEY(revision_id,id)
) STRICT;
CREATE TABLE commits (
    submission_key TEXT PRIMARY KEY, payload_digest TEXT NOT NULL,
    base_id TEXT NOT NULL, revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE
) STRICT;
CREATE TABLE applies (
    operation_id TEXT PRIMARY KEY, revision_id TEXT NOT NULL REFERENCES revisions(id),
    engine_fingerprint TEXT NOT NULL, initialized INTEGER NOT NULL DEFAULT 0 CHECK(initialized IN (0,1))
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
CREATE TABLE recording_gaps (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
    body TEXT NOT NULL CHECK(json_valid(body))
) STRICT;
CREATE INDEX journal_entity_id ON journal(entity,id);
CREATE INDEX message_page ON messages(sequence,id);
CREATE INDEX call_page ON calls(sequence,id);
PRAGMA user_version=2;

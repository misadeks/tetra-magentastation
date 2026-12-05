ALTER TABLE messages ADD COLUMN delivery_report_request INTEGER
    CHECK(delivery_report_request IS NULL OR
        (delivery_report_request BETWEEN 0 AND 3 AND kind='sds_tl' AND deleted=0));
CREATE TABLE read_reports (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    destination INTEGER NOT NULL CHECK(destination BETWEEN 1 AND 16777215),
    protocol_id INTEGER NOT NULL CHECK(protocol_id BETWEEN 128 AND 255),
    reference INTEGER NOT NULL CHECK(reference BETWEEN 0 AND 255),
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','unknown','admission_rejected')),
    engine_generation TEXT,
    local_handle BLOB CHECK(local_handle IS NULL OR length(local_handle)=8),
    reason TEXT,
    CHECK(state<>'admitted' OR (engine_generation IS NOT NULL AND local_handle IS NOT NULL))
) STRICT;
ALTER TABLE attempts ADD COLUMN remote_peer INTEGER CHECK(remote_peer BETWEEN 1 AND 16777215);
CREATE TABLE sds_reference_guards (
    peer INTEGER NOT NULL CHECK(peer BETWEEN 0 AND 16777215),
    reference INTEGER NOT NULL CHECK(reference BETWEEN 0 AND 255),
    PRIMARY KEY(peer,reference)
) STRICT;
ALTER TABLE attempts ADD COLUMN remote_protocol INTEGER CHECK(remote_protocol BETWEEN 0 AND 255);
UPDATE attempts SET remote_peer=(SELECT CASE WHEN COALESCE(destination,peer) BETWEEN 1 AND 16777215
    THEN COALESCE(destination,peer) END FROM messages WHERE id=attempts.message_id),
    remote_protocol=(SELECT pid FROM messages WHERE id=attempts.message_id) WHERE remote_reference IS NOT NULL;
CREATE INDEX attempt_report_reference ON attempts(remote_peer,remote_reference);
CREATE INDEX read_report_queue ON read_reports(state,message_id);
PRAGMA user_version=4;

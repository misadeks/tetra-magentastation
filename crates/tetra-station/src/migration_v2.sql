CREATE TABLE revision_snapshots (
    id TEXT PRIMARY KEY,
    ordinal INTEGER NOT NULL UNIQUE,
    parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
    model_version INTEGER NOT NULL CHECK(model_version=2),
    document TEXT NOT NULL CHECK(json_valid(document)),
    target TEXT NOT NULL CHECK(json_valid(target))
) STRICT;
CREATE TABLE activation_operations (
    operation_id TEXT PRIMARY KEY,
    revision_id TEXT NOT NULL REFERENCES revisions(id),
    initialized INTEGER NOT NULL DEFAULT 0 CHECK(initialized IN (0,1))
) STRICT;
INSERT INTO activation_operations SELECT operation_id,revision_id,initialized FROM applies;
DROP TABLE applies;
ALTER TABLE activation_operations RENAME TO applies;
CREATE TABLE IF NOT EXISTS legacy_host_devices (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    programming TEXT NOT NULL CHECK(json_valid(programming))
) STRICT;

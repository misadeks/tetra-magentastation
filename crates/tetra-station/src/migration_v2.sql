CREATE TABLE revisions_v2 (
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
INSERT INTO revisions_v2 SELECT id,ordinal,parent,2,codeplug_id,home_network,engine_fingerprint,compiled FROM revisions;
DROP TABLE revisions;
ALTER TABLE revisions_v2 RENAME TO revisions;
CREATE TABLE revision_settings (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    seeds TEXT NOT NULL CHECK(json_valid(seeds)),
    features TEXT NOT NULL CHECK(json_valid(features))
) STRICT;
INSERT INTO revision_settings SELECT revision_id,seeds,features FROM device;
CREATE TABLE legacy_host_devices (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    programming TEXT NOT NULL CHECK(json_valid(programming))
) STRICT;
INSERT INTO legacy_host_devices
    SELECT revision_id,json_object('backend',backend,'soapysdr',json(programming)) FROM device;
DROP TABLE device;
CREATE TABLE network_duplex (
    revision_id TEXT NOT NULL, network_id TEXT NOT NULL,
    idx INTEGER NOT NULL CHECK(idx BETWEEN 0 AND 7), hz INTEGER NOT NULL CHECK(hz>=0),
    PRIMARY KEY(revision_id,network_id,idx),
    FOREIGN KEY(revision_id,network_id) REFERENCES networks(revision_id,id) ON DELETE CASCADE
) STRICT;
INSERT INTO network_duplex
    SELECT n.revision_id,n.id,d.idx,d.hz FROM networks n JOIN duplex d ON d.revision_id=n.revision_id;
DROP TABLE duplex;
CREATE TABLE startup_home (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    mode TEXT NOT NULL CHECK(mode IN ('programmed','last_valid')),
    talkgroup_id TEXT, folder_id TEXT, scanlist_id TEXT,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
INSERT INTO startup_home SELECT id,'programmed',NULL,NULL,NULL FROM revisions;
PRAGMA user_version=2;

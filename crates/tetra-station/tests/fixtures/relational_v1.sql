CREATE TEMP TABLE old_documents AS SELECT * FROM revisions;
CREATE TABLE subscriber AS
    SELECT id revision_id, json_extract(document,'$.subscriber.issi') issi,
        json_extract(document,'$.subscriber.subscriber_class') subscriber_class,
        json_extract(document,'$.subscriber.registration') registration FROM old_documents;
CREATE TABLE device AS
    SELECT id revision_id, 'None' backend, NULL programming,
        json_extract(document,'$.legacy_seeds') seeds,
        json_extract(document,'$.codeplug.features') features FROM old_documents;
CREATE TABLE networks AS
    SELECT r.id revision_id,n.value->>'$.id' id,n.value->>'$.name' name,n.value->>'$.order' position,
        n.value->>'$.mcc' mcc,n.value->>'$.mnc' mnc,n.value->>'$.priority_hint' priority_hint
    FROM old_documents r,json_each(r.document,'$.codeplug.networks') n;
CREATE TABLE folders AS
    SELECT r.id revision_id,f.value->>'$.id' id,f.value->>'$.name' name,f.value->>'$.order' position
    FROM old_documents r,json_each(r.document,'$.codeplug.folders') f;
CREATE TABLE talkgroups AS
    SELECT r.id revision_id,g.value->>'$.id' id,g.value->>'$.name' name,g.value->>'$.order' position,
        g.value->>'$.gssi' gssi,g.value->>'$.folder' folder_id,g.value->>'$.class_of_usage_hint' class_hint
    FROM old_documents r,json_each(r.document,'$.codeplug.talkgroups') g;
CREATE TABLE frequency_lists AS
    SELECT r.id revision_id,f.value->>'$.id' id,f.value->>'$.name' name,f.value->>'$.order' position,
        f.value->>'$.dwell_ms_hint' dwell_hint,f.value->>'$.source' source
    FROM old_documents r,json_each(r.document,'$.codeplug.frequency_lists') f;
CREATE TABLE acquisition AS
    SELECT r.id revision_id,CAST(f.key AS INTEGER) position,f.value list_id
    FROM old_documents r,json_each(r.document,'$.codeplug.acquisition') f;
CREATE TABLE scanlists AS
    SELECT r.id revision_id,s.value->>'$.id' id,s.value->>'$.name' name,s.value->>'$.order' position
    FROM old_documents r,json_each(r.document,'$.codeplug.scanlists') s;
CREATE TABLE scan_members AS
    SELECT r.id revision_id,s.value->>'$.id' scanlist_id,CAST(m.key AS INTEGER) position,m.value talkgroup_id
    FROM old_documents r,json_each(r.document,'$.codeplug.scanlists') s,json_each(s.value,'$.talkgroups') m;
CREATE TABLE startup_groups AS
    SELECT r.id revision_id,CAST(m.key AS INTEGER) position,m.value talkgroup_id
    FROM old_documents r,json_each(r.document,'$.codeplug.startup.attach_talkgroups') m;
CREATE TABLE startup_raw AS
    SELECT r.id revision_id,CAST(m.key AS INTEGER) position,m.value gssi
    FROM old_documents r,json_each(r.document,'$.codeplug.startup.raw_attach_groups') m;
CREATE TABLE startup_scanlists AS
    SELECT r.id revision_id,CAST(m.key AS INTEGER) position,m.value scanlist_id
    FROM old_documents r,json_each(r.document,'$.codeplug.startup.enabled_scanlists') m;
CREATE TABLE gateways AS
    SELECT r.id revision_id,g.value->>'$.id' id,g.value->>'$.name' name,g.value->>'$.order' position,
        g.value->>'$.gateway_issi' issi,g.value->>'$.prefix' prefix
    FROM old_documents r,json_each(r.document,'$.codeplug.gateways') g;
CREATE TABLE contacts AS
    SELECT r.id revision_id,c.value->>'$.id' id,c.value->>'$.name' name,c.value->>'$.order' position,
        c.value->>'$.callsign' callsign,c.value->>'$.target.issi' issi,
        c.value->>'$.target.gateway' gateway_id,c.value->>'$.target.number' number
    FROM old_documents r,json_each(r.document,'$.codeplug.contacts') c;
CREATE TABLE duplex AS
    SELECT r.id revision_id,CAST(d.key AS INTEGER) idx,d.value hz
    FROM old_documents r,json_each(r.document,'$.codeplug.networks[0].duplex') d;
CREATE TABLE carrier_hints AS
    SELECT r.id revision_id,h.value->>'$.id' id,h.value programming
    FROM old_documents r,json_each(r.document,'$.codeplug.legacy.carrier_hints') h;
CREATE TABLE revisions_v1 (
    id TEXT PRIMARY KEY, ordinal INTEGER NOT NULL UNIQUE,
    parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
    model_version INTEGER NOT NULL CHECK(model_version=1),
    codeplug_id TEXT NOT NULL, home_network TEXT NOT NULL, engine_fingerprint TEXT NOT NULL,
    compiled TEXT NOT NULL CHECK(json_valid(compiled))
) STRICT;
INSERT INTO revisions_v1 SELECT id,ordinal,parent,1,document->>'$.codeplug.id',
    document->>'$.codeplug.home_network','discard-old-checksum',json_object('target',json(target)) FROM old_documents;
DROP TABLE revisions;
ALTER TABLE revisions_v1 RENAME TO revisions;
ALTER TABLE applies ADD COLUMN engine_fingerprint TEXT NOT NULL DEFAULT 'discard-old-checksum';
DROP TABLE IF EXISTS legacy_host_devices;
PRAGMA user_version=1;

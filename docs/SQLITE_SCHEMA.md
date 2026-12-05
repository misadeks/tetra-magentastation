# SQLite schema

The MS owns this database. Clients use the [host API](../bins/magentastation/HOST_API.md);
they do not edit SQLite directly. Host hardware, credentials, listener setup and
logging remain in TOML.

Codeplug settings and shared records use typed columns and related rows.
There is no authoritative JSON codeplug, contact body, history body or compiled
configuration stored beside them. JSON remains the public API and import/export
format. Message bytes are binary data, not a JSON array.
The small external station-ID binding file and migration receipt retain
their file formats; they are not JSON records inside SQLite.

## Format versions

| Format | Current version | Meaning |
| --- | --- | --- |
| SQLite `PRAGMA user_version` | `4` | Physical tables, columns and storage encodings in this guide |
| Codeplug `schema_version` | `2` | Public programming JSON, independent of the database layout |
| Host TOML `schema_version` | `1` | Device and service setup, outside SQLite |

Database formats `1`, `2` and `3` need an explicit offline migration. A normal host
start does not rewrite an old format, adopt an unknown store or reset corrupt
data. An older reader must refuse a newer format.

## How the data is organized

The [relationship graphs](SQLITE_SCHEMA_GRAPH.md) show every application table
and declared foreign key, with actual programming and shared-record columns.

Programming belongs to a saved version. Subscriber settings, networks, duplex
overrides, folders, talkgroups, acquisition lists, scanlists and startup choices
are ordinary rows related to that version. List membership and order have
their own columns and relation rows; they are not serialized arrays.

Shared contacts, messages, send attempts, calls and operator choices are
independent records. Editing a contact or marking a message read does not
create a programming version or restart the radio.

There are 38 application tables. The ordinary entity and ordered-membership
tables replace opaque JSON fields; the redundant `commits` and `applies`
tables are gone. More entity tables do not mean more copies of the settings.
Saved versions still retain their own programming rows, as before; this is
not a deduplication or compression scheme.
SQLite also maintains its internal `sqlite_sequence` table for increasing
record numbers. It is not an application table. Migration preserves those
high-water values even when the most recent records have been pruned.

SQLite checks column types, required values, declared ranges, uniqueness and
foreign-key relationships. The typed programming validator also checks
protocol rules, combined capacity limits and the configured host safety limits.
Not every valid SQL row is valid radio programming.

## Saved, selected and running

A saved version is not necessarily the version selected for the next radio
start. The station keeps those references separate from the last successful
startup. The actual running configuration remains a live engine observation,
not another database copy of the programming.

Save retry information belongs to the saved version rather than a separate
`commits` table. It lets the same request return its previous result and
rejects reuse of that request key with different content. This is not a
compiled-settings cache or a radio configuration checksum.

The single activation operation belongs to station state rather than a
separate `applies` history. Its target stays fixed even if another editor saves
a newer version. Initial operator choices and successful initialization must
be saved before the host announces the radio as ready.

Clients still use the full expected-version token
`{store_id,recovery_epoch,revision_id}`. These fields protect against competing
edits and drafts from before a restore. They do not require clients to know the
SQL schema.

## Time, identifiers and payloads

An event time identifies its host boot, monotonic time, optional UTC time and
clock quality. Monotonic values from different boots must not be compared as
one continuous clock. Unknown UTC is not replaced with an invented timestamp.

SQLite `INTEGER` is signed. Where an existing public field permits the full
unsigned 64-bit range, storage uses exactly eight big-endian bytes. The fixed
width preserves exact values and unsigned ordering without floating-point
rounding. Ordinary bounded counts, versions, identities, enum values and
booleans use their declared integer or text columns.

Binary message payloads and these explicitly documented scalar encodings are
not serialized records. A SQL query can select a contact name, destination,
message state, call party or end reason without decoding a JSON body.

## Transactions and retention

The host uses one bounded writer, foreign keys, `DELETE` journaling and
`synchronous=EXTRA`. A successful Save is reported only after the transaction
commits. A failed write must not leave half a programming version or half a
shared-record update. Database writes, backups and migrations stay off the
radio-processing path.

Programming cleanup retains recent versions and protects selected or
currently used versions. Shared data has its own bounds and change journal.
Journal sequence numbers are not WebSocket event numbers. A client whose
cursor has expired must reload; missing history is not fabricated.

| Data | Current bound |
| --- | --- |
| Saved programming | 16 recent versions plus protected references; 32 retained versions maximum |
| Public codeplug document | 768 KiB serialized API/import document and 4,096 combined programming objects |
| Shared contacts | 4,096 live rows |
| Messages | 10,000 retained rows and 64 MiB total binary payload |
| Calls | 10,000 retained rows |
| Send attempts | 16 per outgoing message |
| Read receipt jobs | At most one per incoming message, bounded by retained messages |
| SDS report references | 256 per destination across retained attempt contexts |
| Change journal | 20,000 sequence positions |
| History gaps | 1,024 retained rows |
| Library history/contact page | 1 through 200 records; public contact pages are limited to 100 |

These are application limits, not a promise about total database-file size.
Deleted message/call markers still occupy rows until explicit retention removes
them. The library refuses a full message or call store instead of silently
discarding records to make a new operation appear successful.

The public API still reads and saves complete programming documents. Relational
storage does not introduce a per-talkgroup write API or eliminate all temporary
in-memory copies.

Contact deletion frees its row. Recreating the same ID receives a fresh
opaque version; an old edit must not overwrite the new contact. Restore also
changes the store's recovery scope, so old writes remain invalid.

Do not retry uncertain outgoing messages as new sends. A stored request,
local stack admission, observed local result and remote report are different
facts. Call history never restores a live call, PTT or radio queues.

## Migration, backup and rollback

Stop the host and use:

```text
magentastation --migrate-store config.toml
```

Migration from supported format `1`, `2` or `3` requires a protected original backup
and records the conversion result. It preserves programming and shared data;
it does not choose hardware from an old codeplug or silently create a new
station identity. A failed migration must leave recoverable original data.

Format 3 to 4 adds nullable typed message report-request and attempt
destination/protocol columns, plus the read-receipt queue and its indexes.
It preserves programming, shared records, version/cursor identities and
retry keys. Old message report intent cannot be recovered and stays null.
The SQLite backup is verified and synced before the transaction starts;
failed or interrupted schema changes must not leave half an upgrade.
Formats 1/2 migrate directly to the current relational format.

For rollback to format-3 software, use its matching pre-upgrade backup while
the host is stopped. Do not drop new columns or restore a format-3 backup
through the format-4 running host. Later report data is not present in that
old backup.

Historical validation profiles stay with their saved versions. Migration
preserves old programming even when today's radio has narrower limits.
Loading or applying it still checks the current host hardware and limits;
successful storage migration is not permission to transmit with old settings.

Use the management backup operation for a consistent live SQLite copy.
Back up host TOML, binding files and secrets separately. Do not copy a live
database as if it were an ordinary text file.

Software rollback across storage formats needs matching software and a
compatible backup, not an automatic downgrade. Restoring an older backup
can lose later records and is an explicit administrator decision.

Software transaction, process-crash, full-storage and read-only tests do not
prove physical media power-loss safety, RF timing or target-image readiness.

## Reading the actual programming fields

These are inspection queries for a stopped database or a consistent backup.
They are not an alternative MMI interface. A running host keeps ownership of
its database.

Saved subscriber identity:

```sql
SELECT s.issi, s.subscriber_class
FROM station_head AS h
JOIN subscribers AS s ON s.revision_id = h.saved
WHERE h.singleton = 1;
```

Saved talkgroups and their folders:

```sql
SELECT t.id, t.name, t.gssi, f.name AS folder
FROM station_head AS h
JOIN talkgroups AS t ON t.revision_id = h.saved
LEFT JOIN folders AS f
  ON f.revision_id = t.revision_id AND f.id = t.folder_id
WHERE h.singleton = 1
ORDER BY t.display_order, t.id;
```

Per-network duplex overrides:

```sql
SELECT n.mcc, n.mnc, d.idx, d.hz
FROM station_head AS h
JOIN networks AS n ON n.revision_id = h.saved
JOIN network_duplex AS d
  ON d.revision_id = n.revision_id AND d.network_id = n.id
WHERE h.singleton = 1
ORDER BY n.display_order, n.id, d.idx;
```

No query needs `json_extract` to reach these fields.

## Keeping this reference current

[`schema.sql`](../crates/tetra-station/src/schema.sql) is the authoritative
definition. The table sections explain its purpose and relationships; the
complete SQL block includes every column, type, default, check, key and index.
The schema-documentation test checks that the SQL block matches that file and
that every application table has a reference section.

When changing storage, update the schema, migration, affected queries and
tests, table explanations and SQL block together. Do not change only the
diagram or add an undocumented JSON field.

## Table reference

### `revisions`

One header per saved programming version: `id`, increasing `ordinal`, optional
`parent` and public `model_version`. The optional `submission_key`,
`payload_digest` and `base_id` are one save-retry receipt; all three are present
or all are absent. They replace the old `commits` table, not the programming
entity rows below. Pruning a parent clears the history link.

### `station_head`

The one station row points to `saved`, `boot_selected` and optional `last_good`
versions. `operation_id`, `operation_revision` and `operation_initialized`
describe the one selected activation. They replace the old `applies` table;
the initialized flag does not claim that a radio is still running.

### `codeplugs`

One codeplug header per version holds the codeplug's stable `id` and
`home_network`. The home-network reference is a deferred composite foreign
key into that same version's `networks` rows. Optional home-display settings
use paired `home_display_enabled` and `home_display_pid` columns, not a feature
JSON object.

### `subscribers`

One row per version stores `issi`, `subscriber_class` and the registration
fields: `class_of_ms`, `initial_class_of_ms`, `initial_ssi`, `initial_mni`,
`initial_groups`, `request_to_append_la` and optional `energy_saving_mode`.
These are authored settings, not live registration results.

### `radio_seeds`

One row per version preserves authored compatibility values:
`initial_downlink_hz`, `initial_uplink_hz`, `main_carrier`, `band`, `offset_hz`,
`duplex_index`, `custom_duplex_spacing`, `reverse_operation`, `location_area`
and `colour_code`. They are not received serving-cell observations and do not
replace the engine's fresh-SYSINFO TX checks.

### `target_profiles`

One validation-profile row per version records `target_id`, scan/group
capacity and frequency limits. It records the limits attached to that saved
version, not a hardware configuration or permission to ignore current host
limits. Sample-rate and gain constraints have related rows below.

### `target_sample_rates`

Ordered allowed sample rates for a version's validation profile.
`position` preserves the list and `rate` stores the integer sample rate.
Removing the profile removes these rows.

### `target_gain_limits`

Named `minimum` and `maximum` gain bounds for a version's validation profile.
Each name is unique within that profile and the maximum cannot be below the
minimum. These are limits, not live gain choices or an AGC setting.

### `networks`

One row per version and network ID stores `name`, `mcc`, `mnc`,
`priority_hint`, `position` and `display_order`. Both the stable ID and MCC/MNC
pair are unique within the version. The imported priority remains a hint,
not a claim that the engine ranks cells by it.

### `network_duplex`

Each `(revision_id,network_id,idx)` row stores one spacing in `hz`.
The composite foreign key keeps it attached to the correct version and
network; deleting that network removes its overrides. There is no global
home-network fallback for an unknown serving network.

### `folders`

Folder IDs, names and ordering belong to one version. `position` preserves
the public list's order; `display_order` stores the programming order value.
Neither is an extra numeric field users must fill in.

### `talkgroups`

One row per version and talkgroup ID stores `name`, `gssi`, ordering,
optional `folder_id` and optional imported `class_hint`. GSSIs are unique
within a version. A non-null folder must exist in the same version; a null
folder means unfiled.

### `frequency_lists`

Named, ordered acquisition lists belong to one version. `kind` distinguishes
an explicit frequency `list` from a carrier `range`; their contents use the
related tables below. `dwell_ms_hint` preserves imported programming, not a
per-list PHY timer.

### `frequency_entries`

For an explicit list, each ordered row contains one frequency in `hz`.
The composite parent reference identifies both its saved version and list.
Deleting the list removes its entries.

### `frequency_ranges`

A range list has one row with `band`, `start_carrier`, `stop_carrier` and
`step`. Its offsets are separate ordered rows. The typed validator also
checks the generated acquisition candidates against capacity and host limits.

### `frequency_offsets`

Each ordered row stores one allowed offset in `hz` for a range list.
The foreign key targets `frequency_ranges`, not an unrelated explicit list.
Offsets are ordinary scalar values rather than a JSON array.

### `acquisition`

Ordered `list_id` references choose which frequency lists participate in
acquisition. Lists can remain in programming without being selected here.
Duplicate list IDs are forbidden within one version.

### `scanlists`

Named, ordered scanlists belong to one version. Their talkgroup membership
is stored in `scan_members`; the header contains no serialized member list.

### `scan_members`

Ordered talkgroup references connect one scanlist to talkgroups in the same
version. Both sides have composite foreign keys, and a talkgroup cannot
appear twice in one scanlist. Removing a scanlist removes its memberships.

### `startup`

One row per version stores `mode` as `programmed` or `last_valid` and optional
`talkgroup_id`, `folder_id` and `scanlist_id`. These columns represent HOME
for programmed mode and the explicit fallback for LAST mode. Non-null
references must exist in the same programming version.

### `startup_groups`

Ordered talkgroup references preserve the authored base startup groups.
They are separate from the current operator's removable selections and
from the HOME/LAST choice.

### `startup_raw`

Ordered raw `gssi` values preserve legacy base membership, including zero.
They are not invented talkgroup objects and therefore do not reference
`talkgroups`. This table does not restore PTT or a call.

### `startup_scanlists`

Ordered scanlist references preserve authored base startup enablement.
Each scanlist can appear once and must belong to the same saved version.

### `gateways`

One row per version and gateway ID stores `name`, ordering, gateway `issi`
and optional `prefix`. Shared external-number contacts refer to stable
gateway IDs; route availability is evaluated against programming.

### `carrier_hints`

Ordered compatibility rows preserve `name`, `band`, `carrier`, `offset_hz`,
optional colour/duplex values and `rx_only_hint`. These are stored import
hints. In particular, `rx_only_hint` is not a general transmit-inhibit control.

### `identity`

The one row holds `store_id`, `recovery_epoch`, `journal_floor` and
`submission_epoch`. Store/recovery IDs scope client writes and cursors.
`journal_floor` marks expired changes; `submission_epoch` scopes outgoing
message retry keys. These are not subscriber ISSIs or radio identities.

### `journal`

An increasing `sequence` records the affected `entity`, record `id`, returned
`version` and `mutation` (`upsert` or `delete`). This is a bounded change feed,
not another copy of each record. Its IDs intentionally are not foreign keys
to different entity tables: a deletion event must survive the deleted row.
Sequence high-water values must survive pruning and migration.

### `messages`

One row stores message identity, sequence, version, direction, read/delete
state and its actual fields: `kind`, `peer`, `destination`, `is_group`, `mcc`,
`mnc`, `pid`, `sds_reference`, `report_status`, `delivery_report_request`,
`payload` and `bit_length`.
The observed clock uses the four `observed_*` columns.

`payload` is packed binary data; its length must match `bit_length`.
Report-specific fields are allowed only for the corresponding message kinds.
A deleted-history marker retains its identity/version but clears the body
columns. This is separate from the hard deletion used by contacts.
`delivery_report_request` is null for unknown legacy intent, or 0..3 for
none/received/consumed/both on SDS-TL records. It must be null on other kinds
and deleted rows. Its value participates in submission identity.

### `read_reports`

One row per incoming `message_id` records a read-receipt job. The primary
key is a foreign key to `messages`, with cascading removal when that history
row is physically pruned. `destination` (1..16777215), `protocol_id` (128..255)
and `reference` (0..255) preserve the received protocol context without
copying the payload. `state` is queued, dispatching, admitted, unknown or
admission_rejected. Optional `engine_generation`, eight-byte `local_handle`
and `reason` retain local handoff evidence. Admitted state requires generation
and handle; it is not proof that the sender received the receipt.

Mark-read and receipt creation commit together. Duplicate reads or unread/read
toggles cannot create another job. Interrupted handoffs become unknown and
are not replayed. Restore retires old queued/in-flight receipts and suppresses
automatic receipts for restored incoming contexts.
A known admission rejection can be explicitly requeued with the current
message version, whether that message is read or unread. Read state and
requeue are one transaction; unknown custody cannot be retried this way.

### `sds_reference_guards`

`(peer,reference)` is the primary key. Peer is a 24-bit destination, or zero
for a quarantine covering every destination; reference is 0..255. These are
retired protocol reservations, not messages or copied settings. Restore
preserves reference uses from the live dataset even when the selected backup
predates them, so a late report cannot be matched to new work reusing that slot.
Guarded references are excluded from matching restored attempts too: the
backup cannot prove whether later sends reused their old protocol context.

At most 4096 guards are retained. Missing/corrupt context, interrupted restore
or a larger guard set conservatively quarantines all 256 references using
peer zero. Reporting then fails explicitly rather than guessing. Explicit
submission-context retirement can clear guards once old reports are no longer
expected. This table has no foreign key: it must outlive lost message rows.

### `outbox`

An outgoing message can have one outbox row linked by `message_id`. It holds
the submission epoch/key, retry digest, current `state` and four `updated_*`
clock columns. The payload remains in `messages`; it is not copied here.
The unique submission pair prevents a retried request from creating a second
outgoing message.

Allowed states are `queued`, `dispatching`, `admitted`, `local_result`,
`remote_report`, `unknown`, `cancelled` and `admission_rejected`. They do not
all mean successful transmission.

### `attempts`

Each bounded send attempt belongs to an outbox message. `sequence` provides
stable attempt ordering; `id` is its public identity. State and observation
time have ordinary columns. The former evidence object is now
`engine_generation`, `local_handle`, `local_admission`, `admission_reason`,
`uncertainty_reason`, `remote_reference`, `remote_peer`, `remote_protocol`,
`local_result` and `remote_report`.

The optional unsigned `local_handle` uses the eight-byte encoding described
above. Local results are `success`, `failure`, `delayed` or `unknown`;
remote reports are `delivered`, `read` or `rejected`. Null means no evidence,
not an assumed successful result.
Report references and their destination/protocol binding are saved before
handoff. They survive body tombstones and engine restarts. Allocation does
not reuse a reference while its attempt context is retained; ambiguous
reports remain unmatched. A delivered message requesting a read report is
unresolved until read/rejection evidence for that same attempt arrives.
Deletion and retention check all attempts: a resolved retry does not erase
an earlier unknown handoff or an earlier attempt still awaiting read.

Explicit retention can close the submission epoch to expire old retry keys
and prune completed tombstones. This is not automatic and does not prune
unresolved work. Only retire old completed contexts when late reports for
them are no longer expected; an eight-bit radio reference has no host epoch.

### `calls`

One row stores call identity, sequence, version, direction, `kind`, `peer`,
`group_id`, `end_reason`, `interrupted`, optional `live_call_id` and optional
`engine_generation`. Start, connection and end times use the `started_*`,
`connected_*` and `ended_*` clock columns. Optional times are wholly absent
or have a complete clock representation.

Kinds are `group`, `private`, `external` and `unknown`. A deleted-history
marker clears the body columns. A saved live call ID is correlation evidence
only; reading this row must never recreate a call.

### `address_book`

Each contact has its own `id`, opaque `version`, `name`, optional `callsign`
and typed destination columns. `target_kind='issi'` uses only `issi`;
`target_kind='external'` uses only `gateway_id` and `number`. Checks reject
mixed or incomplete destinations. There is no contact-order field, JSON body
or programming-version reference.

A gateway ID deliberately is not a foreign key to one version of `gateways`.
A later codeplug may remove that route without destroying the shared contact.
The API reports `route_unavailable` instead of retargeting the contact.
Normal contact deletion removes its row and records a journal change.

### `operator_state`

The one versioned row stores `selected_talkgroup`, `selected_contact`,
`selected_folder` and `selection_mode` (`automatic` or `manual`). A group
and contact cannot both be selected. Enabled scanlists and manual groups
are related rows, not JSON arrays.

These are remembered stable IDs, not ownership links to one saved codeplug.
The host validates them against applicable programming and handles missing
choices explicitly. A database cascade must not silently change operator
choices without their version and change notification.

### `operator_scanlists`

Ordered `scanlist_id` values belong to the singleton operator row. The parent
foreign key removes them with that state, while uniqueness forbids repeated
membership. The host checks the stable scanlist IDs against programming.

### `operator_manual_talkgroups`

Ordered `talkgroup_id` values preserve the operator's manual receive choices.
The parent and uniqueness rules match `operator_scanlists`. These choices
remain separate from the authored base groups in `startup_groups`.

### `recording_gaps`

One row records a history gap's `id`, sequence, start/end clock columns,
optional `known_dropped`, `unknown_tail` flag and `reason`. A gap must have a
known count or an explicitly unknown tail; the count is an unsigned
eight-byte scalar. This table describes missing or uncertain observations,
not audio recordings.

## Indexes and relationships

Primary and unique keys index stable IDs, version-local object identities,
list positions, duplicate memberships and retry keys. Composite foreign
keys prevent one version's scanlist or folder from referring to another
version's talkgroups. Deleting a version removes its owned programming
rows, not shared contacts or history.

The explicit indexes are:

| Index | Query it supports |
| --- | --- |
| `journal_entity_id` | Changes for an entity/record pair |
| `message_page` | Stable message sequence/ID paging |
| `call_page` | Stable call sequence/ID paging |
| `attempt_message_sequence` | Ordered attempts for one message |
| `attempt_remote_reference` | Candidate report matches by engine and reference |
| `attempt_report_reference` | Candidate report matches and allocation by destination/reference |
| `read_report_queue` | Bounded queued receipt dispatch |

An index helps find candidates; it does not make an ambiguous remote report a
confirmed match. The exact column order and all implicit unique constraints
are in the SQL definition below.

## Complete SQL definition

<!-- sqlite-schema:start -->
```sql
CREATE TABLE revisions (
    id TEXT PRIMARY KEY,
    ordinal INTEGER NOT NULL UNIQUE CHECK(ordinal>0),
    parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
    model_version INTEGER NOT NULL CHECK(model_version=2),
    submission_key TEXT UNIQUE,
    payload_digest TEXT,
    base_id TEXT,
    CHECK((submission_key IS NULL AND payload_digest IS NULL AND base_id IS NULL) OR
          (submission_key IS NOT NULL AND payload_digest IS NOT NULL AND base_id IS NOT NULL))
) STRICT;
CREATE TABLE station_head (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    saved TEXT NOT NULL REFERENCES revisions(id),
    boot_selected TEXT NOT NULL REFERENCES revisions(id),
    last_good TEXT REFERENCES revisions(id),
    operation_id TEXT,
    operation_revision TEXT REFERENCES revisions(id),
    operation_initialized INTEGER NOT NULL DEFAULT 0 CHECK(operation_initialized IN (0,1)),
    CHECK((operation_id IS NULL AND operation_revision IS NULL AND operation_initialized=0) OR
          (operation_id IS NOT NULL AND operation_revision IS NOT NULL))
) STRICT;
CREATE TABLE codeplugs (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    home_network TEXT NOT NULL,
    home_display_enabled INTEGER CHECK(home_display_enabled IN (0,1)),
    home_display_pid INTEGER CHECK(home_display_pid BETWEEN 0 AND 255),
    CHECK((home_display_enabled IS NULL)=(home_display_pid IS NULL)),
    FOREIGN KEY(revision_id,home_network) REFERENCES networks(revision_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE subscribers (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215),
    subscriber_class INTEGER NOT NULL CHECK(subscriber_class BETWEEN 1 AND 16),
    class_of_ms INTEGER NOT NULL CHECK(class_of_ms BETWEEN 0 AND 16777215),
    initial_class_of_ms INTEGER NOT NULL CHECK(initial_class_of_ms IN (0,1)),
    initial_ssi INTEGER NOT NULL CHECK(initial_ssi IN (0,1)),
    initial_mni INTEGER NOT NULL CHECK(initial_mni IN (0,1)),
    initial_groups INTEGER NOT NULL CHECK(initial_groups IN (0,1)),
    request_to_append_la INTEGER NOT NULL CHECK(request_to_append_la IN (0,1)),
    energy_saving_mode INTEGER CHECK(energy_saving_mode BETWEEN 0 AND 7)
) STRICT;
CREATE TABLE radio_seeds (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    initial_downlink_hz REAL CHECK(initial_downlink_hz>0),
    initial_uplink_hz REAL CHECK(initial_uplink_hz>0),
    main_carrier INTEGER NOT NULL CHECK(main_carrier BETWEEN 0 AND 3999),
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8),
    offset_hz INTEGER NOT NULL CHECK(offset_hz IN (0,6250,-6250,12500)),
    duplex_index INTEGER NOT NULL CHECK(duplex_index BETWEEN 0 AND 7),
    custom_duplex_spacing INTEGER CHECK(custom_duplex_spacing BETWEEN 0 AND 4294967295),
    reverse_operation INTEGER NOT NULL CHECK(reverse_operation IN (0,1)),
    location_area INTEGER NOT NULL CHECK(location_area BETWEEN 0 AND 16383),
    colour_code INTEGER NOT NULL CHECK(colour_code BETWEEN 0 AND 63)
) STRICT;
CREATE TABLE target_profiles (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    target_id TEXT NOT NULL,
    max_scan_candidates INTEGER NOT NULL CHECK(max_scan_candidates BETWEEN 1 AND 256),
    max_initial_groups INTEGER NOT NULL CHECK(max_initial_groups BETWEEN 1 AND 63),
    min_frequency_hz INTEGER NOT NULL CHECK(min_frequency_hz>0),
    max_frequency_hz INTEGER NOT NULL CHECK(max_frequency_hz BETWEEN min_frequency_hz AND 4294967295)
) STRICT;
CREATE TABLE target_sample_rates (
    revision_id TEXT NOT NULL REFERENCES target_profiles(revision_id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0),
    rate INTEGER NOT NULL CHECK(rate BETWEEN 1 AND 4294967295),
    PRIMARY KEY(revision_id,position)
) STRICT;
CREATE TABLE target_gain_limits (
    revision_id TEXT NOT NULL REFERENCES target_profiles(revision_id) ON DELETE CASCADE,
    name TEXT NOT NULL, minimum REAL NOT NULL, maximum REAL NOT NULL CHECK(maximum>=minimum),
    PRIMARY KEY(revision_id,name)
) STRICT;
CREATE TABLE networks (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0), name TEXT,
    display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    mcc INTEGER NOT NULL CHECK(mcc BETWEEN 0 AND 1023),
    mnc INTEGER NOT NULL CHECK(mnc BETWEEN 0 AND 16383),
    priority_hint INTEGER NOT NULL CHECK(priority_hint BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position), UNIQUE(revision_id,mcc,mnc)
) STRICT;
CREATE TABLE network_duplex (
    revision_id TEXT NOT NULL, network_id TEXT NOT NULL,
    idx INTEGER NOT NULL CHECK(idx BETWEEN 0 AND 7), hz INTEGER NOT NULL CHECK(hz BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,network_id,idx),
    FOREIGN KEY(revision_id,network_id) REFERENCES networks(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE folders (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE talkgroups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    gssi INTEGER NOT NULL CHECK(gssi BETWEEN 1 AND 16777215),
    folder_id TEXT, class_hint INTEGER CHECK(class_hint BETWEEN 0 AND 7),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position), UNIQUE(revision_id,gssi),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE frequency_lists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    dwell_ms_hint INTEGER NOT NULL CHECK(dwell_ms_hint BETWEEN 1 AND 4294967295),
    kind TEXT NOT NULL CHECK(kind IN ('list','range')),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE frequency_entries (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), hz INTEGER NOT NULL CHECK(hz BETWEEN 1 AND 4294967295),
    PRIMARY KEY(revision_id,list_id,position),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE frequency_ranges (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8),
    start_carrier INTEGER NOT NULL CHECK(start_carrier BETWEEN 0 AND 3999),
    stop_carrier INTEGER NOT NULL CHECK(stop_carrier BETWEEN start_carrier+1 AND 3999),
    step INTEGER NOT NULL CHECK(step BETWEEN 1 AND 65535),
    PRIMARY KEY(revision_id,list_id),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE frequency_offsets (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), hz INTEGER NOT NULL CHECK(hz IN (0,6250,-6250,12500)),
    PRIMARY KEY(revision_id,list_id,position),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_ranges(revision_id,list_id) ON DELETE CASCADE
) STRICT;
CREATE TABLE acquisition (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), list_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,list_id),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id)
) STRICT;
CREATE TABLE scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE scan_members (
    revision_id TEXT NOT NULL, scanlist_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,scanlist_id,position), UNIQUE(revision_id,scanlist_id,talkgroup_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id) ON DELETE CASCADE,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    mode TEXT NOT NULL CHECK(mode IN ('programmed','last_valid')),
    talkgroup_id TEXT, folder_id TEXT, scanlist_id TEXT,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE startup_groups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,talkgroup_id),
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup_raw (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), gssi INTEGER NOT NULL CHECK(gssi BETWEEN 0 AND 16777215),
    PRIMARY KEY(revision_id,position)
) STRICT;
CREATE TABLE startup_scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), scanlist_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,scanlist_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE gateways (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215), prefix TEXT,
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE carrier_hints (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8), carrier INTEGER NOT NULL CHECK(carrier BETWEEN 0 AND 3999),
    offset_hz INTEGER NOT NULL CHECK(offset_hz IN (0,6250,-6250,12500)),
    colour_code INTEGER CHECK(colour_code BETWEEN 0 AND 63),
    duplex_index INTEGER CHECK(duplex_index BETWEEN 0 AND 7),
    custom_duplex_spacing INTEGER CHECK(custom_duplex_spacing BETWEEN 0 AND 4294967295),
    rx_only_hint INTEGER NOT NULL CHECK(rx_only_hint IN (0,1)),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    store_id TEXT NOT NULL,
    recovery_epoch TEXT NOT NULL,
    journal_floor INTEGER NOT NULL DEFAULT 0 CHECK(journal_floor>=0),
    submission_epoch TEXT NOT NULL
) STRICT;
CREATE TABLE journal (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    entity TEXT NOT NULL CHECK(entity IN ('message','call','operator','gap','contact')),
    id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK(version>0),
    mutation TEXT NOT NULL CHECK(mutation IN ('upsert','delete'))
) STRICT;
CREATE TABLE messages (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL CHECK(version>0),
    direction TEXT NOT NULL CHECK(direction IN ('incoming','outgoing')),
    kind TEXT CHECK(kind IN ('unspecified','unitdata','status','sds_tl','unmatched_tlsds_report')),
    peer INTEGER CHECK(peer BETWEEN 0 AND 16777215),
    destination INTEGER CHECK(destination BETWEEN 0 AND 16777215),
    is_group INTEGER CHECK(is_group IN (0,1)),
    mcc INTEGER CHECK(mcc BETWEEN 0 AND 1023),
    mnc INTEGER CHECK(mnc BETWEEN 0 AND 16383),
    pid INTEGER CHECK(pid BETWEEN 0 AND 255),
    sds_reference INTEGER CHECK(sds_reference BETWEEN 0 AND 255),
    report_status INTEGER CHECK(report_status BETWEEN 0 AND 255),
    delivery_report_request INTEGER CHECK(delivery_report_request IS NULL OR
        (delivery_report_request BETWEEN 0 AND 3 AND kind='sds_tl' AND deleted=0)),
    payload BLOB,
    bit_length INTEGER CHECK(bit_length BETWEEN 0 AND 2047),
    observed_boot_id TEXT,
    observed_monotonic_ms BLOB CHECK(observed_monotonic_ms IS NULL OR length(observed_monotonic_ms)=8),
    observed_utc_ms INTEGER,
    observed_clock_quality TEXT CHECK(observed_clock_quality IN ('unknown','estimated','synchronized')),
    is_read INTEGER NOT NULL CHECK(is_read IN (0,1)),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)),
    CHECK((deleted=0 AND kind IS NOT NULL AND is_group IS NOT NULL AND payload IS NOT NULL
           AND bit_length IS NOT NULL AND length(payload)=(bit_length+7)/8
           AND observed_boot_id IS NOT NULL AND observed_monotonic_ms IS NOT NULL
           AND observed_clock_quality IS NOT NULL
           AND ((observed_clock_quality='unknown' AND observed_utc_ms IS NULL)
                OR (observed_clock_quality<>'unknown' AND observed_utc_ms IS NOT NULL)))
       OR (deleted=1 AND kind IS NULL AND peer IS NULL AND destination IS NULL AND is_group IS NULL
           AND mcc IS NULL AND mnc IS NULL AND pid IS NULL AND sds_reference IS NULL AND report_status IS NULL
           AND payload IS NULL AND bit_length IS NULL AND observed_boot_id IS NULL
           AND observed_monotonic_ms IS NULL AND observed_utc_ms IS NULL AND observed_clock_quality IS NULL)),
    CHECK(sds_reference IS NULL OR kind IN ('sds_tl','unmatched_tlsds_report')),
    CHECK(report_status IS NULL OR kind='unmatched_tlsds_report')
) STRICT;
CREATE TABLE outbox (
    message_id TEXT PRIMARY KEY REFERENCES messages(id),
    submission_epoch TEXT NOT NULL,
    submission_key TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','local_result','remote_report','unknown','cancelled','admission_rejected')),
    updated_boot_id TEXT NOT NULL,
    updated_monotonic_ms BLOB NOT NULL CHECK(length(updated_monotonic_ms)=8),
    updated_utc_ms INTEGER,
    updated_clock_quality TEXT NOT NULL CHECK(updated_clock_quality IN ('unknown','estimated','synchronized')),
    UNIQUE(submission_epoch,submission_key),
    CHECK((updated_clock_quality='unknown' AND updated_utc_ms IS NULL)
       OR (updated_clock_quality<>'unknown' AND updated_utc_ms IS NOT NULL))
) STRICT;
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
CREATE TABLE sds_reference_guards (
    peer INTEGER NOT NULL CHECK(peer BETWEEN 0 AND 16777215),
    reference INTEGER NOT NULL CHECK(reference BETWEEN 0 AND 255),
    PRIMARY KEY(peer,reference)
) STRICT;
CREATE TABLE attempts (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    message_id TEXT NOT NULL REFERENCES outbox(message_id),
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','local_result','remote_report','unknown','cancelled','admission_rejected')),
    observed_boot_id TEXT NOT NULL,
    observed_monotonic_ms BLOB NOT NULL CHECK(length(observed_monotonic_ms)=8),
    observed_utc_ms INTEGER,
    observed_clock_quality TEXT NOT NULL CHECK(observed_clock_quality IN ('unknown','estimated','synchronized')),
    engine_generation TEXT NOT NULL,
    local_handle BLOB CHECK(local_handle IS NULL OR length(local_handle)=8),
    local_admission INTEGER CHECK(local_admission IN (0,1)),
    admission_reason TEXT,
    uncertainty_reason TEXT,
    remote_reference INTEGER CHECK(remote_reference BETWEEN 0 AND 255),
    remote_peer INTEGER CHECK(remote_peer BETWEEN 1 AND 16777215),
    remote_protocol INTEGER CHECK(remote_protocol BETWEEN 0 AND 255),
    local_result TEXT CHECK(local_result IN ('success','failure','delayed','unknown')),
    remote_report TEXT CHECK(remote_report IN ('delivered','read','rejected')),
    CHECK((observed_clock_quality='unknown' AND observed_utc_ms IS NULL)
       OR (observed_clock_quality<>'unknown' AND observed_utc_ms IS NOT NULL))
) STRICT;
CREATE TABLE calls (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL CHECK(version>0),
    direction TEXT CHECK(direction IN ('incoming','outgoing')),
    kind TEXT CHECK(kind IN ('group','private','external','unknown')),
    peer INTEGER CHECK(peer BETWEEN 0 AND 16777215),
    group_id INTEGER CHECK(group_id BETWEEN 0 AND 16777215),
    started_boot_id TEXT,
    started_monotonic_ms BLOB CHECK(started_monotonic_ms IS NULL OR length(started_monotonic_ms)=8),
    started_utc_ms INTEGER,
    started_clock_quality TEXT CHECK(started_clock_quality IN ('unknown','estimated','synchronized')),
    connected_boot_id TEXT,
    connected_monotonic_ms BLOB CHECK(connected_monotonic_ms IS NULL OR length(connected_monotonic_ms)=8),
    connected_utc_ms INTEGER,
    connected_clock_quality TEXT CHECK(connected_clock_quality IN ('unknown','estimated','synchronized')),
    ended_boot_id TEXT,
    ended_monotonic_ms BLOB CHECK(ended_monotonic_ms IS NULL OR length(ended_monotonic_ms)=8),
    ended_utc_ms INTEGER,
    ended_clock_quality TEXT CHECK(ended_clock_quality IN ('unknown','estimated','synchronized')),
    end_reason TEXT,
    interrupted INTEGER CHECK(interrupted IN (0,1)),
    live_call_id INTEGER CHECK(live_call_id BETWEEN 0 AND 65535),
    engine_generation TEXT,
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)),
    CHECK((deleted=0 AND direction IS NOT NULL AND kind IS NOT NULL AND interrupted IS NOT NULL
           AND started_boot_id IS NOT NULL AND started_monotonic_ms IS NOT NULL AND started_clock_quality IS NOT NULL
           AND ((started_clock_quality='unknown' AND started_utc_ms IS NULL)
                OR (started_clock_quality<>'unknown' AND started_utc_ms IS NOT NULL)))
       OR (deleted=1 AND direction IS NULL AND kind IS NULL AND peer IS NULL AND group_id IS NULL
           AND started_boot_id IS NULL AND started_monotonic_ms IS NULL AND started_utc_ms IS NULL AND started_clock_quality IS NULL
           AND connected_boot_id IS NULL AND connected_monotonic_ms IS NULL AND connected_utc_ms IS NULL AND connected_clock_quality IS NULL
           AND ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL
           AND end_reason IS NULL AND interrupted IS NULL AND live_call_id IS NULL AND engine_generation IS NULL)),
    CHECK((connected_boot_id IS NULL AND connected_monotonic_ms IS NULL AND connected_utc_ms IS NULL AND connected_clock_quality IS NULL)
       OR (connected_boot_id IS NOT NULL AND connected_monotonic_ms IS NOT NULL AND connected_clock_quality IS NOT NULL
           AND ((connected_clock_quality='unknown' AND connected_utc_ms IS NULL)
                OR (connected_clock_quality<>'unknown' AND connected_utc_ms IS NOT NULL)))),
    CHECK((ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL)
       OR (ended_boot_id IS NOT NULL AND ended_monotonic_ms IS NOT NULL AND ended_clock_quality IS NOT NULL
           AND ((ended_clock_quality='unknown' AND ended_utc_ms IS NULL)
                OR (ended_clock_quality<>'unknown' AND ended_utc_ms IS NOT NULL))))
) STRICT;
CREATE TABLE address_book (
    id TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK(version>0),
    name TEXT NOT NULL,
    callsign TEXT,
    target_kind TEXT NOT NULL CHECK(target_kind IN ('issi','external')),
    issi INTEGER CHECK(issi BETWEEN 1 AND 16777215),
    gateway_id TEXT,
    number TEXT,
    CHECK((target_kind='issi' AND issi IS NOT NULL AND gateway_id IS NULL AND number IS NULL)
        OR (target_kind='external' AND issi IS NULL AND gateway_id IS NOT NULL AND number IS NOT NULL))
) STRICT;
CREATE TABLE operator_state (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    version INTEGER NOT NULL CHECK(version>0),
    selected_talkgroup TEXT,
    selected_contact TEXT,
    selected_folder TEXT,
    selection_mode TEXT NOT NULL CHECK(selection_mode IN ('automatic','manual')),
    CHECK(selected_talkgroup IS NULL OR selected_contact IS NULL)
) STRICT;
CREATE TABLE operator_scanlists (
    singleton INTEGER NOT NULL REFERENCES operator_state(singleton) ON DELETE CASCADE CHECK(singleton=1),
    position INTEGER NOT NULL CHECK(position>=0),
    scanlist_id TEXT NOT NULL,
    PRIMARY KEY(singleton,position),
    UNIQUE(singleton,scanlist_id)
) STRICT;
CREATE TABLE operator_manual_talkgroups (
    singleton INTEGER NOT NULL REFERENCES operator_state(singleton) ON DELETE CASCADE CHECK(singleton=1),
    position INTEGER NOT NULL CHECK(position>=0),
    talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(singleton,position),
    UNIQUE(singleton,talkgroup_id)
) STRICT;
CREATE TABLE recording_gaps (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    started_boot_id TEXT NOT NULL,
    started_monotonic_ms BLOB NOT NULL CHECK(length(started_monotonic_ms)=8),
    started_utc_ms INTEGER,
    started_clock_quality TEXT NOT NULL CHECK(started_clock_quality IN ('unknown','estimated','synchronized')),
    ended_boot_id TEXT,
    ended_monotonic_ms BLOB CHECK(ended_monotonic_ms IS NULL OR length(ended_monotonic_ms)=8),
    ended_utc_ms INTEGER,
    ended_clock_quality TEXT CHECK(ended_clock_quality IN ('unknown','estimated','synchronized')),
    known_dropped BLOB CHECK(known_dropped IS NULL OR length(known_dropped)=8),
    unknown_tail INTEGER NOT NULL CHECK(unknown_tail IN (0,1)),
    reason TEXT NOT NULL,
    CHECK(unknown_tail=1 OR known_dropped IS NOT NULL),
    CHECK((started_clock_quality='unknown' AND started_utc_ms IS NULL)
       OR (started_clock_quality<>'unknown' AND started_utc_ms IS NOT NULL)),
    CHECK((ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL)
       OR (ended_boot_id IS NOT NULL AND ended_monotonic_ms IS NOT NULL AND ended_clock_quality IS NOT NULL
           AND ((ended_clock_quality='unknown' AND ended_utc_ms IS NULL)
                OR (ended_clock_quality<>'unknown' AND ended_utc_ms IS NOT NULL))))
) STRICT;
CREATE INDEX journal_entity_id ON journal(entity,id);
CREATE INDEX message_page ON messages(sequence,id);
CREATE INDEX call_page ON calls(sequence,id);
CREATE INDEX attempt_message_sequence ON attempts(message_id,sequence);
CREATE INDEX attempt_remote_reference ON attempts(engine_generation,remote_reference);
CREATE INDEX attempt_report_reference ON attempts(remote_peer,remote_reference);
CREATE INDEX read_report_queue ON read_reports(state,message_id);
PRAGMA user_version=4;
```
<!-- sqlite-schema:end -->

# MagentaStation host API

**Implementing an MMI or Android app? Start with the complete
[MMI protocol contract](../../docs/MMI_PROTOCOL.md).** Its radio and
management appendices define every JSON payload, nested TNxx field, enum,
default, and limitation. It includes a source-derived machine-readable type
catalog and examples checked with the actual serializers. This page is the
short host overview, not a substitute for that contract.

The host runs the editor, API, database, and shared history. The radio runs
in a separate child process. Restarting the radio does not close the editor
or disconnect management clients.

Host TOML version 1 holds the database paths, listener, access rules, logging,
and SDR settings. Relative paths start at the TOML file's directory. SDR
settings belong in `[device]` and `[device.soapysdr]`.

The database holds radio programming, shared contacts, operator choices and
history in relational tables with typed columns. The API still reads and
writes version-2 `StationDocument` JSON; clients do not open SQLite or need to
know its table layout. Programming does not contain SDR settings or passwords.
If the database cannot be opened, management stays available and the radio
stays off. Missing hardware settings also keep the radio off; the host never
picks a default device.

Real SDR use also needs host-owned `[radio_limits]`, using `TargetProfile`:
`target_id`, `max_scan_candidates`, `max_initial_groups`, `min_frequency_hz`,
`max_frequency_hz`, `allowed_sample_rates`, and `gain_limits`.
List the permitted rates and a range for each configured gain, using keys such
as `rx:lna` or `tx:dac`. These are administrator-supplied limits, not measured
device capabilities. The host checks them before saving or starting and the
radio checks frequency limits before tuning. Codeplug imports and ordinary
MMI writes cannot change them. Backend `None` is the explicit offline case.

## Connect and sign in

One listener serves `/`, `/index.html`, `/styles.css`, `/app.js`, `/api.js`,
`/model.js`, `/contacts.js`, `/magentastation.svg`, and the `/ms` WebSocket connection.
`GET /health` returns `service`, `alive` and `authentication_required`.
It checks listener liveness and tells clients whether a token is required;
it does not report radio readiness. Use `host.health` through a valid
management session for database and radio details.

Configure exact `served_authorities` and `allowed_origins`. The host checks
the requested authority before checking Origin, including for static files.
Non-loopback access requires configured credentials by default, and TLS
certificate/key files. An explicit `management.allow_insecure_http=true`
permits plaintext only on a concrete private or link-local bind, not a
wildcard or public address. This exposes the token and all session data to
anyone who can observe or alter the link; use it only on an isolated trusted
link. See the [host settings example](../../crates/tetra-station/README.md)
for the exact configuration. Host/Origin checks and controller authorization
are unchanged. Do not expose a plaintext listener through an unprotected
forwarding service.

An explicit `management.allow_unauthenticated=true`, with `token_file`
omitted, permits passwordless access only on concrete private/link-local
or loopback binds. It cannot be used on wildcard/public/multicast/mapped
addresses, even with TLS. **Anyone who reaches the listener can request
management or controller roles.** Host/Origin checks, role separation,
single-controller leases and call-disruption checks remain unchanged.
The browser auto-connects in this mode and displays "No authentication".
Native hello may omit `token` or send null; no public or embedded token is
created. A private bind does not prove the network is private.

The browser or native client must trust the server certificate. Use a
certificate trusted by the platform, install the deployment CA explicitly,
or use an independently checked native certificate pin. Never turn off
certificate checks. JavaScript cannot override an untrusted certificate.

The protected token file contains one administrator token of at least
24 bytes, or JSON with separate credentials and allowed roles:

```json
{"credentials":[{"token":"replace-with-a-random-provisioned-token","roles":["management"]}]}
```

Tokens are not stored in the database, URLs, embedded assets, or browser
local storage. Signing in still works when the database is unavailable.
Clients request roles; the host grants only roles allowed by that credential.
Management access does not take control of the radio.

Use `Sec-WebSocket-Protocol: magentastation-host-v1`, then send:

```json
{"type":"hello","version":1,"token":"provisioned-token","roles":["management"]}
```

The host sends `welcome` with `session`, `host_lifetime`, granted `roles`,
capabilities, limits, and an optional controller result. Next it sends a
`snapshot` with `sequence`, `status`, and `health`.

```json
{"type":"request","session":"welcome-session","id":"1","op":"config.read","args":{}}
```

A reply contains either `{type:"response",id,result}` or
`{type:"response",id,error:{code,message,details?}}`. Request IDs are decimal
`u64` strings. Increase them within a session; do not reuse IDs or add leading
zeroes. There is no 4096-request session limit.

Events use `{type:"event",sequence,event,payload}`. Each session has its own
sequence after its snapshot. A private event for another client does not
create a gap. Events from before the snapshot are replaced by the snapshot,
not replayed afterward. This sequence is not a history cursor.

### Wire types and authorization

The external client envelope is defined in
[`host/server.rs`](src/host/server.rs); command/response payloads are
[`ControlCommand` / `ControlResponse`](../../crates/tetra-entities/src/net_control/commands.rs).
JSON enum payloads retain Rust's externally tagged spelling, for example
`{"Management":{"GetState":{"handle":1}}}`. These payload types do not change
the outer host protocol into the legacy protocol. The host/engine IPC in
`host/ipc.rs` is private and is not another native-client endpoint.
`capabilities.primitive_catalog` identifies the reused radio payload catalog
(`bluestation-ms-interface-6`); it is not the host protocol version or a
`hello.schema` field. `capabilities.document_schema` versions programming.

| Access | Operations |
| --- | --- |
| Any authenticated granted role | `host.status`, `host.health` |
| Controller authorization | `radio.acquire` |
| Current owning session | `radio.release` (empty arguments) |
| Current owning session and fresh engine/lease | `radio.command`, uplink speech |
| Management authorization | Configuration, engine lifecycle, operator state, history, messages, maintenance and store recovery |

`welcome` has `type:"welcome"`, `version:1`, `session` and `host_lifetime`
strings, granted `roles` (unordered), `controller`, `capabilities`,
`max_message_bytes`, `heartbeat_seconds`, and `timeout_seconds`.
`controller` is either `null` or
`{lease:u64,engine_generation:u64}`. Requesting the controller role attempts
initial acquisition, but authorization alone is not ownership: a stopped
engine or occupied slot leaves `controller:null`. Call `radio.acquire` to
obtain an explicit success/error after readiness or availability changes.
Repeated acquisition by the current owner returns its existing identity.

The initial `snapshot` contains `type`, `sequence:0`, `status`, and `health`.
`status` contains `host_lifetime`, `storage`, `engine`, `controller:{held}`,
and `capabilities`. The exact engine DTO is
[`EngineState`](src/host/supervisor.rs); it includes generation, lifecycle
state/reason, actual runtime/calls, active/applying/last-active evidence and
operator state. `health` adds independent host uptime, measurement
value/reason/age, recording delay/loss, queue resources and TETRA observations.
Unavailable measurements use `null` plus a reason, not an invented zero.
See [`Service::status` / `health`](src/host/service.rs) for their JSON fields.

`health` events carry that health object. `configuration`, `engine`,
`engine.fallback` and `history` events are change/lifecycle hints: their
payloads may be partial, so refetch authoritative status, programming or
durable history rather than treating every hint as a complete snapshot.
`controller.revoked` carries `{lease,reason}` and immediately invalidates
local transmit intent. The radio-specific event payloads are defined below.
RPC responses and asynchronous events can interleave; correlate responses by
request ID and do not infer command success from their arrival order.

## Read, save, and apply programming

| Operation | Arguments | Result |
| --- | --- | --- |
| `host.bootstrap` | `{}` | read-only host version, listener/editor/auth/TLS settings, and safe `hardware`; works without SQLite |
| `host.status` | `{}` | database state, radio state, controller state, safe `hardware`, capabilities |
| `host.health` | `{}` | health and measurements; `health` is an alias |
| `config.read` | optional `revision` | `revision, document, boot_selected, active, applying, last_good` |
| `config.validate` | `document` | `valid, errors:[{path,message}], warnings, restart_required` |
| `config.stage` | `document, base_revision` | `stage_id, base_revision, document, validation, diff.changed_paths, restart_required` |
| `config.commit` | `stage_id, expected_revision` | saved `revision, document` |
| `config.apply` | `revision, allow_disruption:false` | exact `revision, operation_id, state` |
| `config.select_startup` | `revision` | `boot_selected`; does not change the running radio |
| `engine.start` | `{}` | starts the selected revision and returns its operation |
| `engine.stop` | `allow_disruption:false` | `state:"stopping"` |

Revision tokens are opaque `{store_id,recovery_epoch,revision_id}` objects.
Send them back unchanged. Staging and committing reject an outdated base
instead of overwriting another editor's work.

Save and Apply are separate. A save is acknowledged only after the database
commit succeeds. It does not change the radio or its restart target.
Apply selects one exact saved revision. If only labels or future startup
choices changed, the host updates its view without restarting the radio.
`engine_loaded_revision` still identifies the revision that the child
actually loaded.

Changed radio/device settings require a radio restart. Without
`allow_disruption:true`, the radio's own processing loop checks that no call
or pending outgoing call would be interrupted. A periodic UI snapshot cannot
approve that stop. If a stop succeeds but a later database write fails, the
radio can remain off; the API reports the failure and does not silently pick
another revision.

`active` requires a running radio that acknowledged startup. `last_good`
records a previous successful selection; it does not mean the radio is
running now.
The host publishes `ready` only after saving its initial operator choices and
finishing the selected revision's startup work.

Validation uses the configured host hardware and target safety limits.
With no hardware configured, the editor can read programming and keep a draft,
but saves are blocked and `restart_required` is `null`. Choose explicit
backend `None` for offline work. Neither `host.status.hardware` nor
`host.bootstrap.hardware` returns the SDR selector. They return
`selector_configured` instead.

## Startup and operator choices

`codeplug.startup.choice` selects programmed HOME or LAST valid operator
choices with an explicit programmed fallback. A HOME folder selects its
first talkgroup by `(order,id)`, not every group in the folder.

The preferred TX group is included in desired receive intent. Explicit manual
groups, enabled scanlists and programmed base groups add other receive groups.
Switching the selected group does not remove those explicit additions.
These are requests, not proof that the network accepted an affiliation.

`operator.read` returns `{version,state}`. `operator.update` takes
`{expected_version,state}` and reports whether the running radio accepted the
change locally. A failed radio update can still have saved the requested
choice; the error explains that difference. Rejected changes are not treated
as the running radio's accepted choices.

Accepted current choices survive a radio restart within the same host run.
A fresh host start follows HOME/LAST policy. `engine.warnings` contains
warnings from the startup that actually happened, including a LAST fallback.
A label-only Apply keeps those warnings; it does not pretend a new startup
policy ran.

Calls, PTT, grants, pending call requests, and uncertain sends are never
restored. Use `operator.update` for the selected talkgroup, scanlists, additional
manual receive groups, and selection mode. The selected talkgroup is included
in receive intent; switching it preserves explicit manual groups and scanlists.
Wait for network acknowledgement rather than treating the saved choice as
confirmed affiliation. Legacy write wrappers for those settings are rejected.

Each programmed network owns its duplex overrides. TX frequency comes from
the selected received network and fresh SYSINFO: use that network's override,
or the ETSI default. Unknown networks never borrow the home/global table.
Survey, loss of the serving cell, and retuning clear TX readiness.

## Shared contacts

Contacts belong to the station address book, not a codeplug version. Editing
a contact does not save programming or restart the radio. A programming
rollback does not roll back contacts.

| Operation | Arguments | Result |
| --- | --- | --- |
| `contacts.list` | `scope?, after?, limit?:100` | `scope, contacts, next` |
| `contacts.get` | `id` | one contact record |
| `contacts.save` | `scope, expected_version, contact` | saved contact record |
| `contacts.delete` | `scope, id, expected_version` | `scope, id, version, deleted:true` |

A record is `{contact,version,route_error}`. Contact data is
`{id,name,callsign,target}` with no display-order field.
`target` is `{kind:"issi",issi}` or
`{kind:"external",gateway,number}`. Use version `0` to create a new ID and
the current row version to update or delete it.
Treat versions as opaque returned numbers, not row counters. Do not assume a
new contact has version `1` or calculate the next version. Deleting frees the
row; a later explicit create may reuse its ID with a new version. An old
update version still fails rather than overwriting that new contact.

Keep the returned `scope:{store_id,recovery_epoch}` and send it back on
writes and later pages. It prevents an old client from writing into a restored
database. Page limits are 1..100; `next` is the next page's `after` value.
There is no server-side search. Clients must not call a search complete until
they have fetched the full set.

`contacts.changed` sends `{scope,id,version,deleted}` after a successful write.
Refresh after that event, a programming change, or reconnect. Keep an unsaved
form and its original version when another client edits the same row.
The history change list also includes the `contact` entity; use these contact
operations to read its data.

External contacts keep their gateway reference. Reads check it against the
running program, or the boot-selected program while the radio is off. If the
gateway is unavailable, `route_error` contains
`{code:"route_unavailable",message}`. The host never substitutes another
gateway. This does not block unrelated radio programming or startup. Deleting
the selected contact clears only that selection, not current groups or
scanlists.

## Native radio commands and speech

Only one client can hold the radio controller lease. Native clients may
request both management and controller roles. `radio.acquire` and
`radio.release` manage that lease.

`radio.command` takes `{engine_generation,lease,payload:ControlCommand}` and
returns a queued `command_id`, not radio success. `radio.response` reports
the local result. `radio.operation` reports scan/camp outcomes.
Status includes current survey/operator state and a bounded list of recent
and pending operations. Ignore replies from an old generation or lease.

The host allocates internal SAP handles. Match results by outer `command_id`,
not the handle supplied in the legacy payload. Camp's legacy `register` flag
means forced registration versus normal policy; `false` is not receive-only.
Raw `GetConfig` describes what the child loaded, not a later saved revision.
Unversioned `SetConfig` and `ApplyConfig` cannot write this database.

The queued result is `{command_id,state:"queued",engine_generation,lease}`.
A `radio.response` event's payload is either
`{command_id,engine_generation,lease,payload:ControlResponse}` or
`{command_id,engine_generation,error:{code,message}}`.
The rejection has no lease field. Match it to the original pending command
and its saved lease; never attach an old command to a new lease.
`radio.operation` carries
`{engine_generation,operation_id,outcome:OperatorOutcome}`.
`radio.event` carries `{engine_generation,payload:ServerFrame}`.
The nested [`ServerFrame`](../../crates/tetra-entities/src/ms_interface/mod.rs)
describes an engine event. It is not a second client handshake.

Speech uses a separate frame:
`{type:"speech",session,engine_generation,lease,payload:MsUplinkSpeech}`.
Downlink speech also carries the current generation and lease. Speech queues
hold two frames and drop frames older than 120 ms using an OS monotonic clock.
PTT/release commands use the reliable command path, not the speech queue.

Uplink `payload` is the externally tagged `ControlCommand` variant:
`{"MsUplinkSpeech":{"call_identifier":7,"frame_bits":274,"data":bits}}`,
where `bits` denotes an array of exactly 274 integer entries, each `0` or `1`
(two 137-bit ACELP frames). This notation is structural, not a literal JSON
message: supply the actual vocoder bits. They are **one bit per byte entry**,
not packed bytes or PCM. Uplink has no sequence, BFI or request-handle field.
It is fire-and-forget and still requires fresh transmit intent and an actual
floor grant.

Downlink is `{type:"speech",engine_generation,lease,payload:ServerFrame}`.
Its nested `ServerFrame::Speech.payload` is
[`TelemetryEvent::MsSpeechFrame`](../../crates/tetra-entities/src/net_telemetry/events.rs):
`call_identifier`, `timeslot`, `sequence`, optional `transmitting_party_ssi`,
`frame_bits`, `bad_frame`, and `data`. Honor its sequence/BFI and bit layout.
Do not use the nested engine session string as the outer host session ID.

## Shared history and outgoing messages

| Operation | Arguments | Result |
| --- | --- | --- |
| `history.sync` | `{}` | `SyncStatus` |
| `history.page` | `entity:"message"|"call", boundary?, after?, limit?:50` | `records, boundary, next` |
| `history.changes` | `cursor, limit?:100` | changes since that cursor |
| `history.get` | `entity, id` | one record |
| `history.read` | `id, expected_version, is_read` | updated message |
| `history.delete` | `entity, id, expected_version` | deleted-record marker |
| `history.gaps` | optional `limit` | known lost records or uncertain endings |

Page/change limits are 1..100. Restoring a backup invalidates old revision
tokens, history cursors, and outgoing submission epochs.

`messages.submit` takes `submission_key:{epoch,key}`, `destination`, `group`,
`pid`, packed `payload` bytes, and `bit_length`. SDS-TL supports PID 128..255,
SSI 1..16777215, and up to 2023 user-data bits. The host saves the job before
acknowledging it. Repeating the same key/content does not create another job.
Accepted jobs belong to the station and survive an MMI disconnect.

`messages.cancel {id}` cancels only a job not yet dispatched.
`messages.attempts {id}` shows the known results of each attempt.
`messages.retry {id,acknowledge_duplicate_risk:true}` requires the caller to
accept the risk of a duplicate. Uncertain attempts are not retried
automatically. Clients do not supply the observation time.

This backend cannot match a lower-layer transfer result to a specific send.
Local acceptance is not transmission or delivery. Individual SDS submissions
can request `Received`, `Consumed` or `ReceivedAndConsumed`; omitted/null/None
preserves the no-report default. Requests are saved, and references are bound
to destination/protocol before handoff. Actual reports update the uniquely
matched attempt, including delayed reports after a restart. Ambiguous reports
stay unmatched, and SDS-ACK is not delivery evidence.
`MessageRecord.remote_report` exposes actual delivered/read/rejected evidence.
Incoming mark-read queues one consumed receipt when requested; duplicate reads
do not resend it, and unknown handoffs are not replayed. `read_receipt` reports
only local queue/admission state. Read receipts wait for registered service.
History keeps `body.kind` (`sds_tl`, `unitdata`, `status`, or
`unmatched_tlsds_report`) and optional `sds_reference`/`report_status`.

## Import, backups, and recovery

`maintenance.export {format,revision?}` supports version-2 `station_json` and
`codeplug_json`. Portable codeplug JSON excludes the subscriber and history.
Neither native version-2 format includes host hardware.

`maintenance.import {format,document,base_revision}` creates a reviewable
stage, never an automatic save. It accepts native version-2 formats and these
explicit old formats:

| Format | Input |
| --- | --- |
| `station_v1_json` | full old station document |
| `codeplug_v1_json` | old portable `{schema_version:1,codeplug}` |
| `legacy_toml` | TOML string |

Portable import uses the real base subscriber; it never invents an identity
or device. Results include separate `contacts`, `import_warnings`, and nullable
migration-only `host_device`. Extracted hardware is never installed remotely.
Imported contacts are not saved with programming. Let the user review them,
then explicitly call `contacts.save` per row. Create-only import uses version
`0` and reports each conflict rather than overwriting an existing contact.
Portable address-book files use `{schema_version:1,contacts:[...]}` without
row versions or database scope.

`maintenance.backup {}` returns `{id,bytes}`.
`maintenance.list_backups {}` returns `{backups}`.
`maintenance.restore {id,allow_disruption:false}` requires a stopped radio
unless disruption is explicitly allowed. Backup IDs are server-generated
UUIDs, not filesystem paths. Backups use SQLite's backup API. Restore blocks
old pending sends from replaying and requires an explicit radio start.

First-use setup and recovery are explicit authenticated operations:
`store.initialize {document}`, `store.initialize_legacy {document}`,
`store.finalize_initialization {}`, and `store.adopt {}`. Legacy initialization
returns the converted document, warnings, and extracted hardware without
adopting that hardware. Interrupted work uses
`store.resume_initialization {document}`, `store.resume_adoption {}`, or
`store.resume_restore {id,allow_disruption}`. These requests never start RF
automatically. An unavailable database alone is not evidence of first use
and must not be presented as an invitation to reset it.

Database schema 4 is separate from document version 2 and host protocol
version 1. Normal startup refuses older or newer unsupported database schemas
and keeps management available with the radio off. It never resets an old
database to make it open.

`--migrate-store HOST_TOML` explicitly migrates supported schema-1, schema-2 and schema-3
databases to schema 4. Stop the host first. The command refuses a live
configured listener and respects SQLite writer exclusion. It keeps a
SQLite-aware backup in the source format and a new protected JSON receipt.
The receipt identifies the destination schema and keeps any extracted old
hardware settings and migration warnings. Existing versions keep their stored
limits. For schema-1 data that has no stored profile, the configured
`radio_limits` profile supplies the missing metadata. Migration checks that
the old data is valid but does not discard historical programming because
today's hardware has different limits. Save, Apply, and startup still check
the selected programming against the current host limits.
This command does not start the radio, adopt hardware, or change the public
JSON formats. If writing the receipt fails, the error names the recoverable
backup.

Older software must not open the migrated file. For a software rollback, stop
the host and use the preserved pre-migration backup with the matching older
software and binding. Data written after migration is not in that backup.

Configure persistent local storage for database, binding, and backups. The
host never falls back to a temporary/default database. Protect these files,
credentials, journals, backups, and logs with OS ownership/permissions.
SQLite does not encrypt data or guarantee physical erasure of deleted rows.

## Limits, logging, and health

Messages are limited to 1 MiB, sessions to 16, pending requests to eight per
session, and stages to one per editor. HTTP/hello deadlines are two seconds.
The host pings every five seconds and closes a connection after 15 seconds
without a pong.

Host and radio logs use the host filter/directory with bounded writers:
`host.log` and `radio.log`, rotated daily. Disk-free and host RSS observations
are collected away from radio processing. Missing measurements include a
reason and age rather than a made-up value.

Recording reports dropped records, unknown endings, and observed delays.
Software tests do not prove over-air timing, physical power-loss behavior,
RF authorization, or complete ETSI conformance.

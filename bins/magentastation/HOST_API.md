# Persistent host API

The host configuration uses `tetra_station::bootstrap::HostConfig` version 1.
Paths are relative to the host TOML directory. Radio programming is a typed
`StationDocument` in the bound SQLite store, not a second editable host TOML.
Opening a missing, corrupt, unbound, or interrupted store leaves management
online and the engine inhibited. Initialization and recovery are explicit.

The same listener serves `/`, `/index.html`, `/styles.css`, `/app.js`, `/api.js`,
`/model.js`, `/magentastation.svg`, and the `/ms` WebSocket upgrade.
`GET /health` reports listener liveness only; authenticated `host.health`
reports storage, radio, and TETRA observations independently.

## Trust and sessions

Configure exact `served_authorities` and `allowed_origins`. Authority is
validated before Origin, including for static requests. Non-loopback access
requires actual TLS certificate/private-key files and host-owned credentials.
Do not expose a plaintext loopback listener through an unprotected forwarding
service. Certificate enrollment is an administrator operation: provide a
certificate/name trusted by the browser/OS, or explicitly install the
deployment CA using that platform's trust controls. JavaScript cannot pin or
override an untrusted certificate. Native clients must use their configured
CA or independently verified certificate pin, never disable verification.

The protected token file contains either one administrator token (at least
24 bytes, management and controller authorization), or least-privilege JSON:

```json
{"credentials":[{"token":"replace-with-a-random-provisioned-token","roles":["management"]}]}
```

Tokens are not store data, URLs, embedded assets, or browser local storage.
The host can authenticate recovery sessions while SQLite is unavailable.
Clients request roles; the server grants only the credential's configured roles.
Management sessions do not seize or release the single RF controller lease.

Negotiate `Sec-WebSocket-Protocol: magentastation-host-v1`, then send:

```json
{"type":"hello","version":1,"token":"provisioned-token","roles":["management"]}
```

`welcome` supplies `session`, `host_lifetime`, granted `roles`, capabilities,
limits and an optional controller acquisition result. A `snapshot` follows
with `sequence`, `status`, and `health`. Messages are bounded to 1 MiB,
connections to 16, pending requests to eight per session, and staged documents
to one per editor. Ping interval is five seconds; an unanswered ping expires
after 15 seconds. Initial HTTP/hello deadlines are two seconds.

```json
{"type":"request","session":"welcome-session","id":"1","op":"config.read","args":{}}
```

Replies are `{type:"response",id,result}` or
`{type:"response",id,error:{code,message,details?}}`. Request IDs are canonical
decimal `u64` strings, strictly increasing within a session (no leading zero,
reuse, or 4096-request lifetime cap). Events are
`{type:"event",sequence,event,payload}`. Each authenticated session has its own
consecutive event sequence, starting after its snapshot boundary. Assignment
and enqueue are ordered together; a private event for one client creates no
gap for another. Pre-snapshot events are superseded, not replayed backward.
This ephemeral session sequence is not a durable history cursor.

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

## Programming and lifecycle

| Operation | Arguments | Result |
| --- | --- | --- |
| `config.read` | optional `revision` | `revision, document, boot_selected, active, applying, last_good` |
| `config.validate` | `document` | `valid, errors:[{path,message}], warnings, engine_fingerprint, restart_required` |
| `config.stage` | `document, base_revision` | `stage_id, base_revision, document, validation, diff.changed_paths, restart_required` |
| `config.commit` | `stage_id, expected_revision` | durable `revision, document` |
| `config.apply` | `revision, allow_disruption:false` | exact `revision, operation_id, state` |
| `config.select_startup` | `revision` | `boot_selected`; no live activation |
| `engine.start` | `{}` | boot-selected activation operation |
| `engine.stop` | `allow_disruption:false` | `state:"stopping"` |

Revision tokens are opaque objects `{store_id,recovery_epoch,revision_id}`.
Save never selects a startup or fault-restart target. Apply pins an immutable
revision. A label-only/equal-fingerprint Apply requires a live matching ready
engine and publishes only the host projection; `engine_loaded_revision`
remains the actual initialization evidence. Changed engine settings restart
only the child process. The RF/router owner admits nondisruptive stop against
actual calls and pending originations, not a periodic UI snapshot.

An admitted stop followed by a failed durable selection can leave the engine
off with an explicit error; it never silently changes the selected revision.
Active is unavailable without a live acknowledged engine. Last-good is
historical, not proof of current readiness.

Current validated operator intent survives same-host engine restarts.
Cold boot uses programmed startup policy unless `resume_on_cold_boot` was
explicitly selected. PTT, grants, pending call requests and uncertain sends
never resume. `operator.read` returns `{version,state}`; `operator.update`
takes `{expected_version,state}`. Its durable intent is distinct from observed
network affiliation; radio admission failures are explicit.
Use stable-ID `operator.update` for scanlist activation, manual affiliations
and persistent selection mode. Direct legacy wrappers for those changes are
rejected in this host catalog so they cannot bypass station-owned intent.

## Native radio lane

`radio.acquire` and `radio.release` manage the controller lease. Native clients
may request management and controller roles together. `radio.command` takes
`{engine_generation,lease,payload:ControlCommand}` and returns a queued
`command_id`, not radio success. `radio.response` and `radio.operation` events
provide local admission and correlated scan/camp outcomes. Reconnect status
includes the radio operator/survey state plus bounded pending/recent operation
identities. Discard outcomes from an obsolete engine/lease. Camp's legacy `register` flag means
force registration versus normal policy; `false` is not receive-only.
The host allocates per-engine SAP handles; correlate by the outer `command_id`,
not the supplied legacy payload handle. Raw `GetConfig` is an engine-loaded
diagnostic export, not the saved or metadata-published programming head.

The queued result is
`{command_id,state:"queued",engine_generation,lease}`.
A `radio.response` event's payload is either
`{command_id,engine_generation,lease,payload:ControlResponse}` or
`{command_id,engine_generation,error:{code,message}}`.
The rejection variant has no lease field: correlate it with the original
pending command and its captured lease; never reattach an old command to a
new lease. `radio.operation` carries
`{engine_generation,operation_id,outcome:OperatorOutcome}`.
`radio.event` carries `{engine_generation,payload:ServerFrame}`.
The nested [`ServerFrame`](../../crates/tetra-entities/src/ms_interface/mod.rs)
is an engine observation, not a second outer handshake/session.

Unversioned `SetConfig`/`ApplyConfig` cannot write this store. Use the typed CAS
operations. SDS submissions use the durable messages API rather than a
controller-owned transient command.

Speech has a separate frame:
`{type:"speech",session,engine_generation,lease,payload:MsUplinkSpeech}`.
Downlink speech frames carry the fresh generation and lease. Local IPC speech
is bounded to two frames and 120 ms age, using process-independent OS
monotonic uptime, never a serialized Rust `Instant`. Reliable PTT/release
commands are not put in a lossy speech queue.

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

## History, custody and maintenance

`history.sync` returns the store's `SyncStatus`; `history.page` takes
`{entity:"message"|"call",boundary?,after?,limit?:50}` and returns
`{records,boundary,next}`. Limits are 1..100. `history.changes` takes
`{cursor,limit?:100}`. `history.get` takes `{entity,id}`.
`history.read` takes `{id,expected_version,is_read}`.
`history.delete` takes `{entity,id,expected_version}`. These return typed
records/tombstones. `history.gaps` exposes detected loss and uncertain tails.
Restore invalidates revision tokens, history cursors and submission epochs.

`messages.submit` takes `submission_key:{epoch,key}`, `destination`, `group`,
`pid`, packed `payload` bytes and `bit_length` (at most 2023 SDS-TL user bits).
Admission is persisted before acknowledgment and is idempotent by key/content.
The client does not supply observation time. `messages.cancel {id}` succeeds
only before dispatch; afterward it returns too-late. `messages.attempts {id}`
shows real custody/admission evidence. `messages.retry` requires
`{id,acknowledge_duplicate_risk:true}`; uncertain attempts never auto-replay.

This backend has no handle-correlated lower-layer transfer reporter. Local
admission is not transmission. Local transfer results remain unavailable.
Delivery/read requests other than `None` are rejected explicitly by this
durable submission API. Received TLSDS reports remain unmatched history
evidence: their eight-bit reference does not prove a host/engine epoch.
Records label `body.kind` (`sds_tl`, `unitdata`, `status`, or
`unmatched_tlsds_report`) and retain optional `sds_reference`/`report_status`.
An unmatched received report is not promoted into outgoing delivery evidence.

`maintenance.export {format,revision?}` supports `station_json`,
`codeplug_json`, and explicit `legacy_toml`. Import takes
`{format,document,base_revision}` and produces a reviewable stage, never an
implicit commit. Full JSON preserves stable IDs; legacy export cannot.
Portable codeplug export excludes subscriber/device settings and history.

`maintenance.backup {}` returns `{id,bytes}`; `maintenance.list_backups {}`
returns `{backups}`. Restore takes `{id,allow_disruption:false}` and requires a
stopped engine unless disruption is explicitly authorized. Backup IDs are
server-generated UUIDs, never filesystem paths. SQLite's online backup API
is used; full restore quarantines pending sends and requires explicit start.

`store.initialize {document}`, `store.finalize_initialization {}`, and
`store.adopt {}` are authenticated explicit provisioning/recovery operations.
`store.initialize_legacy {document}` explicitly imports a legacy TOML into a
new store, returning the typed document and warnings. Interrupted provisioning
has explicit `store.resume_initialization {document}`,
`store.resume_adoption {}`, and `store.resume_restore {id,allow_disruption}`.
They never open RF automatically in that same initialization request.
OS ownership must protect the DB, binding, credential files, journals,
backups and logs. SQLite is not encryption or secure erasure.

Host and engine logging both consume the host logging filter/directory through
bounded nonblocking writers (`host.log` / `radio.log`, daily rotation).
Health caches real disk-free and host RSS observations off the RF/network
lanes; unavailable measurements retain reasons and ages. Recording reports its
250 ms software deadline, measured queue-to-commit delay/commit duration and
overruns, not a claim of qualified flash power-loss survival.

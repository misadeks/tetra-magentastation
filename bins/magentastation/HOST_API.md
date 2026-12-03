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
{"type":"request","session":"welcome-session","id":"unique-string","op":"config.read","args":{}}
```

Replies are `{type:"response",id,result}` or
`{type:"response",id,error:{code,message,details?}}`. Request IDs cannot be
reused in a session. Events are `{type:"event",sequence,event,payload}`.
The ephemeral event sequence is not a durable history cursor.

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

## Native radio lane

`radio.acquire` and `radio.release` manage the controller lease. Native clients
may request management and controller roles together. `radio.command` takes
`{engine_generation,lease,payload:ControlCommand}` and returns a queued
`command_id`, not radio success. `radio.response` and `radio.operation` events
provide local admission and correlated scan/camp outcomes. Reconnect status
includes the radio operator/survey state. Camp's legacy `register` flag means
force registration versus normal policy; `false` is not receive-only.

Unversioned `SetConfig`/`ApplyConfig` cannot write this store. Use the typed CAS
operations. SDS submissions use the durable messages API rather than a
controller-owned transient command.

Speech has a separate frame:
`{type:"speech",session,engine_generation,lease,payload:MsUplinkSpeech}`.
Downlink speech frames carry the fresh generation and lease. Local IPC speech
is bounded to two frames and 120 ms age, using process-independent OS
monotonic uptime, never a serialized Rust `Instant`. Reliable PTT/release
commands are not put in a lossy speech queue.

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
They never open RF automatically in that same initialization request.
OS ownership must protect the DB, binding, credential files, journals,
backups and logs. SQLite is not encryption or secure erasure.

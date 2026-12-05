# MagentaStation MMI contract for Android clients

This is the complete public JSON/WebSocket contract for an MMI: the app that
shows station state, controls calls, handles speech, and manages programming
and shared data. It describes the implemented host API, not an over-air
protocol or a promise of complete ETSI support.

Give an implementation agent this file **and all four references below**.
No field definition requires reading Rust source.

| File | Purpose |
| --- | --- |
| [MMI_RADIO.md](MMI_RADIO.md) | Every radio command/response/event, TNMM/TNCC/TNSDS/TLSDS fields/enums and practical limitations |
| [MMI_MANAGEMENT.md](MMI_MANAGEMENT.md) | Every host operation, programming, contacts, history, messages, operator choices, and recovery |
| [MMI_FIELDS.md](MMI_FIELDS.md) | Exhaustive generated field/type/default/tagging reference for all serialized payloads and operation argument objects |
| [mmi-types.json](mmi-types.json), [mmi-examples.json](mmi-examples.json) | Machine-readable Serde type catalog and examples checked using the actual serializers |

Use the prose operation rules as well as the field catalog. A type's existence
does not mean its operation is supported. In particular, raw SDS/group
wrappers are forbidden, some setup options are ignored, and several enum
values represent features the current backend cannot provide.

## 1. Versions and scope

| Name | Current value | Meaning |
| --- | --- | --- |
| WebSocket subprotocol | `magentastation-host-v1` | This outer connection protocol |
| `hello.version` / `welcome.version` | `1` | Host envelope version |
| `capabilities.primitive_catalog` | `bluestation-ms-interface-6` | Reused radio payload catalog; **not** a `hello.schema` field |
| `capabilities.document_schema` | `2` | Radio programming JSON |
| Address-book file version | `1` | Portable contacts file |

The database schema and application release version are separate. Clients
use the API, not the database. Do not copy the old `magentastation-ms-v1`
hello/command/session transport. Some nested radio event objects keep that
catalog's field names, but they are payloads inside this host protocol.
Private host/engine IPC is not an MMI API.

Authentication defaults remain TLS/server-certificate verification plus a
provisioned token. Explicit private-link HTTP and unauthenticated options
are described below. There is no
mTLS enrollment, pairing, token issuance, or protocol-2 handshake.

## 2. Find an endpoint, then establish trust

Discover DNS-SD `_magentastation._tcp.local.`; Android NSD uses service type
`_magentastation._tcp.`. Resolve PTR/SRV/TXT plus A/AAAA. Use the SRV port,
not an assumed default. TXT fields are:

| Key | Value |
| --- | --- |
| `api` | `"1"` |
| `protocol` | `"magentastation-host-v1"` |
| `path` | `"/ms"` |
| `tls` | `"1"` or `"0"` |
| `authority` | one exact configured HTTP authority, such as `station.example:9100` |

The instance name is a display hint and may change to resolve a name collision.
Discovery version 1 advertises no station/subscriber identity and no token or
credentials. The authenticated snapshot's `store_id` is separate.

Use the resolved network/interface and IP addresses for TCP. Keep IPv6 scope
IDs. Use the TXT authority for HTTP `Host` and the configured TLS name; do not
silently replace it with an IP that fails the server's allowed-authority
check. Bracket IPv6 literals in an authority. The advertised authority is
untrusted until checked against the user's configured trust and endpoint.

On Android, use `NsdManager` and the resolved `Network` with network-bound
sockets/DNS when available. Request the local-network/network permissions
required by the targeted Android version. Do not require the station network
to have Internet access or the `VALIDATED` capability. A manual endpoint is
always a fallback; do not add a custom UDP discovery protocol.

**Discovery is not authentication.** Never send a stored token solely because
a service has a familiar instance name. Verify the trusted endpoint and TLS
certificate first. Preserve normal certificate/name checks, including when
connecting through a resolved IP with a separate TLS hostname. Do not install
a trust-all verifier. Plaintext is allowed on loopback or through the host's
default-false `allow_insecure_http` option on a concrete private/link-local bind.
The latter requires a token by default, but exposes credentials and all traffic.
The separate explicit unauthenticated option below removes that requirement
only for the selected private deployment.
It is for an explicitly selected trusted private-link deployment, not an
automatic fallback or an unprotected forwarding service.
Reject plaintext advertisements unless the user has configured that exact
HTTP deployment. The `tls` hint does not authorize a downgrade or credential
reuse. Native Android clients also need an appropriate narrowly scoped
cleartext-network policy when supporting this explicit mode.

Use `wss://<trusted-authority>/ms` for network access. The host checks exact
HTTP authority, then Origin if present. A native client may omit Origin;
if sent, it must be in the configured origin allowlist. It must still provide
the normal WebSocket upgrade headers and negotiate
`Sec-WebSocket-Protocol: magentastation-host-v1`.
Discovery can be disabled or unavailable; management stays available. A
loopback-only listener is not advertised. See [MS_DISCOVERY.md](MS_DISCOVERY.md)
for host configuration and interface behavior; it does not change this
authentication or radio contract.

## 3. Sign in and bootstrap

Send UTF-8 JSON text messages, not bitcode or JSON in binary frames.
After the WebSocket upgrade, send:

<!-- host:hello -->
```json
{"type":"hello","version":1,"token":"provisioned-token","roles":["management","controller"]}
```

| Hello field | Type / behavior |
| --- | --- |
| `type` | exact `"hello"` |
| `version` | integer `1` |
| `token` | string required by default; omission/null allowed only on an explicitly unauthenticated host |
| `roles` | array/set of `"management"` and/or `"controller"`; the granted intersection must not be empty |

The token is provisioned out of band. Do not put it in a URL, query string,
log, mDNS record, screenshot, or codeplug. Store it using platform-protected
credential storage. The host does not provide an unauthenticated token
retrieval endpoint.

The default-false `management.allow_unauthenticated` host option permits
open management/control only on a concrete private/link-local or loopback
bind with no `token_file`. Anyone who reaches that listener can request the
known roles; empty roles remain invalid, and role separation, controller
leases and radio safety checks still apply. A native client may omit token
or send null on an explicitly selected open deployment. Do not invent a
dummy/public token, infer this permission from mDNS, or bypass normal token
authentication on other hosts.

`GET /health` reports `authentication_required:boolean` alongside `service`
and `alive`. The browser uses an explicit false value to auto-connect without
a credential prompt. Older hosts omit the flag and retain normal login.
Host/Origin validation applies to this endpoint too. This flag is not radio
readiness, a controller grant or proof of a trusted/isolated network.

The server sends `welcome`, then `snapshot`:

<!-- host:welcome -->
```json
{"type":"welcome","version":1,"session":"session-uuid","host_lifetime":"host-uuid","roles":["management","controller"],"controller":{"lease":1,"engine_generation":1},"capabilities":{"protocol":"magentastation-host-v1","primitive_catalog":"bluestation-ms-interface-6","document_schema":2,"management":true,"controller_lease":true,"configuration_cas":true,"durable_history":true,"durable_outbox":true,"shared_contacts":true,"address_book_schema":1,"standard_sds_transfer_result":false,"sds_remote_report_correlation":false,"sds_transfer_result_reason":"backend has no handle-correlated lower-layer transfer evidence","speech_max_age_ms":120,"speech_queue_frames":2,"history_recording":"bounded_nonblocking","radio_clock":"received_downlink_only","event_sequence_scope":"session","request_id_format":"increasing_decimal_u64","roles":["management","controller"],"limits":{"message_bytes":1048576,"sessions":16,"stages_per_session":1,"history_page":100}},"max_message_bytes":1048576,"heartbeat_seconds":5,"timeout_seconds":15}
```

All shown welcome fields are present. `roles` are granted roles, not an echo
of requested roles; order is unspecified. `controller` is nullable.
Requesting the controller role attempts acquisition, but an occupied or
unready radio can leave it null. Call `radio.acquire` after readiness to get
an explicit success/error. A management-only app never takes a radio lease.

`snapshot = {type:"snapshot",sequence:u64,status:Status,health:Health}`.
The initial sequence is currently 0. `Status`, `Health`, `Capabilities`,
engine state, and all their dynamic members are fully defined in
[MMI_MANAGEMENT](MMI_MANAGEMENT.md#status-bootstrap-and-health).

Do not enable PTT from remembered UI state. Wait for this authenticated
snapshot and a fresh controller result. Treat changed `host_lifetime` as a
new host run and invalidate all old leases, requests, calls, and speech.

## 4. Requests, responses, and errors

<!-- host:status -->
```json
{"type":"request","session":"session-uuid","id":"1","op":"host.status","args":{}}
```

| Field | Rule |
| --- | --- |
| `type` | `"request"` |
| `session` | exact session from welcome |
| `id` | **string**, canonical decimal integer 1..18446744073709551615, strictly increasing within this session |
| `op` | exact operation string, at most 80 UTF-8 bytes |
| `args` | JSON object; omission defaults to `{}`; never `null` |

No leading zero, sign, reused ID, numeric JSON ID, or session carry-over.
Use arbitrary precision for the full unsigned range, or stop/reconnect
before a signed counter overflows. There is no 4096-request lifetime cap.
Up to eight requests can be pending per session; replies need not be in
request order. Match replies by exact string ID. The following response
examples illustrate separate release and conflicting-edit operations, not
the result of the status request above.

```json
{"type":"response","id":"4","result":{"released":true}}
```

```json
{"type":"response","id":"2","error":{"code":"conflict","message":"saved revision or record version changed"}}
```

A response has exactly one of `result` or `error`.
`ApiError={code:string,message:string,details?:json}`; `details` is omitted
when absent, not necessarily present as null. Read `code` for handling and
show `message` as an explanation; do not parse prose as a machine enum.

| Error code | Client action |
| --- | --- |
| `invalid_request` | Fix envelope/argument shape or unsupported data encoding. |
| `validation_failed` | Keep edits. Show validation paths/details or the supplied reason. |
| `conflict` | Reload current data; preserve original draft/version for explicit reconciliation. |
| `resync_required` | Discard stale scopes/cursors; resnapshot. Do not retarget/replay a write. |
| `busy` | Operation not admitted, except an operator error may explicitly say the intent was already saved. Wait for new status/user decision. |
| `forbidden`, `unauthorized` | Wrong role, owner/session, or wrapper; do not bypass by changing IDs. Authentication failures before welcome normally close the connection. |
| `engine_unavailable` | Radio is not ready, generation is stale, or control delivery failed. Reset local PTT intent. |
| `store_unavailable` | Management can remain connected, but storage is unavailable. Preserve edits; no automatic reset. |
| `not_found` | Record/stage is absent or expired. |
| `too_late` | Job is no longer cancellable or record cannot safely be deleted/retried. |
| `unsupported` | Feature/format/backend evidence is unavailable; disable it, not fake success. |
| `quota_exceeded`, `disk_full`, `disk_space_unavailable` | Keep edits; show storage issue and require explicit maintenance. |
| `hardware_profile_unavailable` | Real SDR configuration lacks explicit trusted limits; local administrator action is needed. |
| `internal` | Request could not complete normally; reconcile reads before uncertain writes are retried. |

Some malformed/stale frames (bad session, non-increasing ID, binary frame,
unknown top-level fields/types) close the connection instead of returning a
response. Invalid speech may produce
`{type:"error",code:string,message:string}` with no request ID.
No success reply proves a physical radio action occurred.

## 5. Events and resynchronization

`Event={type:"event",sequence:u64,event:string,payload:json}`.
Each authenticated session has its own consecutive sequence after its
snapshot. A private event for another client makes no gap. Pre-snapshot
updates are superseded by the snapshot. Replies and speech are not numbered
in this event sequence.

| `event` | `payload` |
| --- | --- |
| `health` | full `Health` |
| `configuration` | change hint: `{saved:RevisionToken}` or current `Status`; refetch `config.read`/status |
| `engine` | lifecycle hint, e.g. `{state,engine_generation,active}` or `{state:"interrupted",engine_generation,reason}`; early failures may be `{state:"fault",reason}` |
| `engine.fallback` | `Activation` on an automatic last-good attempt, or `{error:ApiError}` |
| `history` | `{head:ChangeCursor}`, `{gap:true,reason:string}`, or `{gap:true,known_dropped:u64}` |
| `contacts.changed` | `{scope:AddressBookScope,id:string,version:u64,deleted:boolean}` |
| `controller.revoked` | `{lease:u64,reason:string}` |
| `messages.rejected` | `{id:string,reason:string,state:"admission_rejected"}` |
| `radio.response` | `{command_id:string,engine_generation:u64,lease:u64,payload:ControlResponse}` or `{command_id:string,engine_generation:u64,error:{code:string,message:string}}` |
| `radio.operation` | `{engine_generation:u64,operation_id:string?,outcome:OperatorOutcome}` |
| `radio.event` | `{engine_generation:u64,payload:ServerFrame}` |

Keep unknown additive event names without crashing; refetch appropriate
state if needed. If sequence continuity is lost, close/reconnect for a fresh
snapshot. There is no replay/resnapshot RPC for the ephemeral event stream.
Durable history uses separate database cursors. Use them after every
reconnect, even when no event gap was observed.

The asynchronous radio rejection has no `lease` field. Correlate its command
ID and generation with the pending command and that command's captured lease;
do not attach it to a new lease.

For example (the code is illustrative; handle it as an extensible string):

<!-- host:radio-error -->
```json
{"type":"event","sequence":1,"event":"radio.response","payload":{"command_id":"command-uuid","engine_generation":1,"error":{"code":"command_rejected","message":"engine rejected command or outcome is unknown"}}}
```

`radio.event.payload` is an object tagged with its own `"type"`, normally
`"event"` with a nested externally tagged `TelemetryEvent`. Its inner
`session`/`sequence` belong to the child radio observer; **do not** use them
for outer request ownership or host event gap detection.
The host caches nested radio snapshots into status rather than publishing
each one through `radio.event`. The generated `ServerFrame` catalog includes
old nested welcome/response/error variants for decoding completeness; clients
must not use them as a second outer connection protocol.

## 6. Radio lease, commands, speech, and PTT

| Operation | Arguments | Result |
| --- | --- | --- |
| `radio.acquire` | `{}` | `{lease:u64,engine_generation:u64}` |
| `radio.release` | `{}` | `{released:true}`; only current owner |
| `radio.command` | `{engine_generation:u64,lease:u64,payload:ControlCommand}` | `{command_id:string,state:"queued",engine_generation:u64,lease:u64}` |

`radio.acquire` needs controller authorization and a ready radio. Another
owner yields `busy`. Repeating it as current owner returns the existing
lease. A fresh radio generation needs a fresh lease. Release/revocation/
disconnect/heartbeat failure clears transmit intent; no automatic PTT resume.
Observe `controller.revoked` immediately, stop producing uplink speech,
cancel local held-button state, and require a new deliberate PTT press.

<!-- host:command -->
```json
{"type":"request","session":"session-uuid","id":"3","op":"radio.command","args":{"engine_generation":1,"lease":1,"payload":{"Management":{"GetState":{"handle":0}}}}}
```

The returned UUID `command_id` is the correlation key for `radio.response`;
the host replaces inner SAP handles. Never correlate by the supplied handle
or assume queued/local ACK means the network completed a request.
Use later TNMM/TNCC events and current call snapshots for actual outcomes.
Only one receive loop should order the outer event stream; send PCM/vocoder
work to a separate bounded audio path.

Uplink speech has no RPC ID or positive per-frame acknowledgement:

`{type:"speech",session:string,engine_generation:u64,lease:u64,
payload:{MsUplinkSpeech:{call_identifier:u16,frame_bits:274,data:[u8;274]}}}`.

Every `data` element is exactly 0 or 1. This is **274 unpacked bits** (two
137-bit ACELP frames), not 35 packed bytes, Base64, PCM, or encoded audio.
The external app supplies the vocoder. The radio sends speech only for a
valid call with the appropriate floor/grant; a lease alone is not a grant.

Downlink speech is
`{type:"speech",engine_generation:u64,lease:u64,payload:ServerFrame}`.
The nested frame has `type:"speech",session:string,payload:TelemetryEvent`;
the event is `MsSpeechFrame` with `call_identifier`, `timeslot`, `sequence`,
nullable `transmitting_party_ssi`, `frame_bits`, `bad_frame`, and unpacked
`data`. The per-call speech sequence is not the host event sequence.
When `bad_frame:true`, apply loss concealment/muting rather than treating the
bits as good speech.

Keep bounded jitter queues. Host-local speech queues hold two frames and
drop frames older than 120 ms using an OS clock. These are local queue rules,
not end-to-end/RF latency guarantees. Never replay old speech. Reliable PTT/
floor-request/release signaling uses `TnccTx` on `radio.command`, not the lossy
speech lane. To end/leave a call use `TnccRelease`, not an invented PTT RPC.
Exact variants, fields, grants, restrictions, and examples are in
[MMI_RADIO](MMI_RADIO.md).

## 7. Recommended Android workflows

1. Discover or enter a manual endpoint. Confirm configured trust and TLS.
   Connect, send hello, retain granted roles, then process welcome/snapshot.
2. Load host/bootstrap state. For a controller, acquire only after ready.
   Build UI from current calls and observed state, not a restored call/PTT.
3. Place/answer calls using the exact TNCC payloads in the radio appendix.
   Track the queued command, local ACK, and separate network/call events.
   Treat absent optional caller/floor details as unknown.
4. On PTT press, send the appropriate `TnccTx` request; send speech only after
   the valid call/floor state permits it. On release/revocation send the
   documented release intent when still authorized, clear the local state,
   and never resume after reconnect without another press.
5. Synchronize messages/calls with `history.sync`, stable page boundaries,
   and `history.changes`. Store typed row IDs/versions, not inner radio call
   IDs as permanent history keys.
6. Submit supported SDS through `messages.submit`, keeping the submission
   key until reconciled. Show local admission/unknown separately from
   delivery/read, which this backend cannot currently prove.
7. Edit radio programming locally. Validate, stage against the saved
   revision, commit that same stage/base, and Apply the returned exact
   version only when requested. A save is distinct from a radio restart.
8. Edit contacts separately with their book scope and row versions. A
   contact edit must not cause config.stage/commit/apply.

On disconnect: stop microphone output/PTT immediately, reject uncertain
pending requests locally, reconnect with a new session and fresh request
counter, resnapshot, reacquire deliberately, and synchronize durable data.
Do not replay calls, PTT, speech, scans/camps, or uncertain sends. Resolve
lost-save acknowledgement with reads and the relevant saved version rather
than blindly rerunning the whole workflow.

## 8. Limits and implementation checks

The host supports 16 sessions, a 32-entry shared management queue, eight
pending requests per session, and a 1 MiB JSON message limit. HTTP and hello
deadlines are two seconds. It pings every five seconds and expects the same
ping payload in a pong within 15 seconds. Use WebSocket-library pong support;
an unrelated application message is not a heartbeat acknowledgement.
Slow reliable consumers can be disconnected rather than losing important
events silently. No unbounded client queues.

`GET /health` checks listener liveness only; it is not authenticated radio
status and must not enable TX. Readiness, saved/active versions, storage
faults, and call guards remain separate.

The type catalog's format is `magentastation-serde-types`, format version 1.
It is a language-neutral **serialization catalog**, not a hand-written JSON
Schema or a validation/security policy. Each named type specifies object/
enum shape, variant tagging, field types, request omission/default rules,
and output omission rules. `ref` names point to its `types`; `nullable`,
`array`, `tuple`, and `object_values` have their literal meanings. Numeric
map keys are JSON strings. Generic `Page<T>` substitutes its record type.
Dynamic host result shapes are explicitly defined in these guides.

`mmi-examples.json` contains actual serialized examples. Keys starting
`syntax_only_` cover every command/response/event/nested-frame variant,
including rejected/unimplemented variants: they demonstrate encoding, not
permission to execute. The other keys are practical payload/default
examples. `unpacked_speech` deliberately contains all 274 numeric elements.

The development-only test reads actual Serde declarations, fails on unknown
serialization rules/unresolved references, compares generated artifacts,
and deserializes/reserializes example payloads with the actual types.
It adds no runtime reflection or serialization dependency to the radio.
Run `cargo test -p magentastation --test mmi_contract`. To intentionally
refresh artifacts after a reviewed wire change, set `UPDATE_MMI_CONTRACT=1`
for that command and review the diff. Do not update goldens to hide a
breaking client change.

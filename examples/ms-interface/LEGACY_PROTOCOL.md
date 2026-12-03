# Legacy MS external interfaces

This documents the radio-TOML compatibility runtime, including
`magentastation-ms-v1` and the older outbound endpoints. The persistent host
uses the [current host interface](README.md) instead.

The application payload schema is **`bluestation-ms-interface-6`**.
The unified session protocol is **`magentastation-ms-v1`**, version **1**.
These are independent versions: the existing SAP payload catalog is reused
inside a new, explicitly implementation-defined session envelope.

## Connection direction and encoding

**The MS listens; the MMI/reference application connects outbound.**
Default URL: **`ws://127.0.0.1:9100/ms`**, with
`Sec-WebSocket-Protocol: magentastation-ms-v1`. All application messages are
UTF-8 JSON **text** frames, not binary frames or bitcode. Payload enums retain
the externally tagged form `{"Variant": {...}}`; management adds `Management`.
Unknown envelope fields, malformed variants, wrong sessions, invalid speech,
binary frames and invalid/reused command IDs terminate the session.

The listener is loopback-only. No native WSS/non-loopback mode is claimed.
For remote access use a configured token plus an authenticated encrypted
tunnel/TLS terminator to loopback. Native clients omit `Origin`; browser origins
must exactly match `[interface] allowed_origins`, which defaults to empty.
Optional token authentication is performed in the first application frame,
before registering ownership or dispatching anything. Never put tokens in URLs
or logs. See [legacy configuration](../../docs/LEGACY_MS_CONFIG.md#unified-ms-interface).

Only explicit `[interface] mode = "Legacy"` retains the old outbound
`[command]`/`[telemetry]` endpoints, `bluestation-control-v1` /
`bluestation-telemetry-v1` and binary-frame JSON. It does **not** provide this
session contract. Mixing old endpoints with Server mode is a startup error.
Old MMI builds require that compatibility mode until migrated.

## Read-only reference client

Start the MS, then the actual outbound client:

```sh
cargo run -p magentastation -- example_config/config-offline.toml
```

In another terminal:

```sh
python -m pip install "websockets>=15"
python examples/ms-interface/legacy-client.py --once
```

Omit `--once` to print events and reconnect after disconnect. Change `--url`
when the configured port/tunnel differs. Set `MS_INTERFACE_TOKEN` in the
environment if authentication is configured. The client negotiates the schema,
installs the snapshot, and reads version/state/redacted config. It never writes
config, starts a radio procedure or generates speech, and never replays writes.
The [Slint MMI](https://github.com/misadeks/tetra-bluestation-mmi) owns audio and
vocoding, but its migration is a separate task, not completed by this repository.

The offline backend instantiates no PHY and produces no TDMA ticks. Requests
requiring MM protocol time remain deferred only within their owning session.
Offline CMCE requests are rejected as unsynchronized. This is not a radio simulator.

## Session bootstrap and wire envelopes (non-standard)

The client sends `hello` immediately after the HTTP upgrade. The token can be
omitted/null when none is configured:

```json
{"type":"hello","version":1,"schema":"bluestation-ms-interface-6","token":null}
```

Successful authentication/schema negotiation reserves the single controller:

```json
{"type":"welcome","version":1,"schema":"bluestation-ms-interface-6","session":"00000000-0000-4000-8000-000000000001","max_message_bytes":1048576,"heartbeat_seconds":5,"timeout_seconds":15,"speech_max_age_ms":120}
```

The **next application frame is a snapshot**, constructed on the radio router
thread at a shared boundary after all earlier SAP work has been drained:

```json
{"type":"snapshot","session":"00000000-0000-4000-8000-000000000001","sequence":0,"state":{"registration_state":"Idle","service_status":"OutOfService","own_issi":1000001,"home_mcc":901,"home_mnc":9999,"serving_la":0,"rssi_dbfs":null,"colour_code":0,"attached_groups":[],"active_scanlists":[],"restart_required":false,"selection_mode_manual":false},"calls":[],"pending_originations":0}
```

`state` has the existing `MsRuntimeState` schema. `calls` is sorted by
`call_identifier`. Each item carries `call_identifier`, `state` (`Idle`,
`MoCallSetup`, `MtCallSetup`, `CallActive`, `Wait`, `Restore`, `Disconnect`,
`Release`), `kind` (`Individual`, `Group`, `AcknowledgedGroup`, `Broadcast`),
nullable `basic_service` (existing TNCC basic-service schema), nullable
`called_party_ssi`, `calling_party_ssi` and `current_speaker_ssi`, `floor` (`None`, `GrantedSelf`,
`RequestQueued`, `GrantedOther`, `Waiting`, `Interrupted`),
`transmission_request_allowed`, `pending_tx_request`, `receive_active`,
`transmit_active` and `duplex`. Known called identities are retained by the
application adapter across reconnect, including call-ID reassignment; `null`
means unknown, never an invented party identity. `pending_originations` is a
count, not a claim that those attempts have completed.

Do not issue commands until the snapshot is received. Replace local call,
floor and registration state atomically; discard events with a sequence at or
below its boundary. Subsequent critical `event` frames have consecutively
increasing `sequence` values. Speech is a separate lossy stream, ordered by
its existing per-call payload counter. The event counter resets on process
restart; it is not a durable event log or a resume token.

Commands carry the negotiated session and strictly increasing, nonzero `u32`
IDs; the nested command's `handle` **must equal `id`**. IDs are shared across
command and uplink-speech envelopes. Gaps are allowed; reuse is not.

```json
{"type":"command","session":"00000000-0000-4000-8000-000000000001","id":1,"payload":{"Management":{"GetState":{"handle":1}}}}
```

A correlated response preserves the existing response body:

```json
{"type":"response","session":"00000000-0000-4000-8000-000000000001","id":2,"payload":{"TnccAck":{"handle":2,"accepted":false,"detail":"radio not synchronized"}}}
```

For an existing call, an explicit PTT-down floor request is:

```json
{"type":"command","session":"00000000-0000-4000-8000-000000000001","id":2,"payload":{"TnccTx":{"handle":2,"call_identifier":7,"request":{"access_priority":null,"encryption_flag":"ClearEndToEndTransmission","traffic_stealing":null,"transmission_condition":"RequestToTransmit","tx_demand_priority":"LowPriority"}}}}
```

On PTT-up send the next ID/handle and `transmission_condition="TransmissionCeased"`.
An accepted `TnccAck` is not a floor grant; wait for TNCC-TX signaling.

Incremental signaling/event payloads are unchanged:

```json
{"type":"event","session":"00000000-0000-4000-8000-000000000001","sequence":1,"payload":{"MsRegistration":{"issi":1000001}}}
```

Uplink speech uses `{"type":"speech","session":<session>,"id":<next id>,
"payload":{"MsUplinkSpeech":{...}}}` and has no response. Exactly 274 one-bit
bytes (`0` or `1`), `frame_bits=274` and a call ID are required. Downlink speech
uses `{"type":"speech","session":<session>,"payload":{"MsSpeechFrame":{...}}}`;
the existing `sequence`, BFI, timeslot and talker fields remain in its body.
No PCM, vocoder or audio-device control crosses this interface.

For example, construct a complete uplink speech envelope in Python as
`{"type": "speech", "session": session, "id": next_id, "payload":
{"MsUplinkSpeech": {"call_identifier": 7, "frame_bits": 274, "data": [0] * 274}}}`
and serialize it with `json.dumps`; substitute actual vocoder bits, and send
only while that call has the current session's granted TX permission.

### Ownership, failure and reconnect

There is exactly one controller, no observer role. A second authenticated
client gets `{"type":"error","code":"controller_busy"}` and closes, without
disturbing the owner. Failed hello/version/schema/token validation gets
`handshake_rejected`; a non-hello first frame gets `hello_required`.
An unavailable snapshot request queue gets `bootstrap_failed`. HTTP
path/subprotocol/Origin failures return 403 before upgrade. These error codes
and all session/snapshot/speech wrappers are application-defined, not ETSI SAPs.
Malformed active-session traffic, heartbeat expiry, queue overflow or transport
failure closes the connection; no response or close frame is guaranteed on a
broken or slow socket. Treat any unexpected close as state invalidation.

On disconnect/heartbeat loss, ownership is revoked before a successor can
issue commands. Session identity travels through the **actual entity queues**
and MM's deferred queue: stale work is checked again at execution and cannot
run after reconnect. Responses from an old session are discarded. The router
clears queued controller audio/pending originations and ceases active/pending
TX/floor activity, but does not deregister the MS or clear receive-only calls.
A late radio grant from an old controller cannot restore TX authority.
**After each bootstrap send a fresh `TnccTx` RequestToTransmit for the call;
`TnccSetup.request_to_transmit_send_data` alone does not grant session TX
authority.** Wait for the floor grant before sending speech.

Reconnect with a new hello, install the new snapshot and use new IDs starting
at 1. Never replay a previous command, PTT state, speech buffer or response.
A write/SDS that lost its response can have an **unknown outcome**; consult
current state/operator intent rather than retrying blindly. Snapshots restore
current state, not missed SDS/message history. No durable message store or
exactly-once air-interface delivery is promised.

### Bounds and scheduling

| Resource | Bound / policy |
| --- | --- |
| HTTP + hello + active peers | At most 8 total; incomplete HTTP/hello expires after 2 seconds |
| Snapshot bootstrap | 2-second deadline; no ownership before authenticated hello |
| WebSocket frame/message | 1 MiB maximum; no compression negotiation |
| Per-entity command/response queue | 64 / 128; queue-full commands get correlated negative admission; response overflow invalidates session |
| MM unsynchronized deferrals | 64, session-owned; no replay after revocation |
| Entity telemetry + gateway event queue | 256 each; critical overflow invalidates session, never silently continues with a state gap |
| Gateway downlink speech | 2 frames; best-effort drop on full, discard at age 120 ms |
| Uplink speech | Entity queue frames expire at 120 ms; audio source holds 4 frames and expires old data |
| Socket writes | Nonblocking, at most 2 MiB tungstenite write buffer; 250 ms without flush progress disconnects |
| Parser work | Absolute 2 ms read-work budget per peer poll, including unfinished/empty fragmented messages |
| Heartbeat | Ping after 5 s idle; one challenge remains outstanding until matched or its 15 s deadline; other traffic does not renew liveness |
| Shutdown | Final replies drained/flushed while entities close, at most 2 s; flush failures are reported |

Fixed service budgets interleave ingress, responses, critical events and speech;
socket I/O never runs in RF/protocol scheduling. RSSI is coalesced in the
existing latest-value runtime state and read with `GetState`, not queued as an
unbounded measurement history. These are queue/frame bounds, not a claim of a
single exact whole-process heap limit. A slow browser must reconnect/resnapshot:
the browser WebSocket API itself has no backpressure.

A matching Pong delayed beyond the 5-second interval remains valid until its
own 15-second challenge deadline. Challenges are not rotated underneath it.
With a half-open connection, detection can therefore take up to 5 + 15 seconds
from the last acknowledged heartbeat.

## Why WebSockets and JSON

WebSockets give a widely available native/browser full-duplex channel and
Ping/Pong framing. The existing signaling rate/catalog and Python reference
client do not justify adding REST, QUIC or an HTTP gateway. gRPC-Web's standard
deployment requires generated messages/stubs and a gateway/proxy; its documented
support is unary/server streaming rather than this client/bidirectional stream.
Transport and serialization are independent: protobuf could run over WebSockets
later without replacing WebSockets.

Measured locally with `cargo test -p tetra-entities --lib
ms_interface::tests::representative_payload_sizes -- --nocapture`, compact serde
JSON and the **existing bitcode codec** (not protobuf), with a 36-character
session UUID, small IDs and alternating 274-bit speech:

| Representative payload | JSON body bytes | Bitcode body bytes | Complete JSON envelope bytes |
| --- | ---: | ---: | ---: |
| Management GetState | 40 | 4 | 125 |
| TNMM Status (all options null; dormant procedure) | 103 | 6 | 188 |
| Uplink TCH/S speech | 614 | 45 | 698 |
| Idle management State response | 303 | 23 | 389 |

These are measured serialization sizes, excluding WebSocket/TCP/TLS headers,
not CPU, latency, throughput or protobuf benchmarks. Packed 274-bit data needs
35 bytes by arithmetic; protobuf `bytes` could carry that compactly, but would
also require a defined packed representation and a maintained schema/generated
client migration. A binary format is clearly smaller; no measured bottleneck
currently justifies converting the entire SAP catalog. Keep JSON signaling and
reusable speech shapes in v1; revisit a separately versioned packed speech lane
first if actual target measurements warrant it. Protobuf evolution still needs
stable/reserved field numbers; it does not replace envelope validation, ownership,
backpressure or schema negotiation.

Sources: [MDN WebSocket](https://developer.mozilla.org/en-US/docs/Web/API/WebSocket),
[gRPC-Web basics](https://grpc.io/docs/platforms/web/basics/),
[gRPC-Web supported calls](https://github.com/grpc/grpc-web),
[protobuf encoding](https://protobuf.dev/programming-guides/encoding/),
[protobuf schema evolution](https://protobuf.dev/programming-guides/proto3/).

## Plane B: non-standard management/provisioning

These are implementation-defined, not standardized TETRA PEI commands.
The authoritative payload definitions are
[`management/mod.rs`](../../crates/tetra-entities/src/management/mod.rs).

| Command | Payload | Response / behavior |
| --- | --- | --- |
| `GetInterfaceVersion` | `{handle}` | `InterfaceVersion {handle, version}` |
| `GetState` | `{handle}` | `State {handle, state}` |
| `GetConfig` | `{handle}` | `Config {handle, toml}` with redacted secrets |
| `SetConfig` | `{handle, toml}` | Validates and persists; `Ack` |
| `ApplyConfig` | `{handle}` | If a structural edit is pending: detach drain and exit 75 for supervisor restart; otherwise an acknowledgement without restart |
| `ActivateScanlist` | `{handle, name, active}` | Reconciles desired group affiliation |
| `SetCellSelectionMode` | `{handle, manual}` | Automatic/manual selection; rejects unsafe call-time changes |
| `StartCellScan`, `StopCellScan` | `{handle}` | Receive-only carrier survey; emits results/completion |
| `CampOnCell` | `{handle, carrier_hz, register}` | Operator-selected camp, optionally forced registration |

`Ack` carries `{handle, accepted, restart_required, message}`. `Error` carries
`{handle, message}`. Live state contains registration/service status, own ISSI,
home MCC/MNC, serving LA, optional RSSI, colour code, attached groups, active
scanlists, pending-restart state and manual-selection state.

Payload-body examples (wrap in session envelopes above; do not send bare bodies):

```json
{"Management":{"GetInterfaceVersion":{"handle":1}}}
```

```json
{"Management":{"InterfaceVersion":{"handle":1,"version":"bluestation-ms-interface-6"}}}
```

**Hybrid apply:** changes confined to the operational codeplug apply live.
Structural changes (radio, network identity, ISSI, endpoints, duplex settings)
are staged and require `ApplyConfig`; a supervisor reloads the same TOML after
exit 75. Examples are
[`magentastation.service`](../../example_config/magentastation.service) and
[`magentastation-supervisor.sh`](../../example_config/magentastation-supervisor.sh).
`GetConfig` replaces interface tokens/endpoint passwords with `"********"`; posting an unchanged
sentinel preserves the corresponding active secret. Disk TOML still stores the
real password. The radio must have write access to its startup TOML; write-back
normalizes formatting/comments. See [legacy persistence](../../docs/LEGACY_MS_CONFIG.md#saving-and-applying-changes).

Shutdown joins the control worker after its final responses are flushed.
Connection/handshake and writes have bounded timeouts; an undeliverable response
is reported as a shutdown delivery failure, not silently treated as delivered.

These management calls work without synchronization. MM radio requests wait for
real ticks within their session; unsynchronized CMCE requests are rejected.

## Plane A: TNMM / TNCC / TNSDS

These application payloads model a subset of ETSI TS 100 392-2 SAP primitives;
the WebSocket wrapper, correlation `handle` and call selector are local details.
See the [ETSI SAP inventory and coverage matrix](../../docs/MS_USER_SAP.md).
Legacy `TnsdsSendMessage` / `TnsdsSendReport` / `TnsdsReportIndication` names
adapt TLSDS-TRANSFER / TLSDS-REPORT (clause 29.2.2). They are **not**
TNSDS-REPORT: that indication-only primitive reports local transfer result +
handle (Table 13.2) and is not exposed here. The standard TNSDS-CANCEL request
(clause 13.3.2.4) cancels before first transmission; current `TnsdsCancel` only
clears SDS-TL tracking and does not implement that bearer-cancellation contract.
These aliases/subsets do not claim verbatim full parameter tables.

| Family | Inbound control variants | Outbound telemetry |
| --- | --- | --- |
| TNMM, clause 15.3 | `TnmmRegistration`, `TnmmDeregistration`, `TnmmAttachDetachGroupIdentity`, `TnmmStatus`, `TnmmEnergySaving` | Registration, service, group identity, report, status and energy indications/confirms |
| TNCC, clause 11.3.3 | `TnccSetup`, `TnccSetupResponse`, `TnccComplete`, `TnccTx`, `TnccDtmf`, `TnccRelease` | Setup, proceed, alert, complete, floor/Tx, notify, DTMF and release indications/confirms |
| TNSDS, clause 13.3 | `TnsdsUnitdata`, `TnsdsStatus`, `TnsdsSendMessage`, `TnsdsSendReport`, `TnsdsCancel` | Unitdata, status, message and delivery/read-report indications |

`TnmmAck`, `TnccAck` and `TnsdsAck` report **acceptance for processing**, not
on-air success. Their `{handle, accepted, detail}` is distinct from the eventual
asynchronous protocol outcome. Status/energy procedures that are not implemented
remain explicitly dormant/rejected; a schema entry is not a support claim.

Exact payload types:
[control commands](../../crates/tetra-entities/src/net_control/commands.rs),
[telemetry](../../crates/tetra-entities/src/net_telemetry/events.rs),
[TNMM](../../crates/tetra-entities/src/tnmm/mod.rs),
[TNCC](../../crates/tetra-saps/src/tncc/mod.rs),
[TNSDS](../../crates/tetra-saps/src/tnsds/mod.rs).
Use these definitions rather than guessing omitted optional fields.

For example, after registration an application can switch to one talkgroup:

```json
{"TnmmAttachDetachGroupIdentity":{"handle":31,"request":{"group_identity_attach_detach_mode":"DetachTheCurrentlyActiveGroupIdentities","group_identity_request":[{"gtsi":101,"group_identity_attach_detach_type_identifier":"Attachment","class_of_usage":"ClassOfUsage1","group_identity_detachment_request":null}],"group_identity_report":null}}}
```

The control reply is `TnmmAck`; the result arrives as
`TnmmAttachDetachGroupIdentityConfirm` on telemetry. A bare GSSI is accepted
in the low 24 bits of `gtsi`; a full GTSI also contains the network identity.
`Amendment` changes only the listed identities, whereas
`DetachTheCurrentlyActiveGroupIdentities` replaces the affiliation set.

## Speech and survey streams

`MsSpeechFrame` emits decoded downlink type-1 bits:
`{call_identifier, timeslot, sequence, transmitting_party_ssi, frame_bits,
bad_frame, data}`. TCH/S is 274 bits (two 137-bit ACELP frames), **one bit per
byte**, not packed PCM. The application owns the vocoder and bad-frame concealment.
`MsUplinkSpeech {call_identifier, frame_bits, data}` supplies the corresponding
uplink bits; the stack gates them by call/floor state. It is fire-and-forget,
not a per-frame acknowledged control procedure.

To transmit, establish the call if necessary, send a fresh session TNCC floor
request, wait for its grant, and send speech only while permission is active.
Release the floor on PTT-up. A transport acceptance acknowledgement
is not a floor grant. The radio handles timing and burst scheduling; the
application handles 8 kHz PCM capture, 60 ms codec blocks and playback.

`MsScanResult` carries carrier, MCC/MNC, optional LA/colour/RSSI/registration
requirement and late-entry support. `MsScanComplete {found, scanned}` terminates
a survey. Radio access and decoded measurements require an actual PHY.

Legacy external enum slots remain codec-compatible even where the MS does not
implement their old use. See [capabilities and limits](../../docs/MS_MODE.md#capabilities-and-limits).

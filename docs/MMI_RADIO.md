# Radio payload contract for MMI clients

This appendix defines the JSON fields an Android client needs to control calls
and read radio state. It defines the radio payloads completely, including
payloads that exist in the shared catalog but are not available through the
public host. A declared field or enum value does not mean its radio procedure
is implemented.

Use [`MMI_PROTOCOL.md`](MMI_PROTOCOL.md) for the `magentastation-host-v1`
connection, authentication, controller lease, host requests, durable messages,
configuration and operator settings. This document does not define another
connection protocol, an ETSI air-interface encoding, or Android application
architecture.

[`MMI_FIELDS.md`](MMI_FIELDS.md) is the generated field/tagging catalog.
This appendix adds field meanings, implemented behavior and literal examples.

## 1. Where these payloads belong

- `radio.command` takes a `ControlCommand` in its `payload`, alongside the
  current `engine_generation` and `lease`. Its queued result is not radio success.
- A host event named `radio.event` has
  `payload: {engine_generation, payload: ServerFrame}`. That inner
  `ServerFrame` is the legacy-named **radio content**, not a second connection
  handshake. Never send the old module's `ClientFrame` to the host listener.
- `radio.response` is separate. Its successful result content contains
  `command_id`, `engine_generation`, `lease`, and `payload: ControlResponse`.
  Rejections use the host error shape defined in the main protocol, not a
  fabricated `ControlResponse`.
- Speech uses the host's separate speech lane. Its uplink payload is
  `ControlCommand.MsUplinkSpeech`; its downlink payload is a `ServerFrame`
  whose `type` is `"speech"`.
- Engine snapshots are used by host status. Do not expect every nested
  `"snapshot"` to be broadcast as a `radio.event`.

The host allocates internal SAP handles. Correlate a radio command by the
host's `command_id`, generation and lease, not by the supplied `handle`.
The nested radio `session`, numeric `id`, and `sequence` do **not** identify
the outer host session, outer request ID, or durable-history cursor. In
particular, a nested session can be `"host"`. A `call_identifier` selects a
live call in the current engine; it is not a permanent history ID and must
not be reused after a restart without fresh state.

### Reading the tables

These are JSON types, not instructions to import Rust types:

| Notation | JSON value |
| --- | --- |
| `bool` | `true` or `false` |
| `string` | JSON string |
| `u8` | Integer 0..255 |
| `u16` | Integer 0..65535 |
| `u32` | Integer 0..4294967295 |
| `u64` | Integer 0..18446744073709551615 |
| `usize` | Nonnegative integer bounded by the engine's pointer width; counts and sizes, not an identity |
| `f32` | Finite JSON number represented with single-precision accuracy |
| `T[]` | JSON array whose elements have the listed type |
| `T?` | `T` or `null`; may also be omitted when decoding a request |
| A named type | Object or enum completely defined below |

All fields without `?` are required, even when their value is `false`, `0`,
an empty array or an empty object. There are no implicit scalar defaults in
these payload definitions. Optional fields serialize as `null` when absent;
they are not skipped. Missing optional input fields decode as absent.
A conditional field can therefore be nullable in JSON yet necessary for a
particular operation. Do not replace missing information with a guessed zero.

`Box` and `Vec` add no JSON object wrapper: boxed values are ordinary values,
and vectors are arrays. Byte arrays are arrays of numbers, never Base64 strings.
Use an Android JSON representation that preserves unsigned integers. In
particular, do not round a `u64` through a floating-point number or assume it
always fits a signed 64-bit integer.

Except for `ServerFrame`, enums here use **external tags** with exact,
case-sensitive Rust variant spellings:

- Unit value: `"SimplexOperation"`, not `0` or `{"SimplexOperation":{}}`.
- Object payload: `{"TnccTx":{"handle":4,"call_identifier":7,"request":{...}}}`.
- Single value: `{"Type1":42}`.
- Tuple: `{"Type4":[16,[18,52]]}`.

The ellipsis above is notation, not valid example JSON. Literal examples in
section 11 contain no ellipses. `ControlCommand` and `ManagementCommand`
reject unknown variant fields. Do not rely on every nested struct doing so:
send only documented fields and allow for future response/event extensions.

### Representation limits versus radio limits

An integer's JSON storage width is not its operational range. SSI fields use
`u32`, but outgoing call/SDS destinations are 24-bit values, **1..16777215**.
MCC, MNC and location-area fields use `u16`; their radio fields are narrower
(MCC 10 bits, MNC 14 bits, location area 14 bits). Do not use the wider JSON
range as permission to configure an invalid network. GTSI uses `u64` but
represents a 48-bit identity: `(MNI << 24) | GSSI`, where
`MNI = (MCC << 14) | MNC`.
Call identifiers use `u16` in JSON but the call engine accepts only the 14-bit
range 0..16383; select an existing reported call rather than allocating one.
The one exception is `call_identifier:0` for an explicit TNCC release of the
single outgoing setup before the network has assigned its call identifier.

SDS Type-4 data is **packed**, most-significant bit first within each byte;
the separate bit count says how much of the final byte is meaningful. The
bearer limit is 2047 bits, not the `u16` maximum. An SDS-TL message body's
limit in this implementation is 2023 bits because its header also occupies
the Type-4 bearer. Speech is different: see section 10.

### Outgoing call setup

The MS admits one outgoing setup without a network call identifier at a time
(TS 100 392-2 V3.10.1, clause 14.2.5). Further setup requests are rejected, not
queued or automatically replayed. D-CALL PROCEEDING, D-ALERT or D-CONNECT
assigns the identifier and releases that initial-setup slot.

T303 starts with U-SETUP and runs for 60 seconds. A correlated lower-layer
transfer failure retires the setup immediately and emits TNCC-RELEASE
indication with dummy identifier 0. If T303 expires, the MS emits the release
indication and sends U-DISCONNECT with identifier 0 and cause `ExpiryOfTimer`.
Disconnection waits at most 10 seconds (T308), then retires locally and emits
TNCC-RELEASE confirm. Late replies cannot create a call when no setup is pending
or when that setup is already clearing.

After a real call identifier is assigned, local disconnection also starts
T308. A network release, correlated disconnect-transfer failure or T308 expiry
clears that call and emits TNCC-RELEASE confirm. Other calls remain intact.
Setup/call timer expiry emits TNCC-RELEASE indication before the later
disconnection confirmation. Late setup/floor messages cannot revive a
disconnecting call. Network D-DISCONNECT is answered with U-RELEASE and retires
the call immediately. Leaving a group without disconnecting it retires locally
without sending disconnection signaling; temporary leave/rejoin is rejected.
These confirmations describe local cleanup, not proof that the peer received
the disconnect.

An explicit TNCC release can use identifier 0 while the setup is pending.
Lost radio access and controller cleanup also retire unidentified setup state.
Cancellation stops queued work/retries; it is not proof that an already
offered radio frame was never transmitted. Physical ownership remains retained
until its outcome is known. Neither a local setup acknowledgement nor
D-CALL PROCEEDING grants the right to transmit speech.

## 2. Nested `ServerFrame`, snapshots and live state

`ServerFrame` alone uses an internal tag named `type`, with these lower-case
values. Each row lists **all fields other than `type`**.

| `type` | Fields | Meaning |
| --- | --- | --- |
| `"welcome"` | `version: u16`, `schema: string`, `session: string`, `max_message_bytes: usize`, `heartbeat_seconds: u64`, `timeout_seconds: u64`, `speech_max_age_ms: u64` | Legacy module welcome shape. Not the host handshake or host limits. |
| `"snapshot"` | `session: string`, `sequence: u64`, `state: MsRuntimeState`, `calls: CallSnapshot[]`, `pending_originations: usize` | Radio state at the inner event boundary. Pending originations may not yet have a call identifier. |
| `"response"` | `session: string`, `id: u32`, `payload: ControlResponse` | Legacy module response shape. Public host command outcomes arrive separately as `radio.response`. |
| `"event"` | `session: string`, `sequence: u64`, `payload: TelemetryEvent` | Radio signalling/state event. Sequence belongs to the engine boundary, not the host request stream. |
| `"speech"` | `session: string`, `payload: TelemetryEvent` | Downlink voice; payload is `MsSpeechFrame`, which has its own per-call sequence. |
| `"error"` | `code: string` | Legacy module error shape, not the host error catalog. |

The inner snapshot sequence covers earlier inner signalling events.
It is not a promise of lossless speech, a reconnect replay API, or a cursor
for stored messages. Take fresh host/radio state after engine replacement.

### `CallSnapshot`

| Field | Type | Meaning |
| --- | --- | --- |
| `call_identifier` | `u16` | Current live call selector. |
| `state` | `CallState` | State listed below. |
| `kind` | `CallKind` | Individual, group, acknowledged group or broadcast. |
| `basic_service` | `TnccBasicServiceInformation?` | Known service, or `null` when not representable/known. |
| `called_party_ssi` | `u32?` | Destination known to the adapter. |
| `calling_party_ssi` | `u32?` | Originator known to the adapter. |
| `current_speaker_ssi` | `u32?` | Current speaker when known; not necessarily the originator. |
| `floor` | `Floor` | Transmit-grant state listed below. |
| `transmission_request_allowed` | `bool` | Whether the call permits a floor request. |
| `pending_tx_request` | `bool` | A floor request is pending. |
| `receive_active` | `bool` | Call currently accepts downlink traffic. |
| `transmit_active` | `bool` | Call currently accepts uplink traffic, including the host transmit-intent gate. |
| `duplex` | `bool` | `false` simplex, `true` duplex. Not a floor grant. |

| Enum | Exact JSON strings and meanings |
| --- | --- |
| `CallState` | `"Idle"` not active; `"MoCallSetup"` outgoing setup; `"MtCallSetup"` incoming setup; `"CallActive"` active call; `"Wait"` waiting; `"Restore"` restoration; `"Disconnect"` disconnecting; `"Release"` releasing |
| `CallKind` | `"Individual"`, `"Group"`, `"AcknowledgedGroup"`, `"Broadcast"` |
| `Floor` | `"None"` no grant; `"GrantedSelf"` own grant; `"RequestQueued"` queued request; `"GrantedOther"` another speaker's grant; `"Waiting"` waiting; `"Interrupted"` interrupted |

`"None"` above is an enum string, not JSON `null`. A successful PTT
acknowledgement is not `"GrantedSelf"`. Honor the actual grant, request
permission and `transmit_active` state before sending audio.

### `MsRuntimeState`

This is a non-standard, live engine view. It is not the authoritative saved
station configuration or the full host status.

| Field | Type | Meaning |
| --- | --- | --- |
| `registration_state` | `RegistrationState` | `"Idle"`, `"Registering"`, `"Registered"`, `"Detaching"`. |
| `service_status` | `ServiceStatus` | Derived service state, including serving-link loss. |
| `own_issi` | `u32` | Own configured ISSI. |
| `home_mcc` | `u16` | Configured home MCC, not the currently received network identity. |
| `home_mnc` | `u16` | Configured home MNC, not the currently received network identity. |
| `serving_la` | `u16` | Cached serving location area; initially configured LA before selection. |
| `rssi_dbfs` | `f32?` | Uncalibrated receive level relative to demodulator full scale; `null` when unavailable. Not dBm. |
| `colour_code` | `u8` | Configured cell colour code in this legacy snapshot; not a new survey measurement. |
| `attached_groups` | `u32[]` | Last network-confirmed GSSIs; empty before initial confirmation. Interpret with current registration/service state, not as proof of continuing coverage. |
| `active_scanlists` | `string[]` | Legacy scanlist names; public operator updates use stable IDs. |
| `restart_required` | `bool` | Engine's legacy staged-change hint; use host saved/running revision state for host configuration. |
| `selection_mode_manual` | `bool` | Manual rather than automatic cell selection. |

## 3. Complete `ControlCommand` catalog

Wrap the fields in the exact variant name, for example
`{"TnmmDeregistration":{"handle":1,"request":{}}}`.
The host restrictions in the last column are part of using this catalog.

| Variant | All fields / nested value | Current public-host use |
| --- | --- | --- |
| `SendSds` | `handle: u32`, `source_ssi: u32`, `dest_ssi: u32`, `dest_is_group: bool`, `len_bits: u16`, `payload: u8[]` | Rejected legacy raw send; packed data. Use durable messages. |
| `CommandA` | `handle: u32`, `parameter: u32` | Rejected placeholder; not a radio capability. |
| `TestCmdB` | `handle: u32`, `source_ssi: u32`, `is_group: bool`, `payload: u8[]` | Rejected test placeholder. |
| `TnmmRegistration` | `handle: u32`, `request: TnmmRegistrationRequest` | Supported identity-checked registration request. |
| `TnmmDeregistration` | `handle: u32`, `request: TnmmDeregistrationRequest` | Supported deregistration request. |
| `TnmmAttachDetachGroupIdentity` | `handle: u32`, `request: TnmmAttachDetachGroupIdentityRequest` | Host rejects raw group changes. Use operator APIs. |
| `TnmmStatus` | `handle: u32`, `request: TnmmStatusRequest` | Shape accepted by routing, but MM returns `accepted:false`: requested features unavailable. |
| `TnmmEnergySaving` | `handle: u32`, `request: TnmmEnergySavingRequest` | MM returns `accepted:false`; energy saving unavailable. |
| `TnccSetup` | `handle: u32`, `request: TnccSetupRequest` | Outgoing setup, subject to current radio state and limits. |
| `TnccSetupResponse` | `handle: u32`, `call_identifier: u16`, `response: TnccSetupResponse` | Incoming setup response; alert or connect according to the incoming call's hook mode. |
| `TnccComplete` | `handle: u32`, `call_identifier: u16`, `request: TnccCompleteRequest` | Complete an incoming on/off-hook answer. |
| `TnccTx` | `handle: u32`, `call_identifier: u16`, `request: TnccTxRequest` | Request or cease transmission; not voice data. |
| `TnccDtmf` | `handle: u32`, `call_identifier: u16`, `request: TnccDtmfRequest` | In-call DTMF, subject to call-state checks. |
| `TnccRelease` | `handle: u32`, `call_identifier: u16`, `request: TnccReleaseRequest` | Disconnect or leave a call. |
| `TnsdsUnitdata` | `handle: u32`, `request: TnsdsUnitdataRequest` | Host rejects raw request; incoming events still exist. |
| `TnsdsStatus` | `handle: u32`, `request: TnsdsStatusRequest` | Host rejects raw request. |
| `TnsdsSendMessage` | `handle: u32`, `request: TnsdsMessageRequest` | Host rejects raw request. Use `messages.submit`. |
| `TnsdsSendReport` | `handle: u32`, `request: TnsdsReportRequest` | Host rejects raw report request. |
| `TnsdsCancel` | `handle: u32`, `request: TnsdsCancelRequest` | Legacy tracking-only helper, not durable cancellation; see the restriction below. |
| `MsUplinkSpeech` | `call_identifier: u16`, `frame_bits: u16`, `data: u8[]` | Separate speech lane only; rejected in `radio.command`; no acknowledgement. |
| `Management` | A `ManagementCommand` enum value, not an additional field named `command` | Non-standard adapter catalog below. |

Use the durable message APIs rather than raw `SendSds`/`Tnsds*` commands.
The current host deny-list explicitly blocks all the raw send/report variants
above but **omits `TnsdsCancel`**. That is not durable message cancellation:
it can only remove an in-memory reference-tracking entry. Clients must use
`messages.cancel`, not rely on this legacy admission gap.

### `ManagementCommand` inside `ControlCommand.Management`

These shapes complete the radio adapter enum. They do not replace the host
management API. For example, the read shape is
`{"Management":{"GetState":{"handle":1}}}`.

| Variant | All fields | Use |
| --- | --- | --- |
| `GetState` | `handle: u32` | Read `MsRuntimeState`. |
| `GetInterfaceVersion` | `handle: u32` | Read radio payload schema string; currently `"bluestation-ms-interface-6"`, not the host subprotocol. |
| `GetConfig` | `handle: u32` | Read canonical, secret-redacted TOML loaded by the engine; not a later saved host revision. |
| `SetConfig` | `handle: u32`, `toml: string` | Host rejects legacy write; use revision-aware configuration APIs. |
| `ApplyConfig` | `handle: u32` | Host rejects legacy apply; use host configuration apply. |
| `ActivateScanlist` | `handle: u32`, `name: string`, `active: bool` | Host rejects legacy name-based mutation; use operator APIs. |
| `SetCellSelectionMode` | `handle: u32`, `manual: bool` | Host rejects legacy mutation; use operator APIs. |
| `StartCellScan` | `handle: u32` | Request receive-only candidate-carrier survey; call/safety checks apply. |
| `StopCellScan` | `handle: u32` | Request survey cancellation. |
| `CampOnCell` | `handle: u32`, `carrier_hz: u32`, `register: bool` | Select carrier in Hz. `true` forces registration; `false` uses normal registration policy, **not** receive-only mode. |

## 4. Complete `ControlResponse` catalog

These use external tags. `accepted:true` in a SAP acknowledgement means
**local admission**, not setup completion, a floor grant, RF transmission,
remote delivery or a durable database commit. Read the later event/state.

| Variant | All fields / nested value |
| --- | --- |
| `CommandAResponse` | `handle: u32`, `result: u32`; legacy placeholder result |
| `SendSdsResponse` | `handle: u32`, `success: bool`; legacy raw-send result, not a host message-delivery contract |
| `TnmmAck` | `handle: u32`, `accepted: bool`, `detail: string?` |
| `TnccAck` | `handle: u32`, `accepted: bool`, `detail: string?` |
| `TnsdsAck` | `handle: u32`, `accepted: bool`, `detail: string?`; not standardized TNSDS-REPORT |
| `Management` | A `ManagementResponse` enum value |

`detail` is human-readable explanation, not a stable machine error enum.
Example: `{"TnccAck":{"handle":42,"accepted":true,"detail":null}}`.

### `ManagementResponse`

For example:
`{"Management":{"InterfaceVersion":{"handle":1,"version":"bluestation-ms-interface-6"}}}`.

| Variant | All fields |
| --- | --- |
| `State` | `handle: u32`, `state: MsRuntimeState` |
| `InterfaceVersion` | `handle: u32`, `version: string` |
| `Config` | `handle: u32`, `toml: string` |
| `Ack` | `handle: u32`, `accepted: bool`, `restart_required: bool`, `message: string` |
| `Error` | `handle: u32`, `message: string` |

## 5. Complete `TelemetryEvent` catalog

Telemetry enums also use external tags. The first table's object fields are
inside its variant, not beside it. The second table's payload is the
indication/confirm object directly, without an extra `indication` property.

| Variant | All object fields |
| --- | --- |
| `MsRegistration` | `issi: u32` |
| `MsDeregistration` | `issi: u32`; also describes deregistration from groups |
| `MsGroupAttach` | `issi: u32`, `gssis: u32[]` |
| `MsGroupDetach` | `issi: u32`, `gssis: u32[]` |
| `TnccAlertIndication` | `call_identifier: u16`, `indication: TnccAlertIndication` |
| `TnccCompleteIndication` | `call_identifier: u16`, `indication: TnccCompleteIndication` |
| `TnccCompleteConfirm` | `call_identifier: u16`, `confirm: TnccCompleteConfirm` |
| `TnccNotifyIndication` | `call_identifier: u16`, `indication: TnccNotifyIndication` |
| `TnccDtmfIndication` | `call_identifier: u16`, `indication: TnccDtmfIndication` |
| `TnccProceedIndication` | `call_identifier: u16`, `indication: TnccProceedIndication` |
| `TnccReleaseIndication` | `call_identifier: u16`, `indication: TnccReleaseIndication` |
| `TnccReleaseConfirm` | `call_identifier: u16`, `confirm: TnccReleaseConfirm` |
| `TnccSetupIndication` | `call_identifier: u16`, `indication: TnccSetupIndication` |
| `TnccSetupConfirm` | `call_identifier: u16`, `confirm: TnccSetupConfirm` |
| `TnccTxIndication` | `call_identifier: u16`, `indication: TnccTxIndication` |
| `TnccTxConfirm` | `call_identifier: u16`, `confirm: TnccTxConfirm` |
| `MsSpeechFrame` | `call_identifier: u16`, `timeslot: u8`, `sequence: u32`, `transmitting_party_ssi: u32?`, `frame_bits: u16`, `bad_frame: bool`, `data: u8[]`; section 10 |
| `MsScanResult` | `carrier_hz: u32`, `mcc: u16`, `mnc: u16`, `location_area: u16?`, `colour_code: u8?`, `rssi_dbfs: f32?`, `registration_required: bool?`, `late_entry_supported: bool` |
| `MsScanComplete` | `found: u32`, `scanned: u32` |

For `MsScanResult`, carrier is downlink Hz. Location area and registration
requirement are unknown if system information was not captured.
`colour_code` is currently always `null` in survey events. RSSI is
uncalibrated dBFS, not dBm. `late_entry_supported` comes from received cell
information. `found` and `scanned` are counts, not carrier IDs.

| Variant | Direct nested payload |
| --- | --- |
| `TnmmRegistrationIndication` | `TnmmRegistrationIndication` |
| `TnmmRegistrationConfirm` | `TnmmRegistrationConfirm` |
| `TnmmAttachDetachGroupIdentityIndication` | `TnmmAttachDetachGroupIdentityIndication` |
| `TnmmAttachDetachGroupIdentityConfirm` | `TnmmAttachDetachGroupIdentityConfirm` |
| `TnmmReportIndication` | `TnmmReportIndication` |
| `TnmmServiceIndication` | `TnmmServiceIndication` |
| `TnmmStatusIndication` | `TnmmStatusIndication` |
| `TnmmStatusConfirm` | `TnmmStatusConfirm` |
| `TnmmEnergySavingIndication` | `TnmmEnergySavingIndication`; dormant |
| `TnmmEnergySavingConfirm` | `TnmmEnergySavingConfirm`; dormant |
| `TnsdsUnitdataIndication` | `TnsdsUnitdataIndication` |
| `TnsdsStatusIndication` | `TnsdsStatusIndication` |
| `TnsdsMessageIndication` | `TnsdsMessageIndication`; legacy-named TLSDS transfer |
| `TnsdsReportIndication` | `TnsdsReportIndication`; legacy-named TLSDS remote report |

For example:
`{"TnmmServiceIndication":{"service_status":"OutOfService","disable_status":"Enabled"}}`.
Catalog entries are not a guarantee of emission. In particular, energy-saving
events are never emitted by the implemented procedure; the current CC adapter
emits `TnccCompleteConfirm` rather than promising every declared completion
event on every call path.

## 6. TNMM field definitions

TNMM describes mobility management. These payloads contain no `handle`:
the command wrapper carries it. Indications/confirms do not echo it in these
objects. A local acknowledgement is therefore not a substitute for observing
the resulting registration state.

### `TnmmRegistrationRequest`

| Field | Type | Current behavior |
| --- | --- | --- |
| `registration_type` | `RegistrationType` | Required shape, but handler initiates the same register action for either value. |
| `required_cell_type_list` | `CellType[]?` | Not acted upon by this request handler; leave `null`. |
| `preferred_cell_type_list` | `CellType[]?` | Not acted upon; leave `null`. Model's condition is subset of required list when both are supplied. |
| `preferred_la_list` | `u16[]?` | Not acted upon; leave `null`. |
| `preferred_mcc_list` | `u16[]?` | Not acted upon; leave `null`. |
| `preferred_mnc_list` | `u16[]?` | Not acted upon; leave `null`. |
| `issi` | `u32` | Must match configured own ISSI. Does not reprogram identity. |
| `mcc_of_issi` | `u16` | Must match configured home MCC. |
| `mnc_of_issi` | `u16` | Must match configured home MNC. |
| `energy_economy_mode` | `EnergyEconomyMode?` | Not acted upon; leave `null`. |
| `group_identity_request` | `GroupIdentityRequest[]?` | Not consumed by this registration handler; use host operator settings. |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode?` | Not consumed by this registration handler; leave `null`. |

### `TnmmDeregistrationRequest`

| Field | Type | Current behavior |
| --- | --- | --- |
| `issi` | `u32?` | If present, must match own configured ISSI. |
| `mcc` | `u16?` | Shape exists; current handler does not compare it. Leave `null`. |
| `mnc` | `u16?` | Shape exists; current handler does not compare it. Leave `null`. |

`{}` requests deregistration of the configured identity. Already idle can
return `accepted:true` with a detail saying there was nothing to detach.
Registration/deregistration still require appropriate live radio state.

### Group objects

`GroupIdentity` describes a reported group. `GroupIdentityRequest` describes
a desired group change. Their complete fields are:

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `GroupIdentity` | `gtsi` | `u64` | Full 48-bit group identity, not just GSSI. |
| `GroupIdentity` | `group_identity_attach_detach_type_identifier` | `GroupIdentityAttachDetachTypeIdentifier` | Attachment or detachment. |
| `GroupIdentity` | `group_identity_lifetime` | `GroupIdentityLifetime?` | Conditional on attachment. |
| `GroupIdentity` | `class_of_usage` | `ClassOfUsage?` | Conditional on attachment. |
| `GroupIdentity` | `group_identity_detachment_reason` | `GroupIdentityDetachment?` | Conditional on detachment. |
| `GroupIdentityRequest` | `gtsi` | `u64` | Full group identity in the model. |
| `GroupIdentityRequest` | `group_identity_attach_detach_type_identifier` | `GroupIdentityAttachDetachTypeIdentifier` | Requested operation. |
| `GroupIdentityRequest` | `class_of_usage` | `ClassOfUsage?` | Conditional on attachment. |
| `GroupIdentityRequest` | `group_identity_detachment_request` | `GroupIdentityDetachmentRequest?` | Conditional on detachment. |

The legacy raw group handler uses only the low 24 GTSI bits as GSSI; it does
not implement arbitrary foreign-network group selection. Missing attachment
class uses the handler's default; missing detachment request uses its local
user-detach reason. Do not rely on these fallbacks through the public host,
which rejects the raw request.

The MS retains requested identities until the group acknowledgement or
timeout. A successful acknowledgement may omit all or some accepted groups;
the MS applies those implicit outcomes as well as explicitly reported
exceptions. Confirmed attachment metadata uses the request's class and the
network's default lifetime unless the acknowledgement overrides them.

Startup settings and scanlist choices are desired groups, not confirmed
attachments. A registration accept alone does not confirm a separate group
attachment. A timed-out operation leaves the confirmed set unchanged; an
explicit operator retry can request the missing groups again.

When an attachment/detachment delta would exceed the 63-entry wire count,
the MS uses a bounded replacement containing the final desired set. This
replacement is refused during an active/establishing call. Ordinary operator
admission still does not prove that the network accepted the change.

| Object | Field | Type |
| --- | --- | --- |
| `TnmmAttachDetachGroupIdentityRequest` | `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode` |
| `TnmmAttachDetachGroupIdentityRequest` | `group_identity_request` | `GroupIdentityRequest[]` |
| `TnmmAttachDetachGroupIdentityRequest` | `group_identity_report` | `GroupIdentityReport?` |
| `TnmmAttachDetachGroupIdentityIndication` | `group_identities` | `GroupIdentity[]` |
| `TnmmAttachDetachGroupIdentityConfirm` | `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode` |
| `TnmmAttachDetachGroupIdentityConfirm` | `group_identity_report` | `GroupIdentityReport?` |
| `TnmmAttachDetachGroupIdentityConfirm` | `group_identities` | `GroupIdentity[]` |

### `TnmmRegistrationIndication` and `TnmmRegistrationConfirm`

In the following table, `Both` means the field is present in **each** object;
`Indication only` means it is not a confirm field. This fully defines the two
objects without adding a common nested object.

| Applies to | Field | Type | Meaning |
| --- | --- | --- | --- |
| Both | `registration_status` | `RegistrationStatus` | Result/status. |
| Both | `registration_reject_cause` | `RegistrationRejectCause?` | Conditional on failure; not every radio reject has a distinct mapped enum. |
| Both | `cell_type_where_registered` | `CellType` | Reported cell type. |
| Both | `la_where_registered` | `u16` | Reported LA. |
| Both | `mcc_where_registered` | `u16` | Reported MCC. |
| Both | `mnc_where_registered` | `u16` | Reported MNC. |
| Indication only | `swmis_required_cell_types` | `CellType[]?` | Optional with no-permitted-cell-types status. |
| Both | `energy_economy_mode` | `EnergyEconomyMode?` | Dormant. |
| Both | `energy_economy_mode_status` | `EnergyEconomyModeStatus?` | Dormant. |
| Both | `group_identities` | `GroupIdentity[]?` | Reported group changes, when present. |
| Both | `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode?` | Mode associated with group information. |

Required location/network fields are not proof of registration on a failure:
always read `registration_status`.

### Status, service, detach report and energy objects

Every row belongs directly to the named object.

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnmmStatusRequest` | `direct_mode` | `DirectMode?` | Unavailable. |
| `TnmmStatusRequest` | `dual_watch` | `DualWatch?` | Unavailable. |
| `TnmmStatusRequest` | `energy_economy_mode` | `EnergyEconomyMode?` | Unavailable. |
| `TnmmStatusIndication` | `service_status` | `ServiceStatus` | Service state. |
| `TnmmStatusIndication` | `disable_status` | `DisableStatus` | Disable state vocabulary; not a security-control API. |
| `TnmmStatusIndication` | `dual_watch` | `DualWatch?` | Declared optional status. |
| `TnmmStatusIndication` | `energy_economy_mode` | `EnergyEconomyMode?` | Dormant. |
| `TnmmStatusIndication` | `cell_load` | `CellLoad?` | Load category, not a numeric percentage. |
| `TnmmStatusConfirm` | `dual_watch` | `DualWatch?` | Declared optional result. |
| `TnmmStatusConfirm` | `energy_economy_mode` | `EnergyEconomyMode?` | Dormant. |
| `TnmmServiceIndication` | `service_status` | `ServiceStatus` | Service state. |
| `TnmmServiceIndication` | `disable_status` | `DisableStatus` | Disable state. |
| `TnmmReportIndication` | `transfer_result` | `TransferResult` | Local detach transmission result, not an SDS result. |
| `TnmmEnergySavingRequest` | `energy_economy_mode` | `EnergyEconomyMode` | Required but procedure unavailable. |
| `TnmmEnergySavingIndication` | `energy_economy_mode` | `EnergyEconomyMode?` | Dormant. |
| `TnmmEnergySavingIndication` | `energy_economy_mode_status` | `EnergyEconomyModeStatus?` | Dormant. |
| `TnmmEnergySavingConfirm` | `energy_economy_mode` | `EnergyEconomyMode` | Dormant. |
| `TnmmEnergySavingConfirm` | `energy_economy_mode_status` | `EnergyEconomyModeStatus` | Dormant. |

Despite older comments describing STATUS as accepted-and-ignored, the actual
MM handler returns `TnmmAck.accepted:false` for **every** `TnmmStatus` request,
including an empty request. It also rejects `TnmmEnergySaving`.
Do not wait for an energy confirm after either rejection.

TNMM security authentication/key management/disabling/enabling primitives
are not exposed by these command/event enums. `DisableStatus` values do not
create such capabilities. The separate `tetra-saps` TNMM test placeholders
`TnmmTestDemand` (`issi: u32`) and `TnmmTestResponse` (`issi: u32`, `data: u32`)
have no JSON serialization or public command/event variant.

The optional [class-1 TAA1 authentication procedure](MS_AUTHENTICATION.md) runs
inside MM using a host-provisioned key. It does not add a key-reading or
key-setting radio primitive or change management login. The separate existing
[management API](MMI_MANAGEMENT.md#radio-key-commissioning) supports guarded
write-only provisioning and one-time generation, not stored-key retrieval.

## 7. TNCC field definitions

TNCC controls calls. None of these primitive objects contains a
`call_identifier` or `handle`; those belong to the command/event wrapper.
Keep the exact differences between `simplex_duplex` and
`simplex_duplex_selection`, and between `transmit_request_permission` and
`transmission_request_permission`.

### `TnccBasicServiceInformation`

| Field | Type | Meaning |
| --- | --- | --- |
| `circuit_mode_service` | `CircuitModeService` | Speech or data. |
| `communication_type` | `CommunicationType` | Individual, group, acknowledged group or broadcast. |
| `data_service` | `DataService?` | Required by the converter for data service; leave `null` for speech. |
| `data_call_capacity` | `DataCallCapacity?` | Required by the converter for data service; leave `null` for speech. |
| `encryption_flag` | `EncryptionFlag` | Declared end-to-end encryption flag; not a key-management or encryption capability claim. |
| `speech_service` | `SpeechService?` | Required by the converter for speech; leave `null` for data. |

The converter represents data and proprietary speech service values, but the
public traffic API here supplies TETRA-encoded speech blocks only. There is
no corresponding public circuit-data or proprietary-codec stream in this
catalog. Use clear TETRA speech unless support has been established separately.

### `TnccSetupRequest`

| Field | Type | Current behavior |
| --- | --- | --- |
| `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. Non-default access priority is rejected. |
| `area_selection` | `AreaSelection?` | `null` or `"AreaNotDefined"` only. Other areas are rejected. |
| `basic_service_information` | `TnccBasicServiceInformation` | Valid clear speech only. Circuit data, end-to-end encryption and inconsistent speech/data fields are rejected. |
| `call_priority` | `CallPriority` | Required: `"PriorityNotDefined"`. Other priorities, including emergency/pre-emption, are rejected. |
| `called_party_type_identifier` | `CalledPartyTypeIdentifier` | Only `"Ssi"` supported; `"Sna"` and `"Tsi"` return a negative acknowledgement. |
| `called_party_sna` | `u32?` | Must be `null`; short-number addressing is rejected. |
| `called_party_ssi` | `u32?` | Must be present and 1..16777215. ISSI for individual, GSSI for group. |
| `called_party_extension` | `u32?` | Must be `null`; extended addressing is rejected. |
| `external_subscriber_number_called` | `string?` | Optional gateway digits for `"PointToPoint"` SSI calls only. |
| `clir_control` | `ClirControl?` | `null` or `"NotImplementedOrUseDefaultMode"` only. Presentation overrides are rejected. |
| `hook_method_selection` | `HookMethodSelection` | Honored for individual/external calls. Groups require `"NoHookSignallingDirectThroughConnect"`. |
| `request_to_transmit_send_data` | `RequestToTransmitSendData` | Initial transmit request choice; not an immediate grant. |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | Used for individual/external calls. Groups require simplex; duplex group requests are rejected. |
| `traffic_stealing` | `TrafficStealing?` | Must be `null`; explicit policies are rejected. The MS chooses its supported control-channel/stealing route. |

Without external digits, `"PointToPoint"` takes the individual-call route;
the other communication types take the group-call route. This routing does
not prove complete supplementary or acknowledged/broadcast procedures.
Unsupported non-default options return a negative local acknowledgement
without queuing a radio setup.

External digits allow 1..24 significant characters: `0`..`9`, `*`, `#`, `+`.
The current converter ignores whitespace and rejects other characters.
Resolve gateway/access prefixes before calling; the field is not a contact ID.

### `TnccSetupIndication`

| Field | Type | Meaning |
| --- | --- | --- |
| `basic_service_information` | `TnccBasicServiceInformation` | Incoming service. |
| `call_priority` | `CallPriority` | Received priority, or `"PriorityNotDefined"` when unavailable. |
| `call_time_out` | `CallTimeout` | Call timeout code. |
| `called_party_ssi` | `u32` | Addressed party. |
| `called_party_extension` | `u32?` | Current adapter emits `null`. |
| `calling_party_ssi` | `u32?` | Caller when known. |
| `calling_party_extension` | `u32?` | Caller extension when received. |
| `external_subscriber_number_calling` | `string?` | Decoded external caller digits when present and valid. |
| `clir_control` | `ClirControl?` | Current adapter emits `null`. |
| `hook_method_selection` | `HookMethodSelection` | Determines whether response alerts first or connects directly. |
| `notification_indicator` | `u8?` | Received notification code, not a local success flag. |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | Incoming mode. |
| `transmission_grant` | `TransmissionGrant` | Initial grant. |
| `transmission_request_permission` | `TransmissionRequestPermission` | Initial permission to request transmission. |

### `TnccSetupResponse`

| Field | Type | Current behavior |
| --- | --- | --- |
| `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. |
| `basic_service_information` | `TnccBasicServiceInformation?` | Optional valid clear-speech override; invalid/unsupported values are rejected, not treated as absent. |
| `clir_control` | `ClirControl?` | `null` or `"NotImplementedOrUseDefaultMode"` only. |
| `hook_method_selection` | `HookMethodSelection` | Must match the pending incoming call's hook method. |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | Answer mode passed to CC. |
| `traffic_stealing` | `TrafficStealing?` | Must be `null`; explicit policies are rejected. |

For incoming on/off-hook signalling, a setup response sends alert first;
`TnccComplete` then requests connection when the user answers. For incoming
direct setup, the setup response requests connection immediately.
Do not mark audio active merely because either request was accepted locally.

### `TnccSetupConfirm`

| Field | Type | Meaning |
| --- | --- | --- |
| `basic_service_information` | `TnccBasicServiceInformation` | Confirmed service. |
| `call_priority` | `CallPriority?` | Received confirmed priority when present. |
| `call_ownership` | `CallOwnership` | Whether own MS owns the call. |
| `call_amalgamation` | `CallAmalgamation` | Current adapter emits `"CallNotAmalgamated"`. |
| `call_time_out` | `CallTimeout` | Call timeout code. |
| `hook_method_selection` | `HookMethodSelection` | Confirmed mode. |
| `notification_indicator` | `u8?` | Notification code. |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | Confirmed simplex/duplex mode. |
| `transmission_grant` | `TransmissionGrant` | Grant state. |
| `transmission_request_permission` | `TransmissionRequestPermission` | Permission to request transmission. |

### Alert and proceed

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnccAlertIndication` | `basic_service_information_offered` | `TnccBasicServiceInformation?` | Offered service. |
| `TnccAlertIndication` | `call_queued` | `CallQueued?` | Queued status when known. |
| `TnccAlertIndication` | `call_time_out_set_up_phase` | `CallTimeoutSetupPhase` | Setup timeout code. |
| `TnccAlertIndication` | `notification_indicator` | `u8?` | Notification code. |
| `TnccAlertIndication` | `simplex_duplex` | `SimplexDuplexSelection` | Offered mode. |
| `TnccProceedIndication` | `basic_service_information_offered` | `TnccBasicServiceInformation?` | Offered service. |
| `TnccProceedIndication` | `call_status` | `CallStatus?` | Setup progress. |
| `TnccProceedIndication` | `hook_method` | `HookMethodSelection?` | Hook mode when known. |
| `TnccProceedIndication` | `notification_indicator` | `u8?` | Notification code. |
| `TnccProceedIndication` | `simplex_duplex` | `SimplexDuplexSelection?` | Offered mode when known. |

### Complete

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnccCompleteRequest` | `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. |
| `TnccCompleteRequest` | `basic_service_information_offered` | `TnccBasicServiceInformation?` | Optional valid clear-speech override; invalid/unsupported values are rejected. |
| `TnccCompleteRequest` | `hook_method` | `HookMethodSelection` | Must match the pending incoming call's hook method. |
| `TnccCompleteRequest` | `simplex_duplex` | `SimplexDuplexSelection` | Answer mode. |
| `TnccCompleteRequest` | `traffic_stealing` | `TrafficStealing?` | Must be `null`. |

`TnccCompleteIndication` and `TnccCompleteConfirm` have the same complete
field set, directly in each object:

| Field | Type | Meaning |
| --- | --- | --- |
| `call_time_out` | `CallTimeout` | Call timeout code. |
| `notification_indicator` | `u8?` | Notification code. |
| `transmission_grant` | `TransmissionGrant` | Grant. |
| `transmission_request_permission` | `TransmissionRequestPermission` | Request permission. |
| `transmission_status` | `TransmissionStatus` | Transmission state. |

### `TnccNotifyIndication`

| Field | Type | Meaning |
| --- | --- | --- |
| `call_status` | `CallStatus?` | Call status update. |
| `call_time_out_in_set_up_phase` | `CallTimeoutSetupPhase?` | Setup timeout update. |
| `call_time_out` | `CallTimeout?` | Call timeout update. |
| `call_ownership` | `CallOwnership?` | Ownership update. |
| `notification_indicator` | `u8?` | Notification code. |
| `poll_response_percentage` | `u8?` | Received poll-response percentage, not generic signal quality. |
| `poll_response_number` | `u8?` | Received poll-response count/code. |
| `poll_response_addresses` | `u64[]?` | Declared address list; current adapter emits `null`. |
| `poll_request` | `bool?` | Received poll-request flag. |

### Release

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnccReleaseRequest` | `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. |
| `TnccReleaseRequest` | `disconnect_cause` | `DisconnectCause` | Requested reason. |
| `TnccReleaseRequest` | `disconnect_type` | `DisconnectType` | Disconnect the call, or leave an existing group locally without disconnecting it. Temporary leave/rejoin is rejected. |
| `TnccReleaseRequest` | `traffic_stealing` | `TrafficStealing?` | Must be `null`. |
| `TnccReleaseIndication` | `disconnect_cause` | `DisconnectCause` | Received/reported reason. |
| `TnccReleaseIndication` | `notification_indicator` | `u8?` | Notification code. |
| `TnccReleaseConfirm` | `disconnect_cause` | `DisconnectCause` | Confirmed/reported reason. |
| `TnccReleaseConfirm` | `disconnect_status` | `DisconnectStatus` | Current adapter emits `"DisconnectionSuccessful"` on its release-confirm path. |
| `TnccReleaseConfirm` | `notification_indicator` | `u8?` | Notification code. |

### Transmission / PTT

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnccTxRequest` | `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. |
| `TnccTxRequest` | `encryption_flag` | `EncryptionFlag` | Must be `"ClearEndToEndTransmission"`. Encrypted transmission is rejected. |
| `TnccTxRequest` | `traffic_stealing` | `TrafficStealing?` | Must be `null`. |
| `TnccTxRequest` | `transmission_condition` | `TransmissionCondition` | Request floor or cease transmission. |
| `TnccTxRequest` | `tx_demand_priority` | `TxDemandPriority` | Passed into demand; not used for cease. |
| `TnccTxIndication` | `encryption_flag` | `EncryptionFlag` | Reported flag; current non-grant notices can use clear as a placeholder, not a change of keys. |
| `TnccTxIndication` | `notification_indicator` | `u8?` | Notification code. |
| `TnccTxIndication` | `transmitting_party_ssi` | `u32?` | Current speaker when available. |
| `TnccTxIndication` | `transmitting_party_extension` | `u32?` | Speaker extension when available. |
| `TnccTxIndication` | `external_subscriber_number` | `string?` | External speaker digits when available and valid. |
| `TnccTxIndication` | `transmit_request_permission` | `TransmissionRequestPermission` | Whether another request is allowed. |
| `TnccTxIndication` | `transmission_status` | `TransmissionStatus` | Actual transmission update. |
| `TnccTxConfirm` | `encryption_flag` | `EncryptionFlag` | Reported flag. |
| `TnccTxConfirm` | `transmit_request_permission` | `TransmissionRequestPermission` | Current permission. |
| `TnccTxConfirm` | `transmission_status` | `TransmissionStatus` | Demand result, not necessarily a grant. |

Use the reliable command path for PTT press **and release**. A request can be
denied by state or permission even on an existing call. Do not send queued
microphone audio while another user holds the floor.

### DTMF

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnccDtmfRequest` | `access_priority` | `AccessPriority?` | `null` or `"LowPriority"` only. |
| `TnccDtmfRequest` | `dtmf_tone_delimiter` | `DtmfToneDelimiter` | Digits or tone end. |
| `TnccDtmfRequest` | `number_of_dtmf_digits` | `u8?` | For `"Dtmf"`: when supplied, must equal array length. |
| `TnccDtmfRequest` | `dtmf_digits` | `DtmfDigit[]?` | For `"Dtmf"`: 1..254 digits required operationally. For `"ToneEnd"` leave `null`. |
| `TnccDtmfRequest` | `traffic_stealing` | `TrafficStealing?` | Must be `null`. |
| `TnccDtmfIndication` | `dtmf_tone_delimiter` | `DtmfToneDelimiter?` | Present for digit/tone-end indication; absent for negative result. |
| `TnccDtmfIndication` | `dtmf_result` | `DtmfResult?` | Negative result when delimiter absent. |
| `TnccDtmfIndication` | `number_of_dtmf_digits` | `u8?` | Count for received `"Dtmf"`. |
| `TnccDtmfIndication` | `dtmf_digits` | `DtmfDigit[]?` | Received digits, not a string or integer nibble array. |

### Declared `TnccModifyRequest` / `TnccModifyIndication`

These objects have serializable definitions but **no `ControlCommand` or
`TelemetryEvent` variant** in this catalog. There is no public TNCC-MODIFY
operation to construct from them.

| Object | Field | Type |
| --- | --- | --- |
| `TnccModifyRequest` | `access_priority` | `AccessPriority?` |
| `TnccModifyRequest` | `basic_service_information_new` | `TnccBasicServiceInformation?` |
| `TnccModifyRequest` | `simplex_duplex` | `SimplexDuplexSelection?` |
| `TnccModifyRequest` | `traffic_stealing` | `TrafficStealing?` |
| `TnccModifyIndication` | `basic_service_information_new` | `TnccBasicServiceInformation?` |
| `TnccModifyIndication` | `call_time_out` | `CallTimeout?` |
| `TnccModifyIndication` | `notification_indicator` | `u8?` |
| `TnccModifyIndication` | `simplex_duplex` | `SimplexDuplexSelection?` |

## 8. TNSDS and legacy-named TLSDS field definitions

TNSDS carries short data and pre-coded status. SDS-TL adds end-to-end message
references and reports. The local types named `TnsdsMessage*` and
`TnsdsReport*` model **TLSDS** transfer/report content despite their names.
Do not rename the JSON variants to `Tlsds...`; that is not their wire spelling.

### Bearer data and status

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnsdsUnitdataRequest` | `called_party_ssi` | `u32` | Destination ISSI/GSSI; host rejects raw request. |
| `TnsdsUnitdataRequest` | `called_party_is_group` | `bool` | `true` GSSI, `false` ISSI; not broadcast addressing. |
| `TnsdsUnitdataRequest` | `user_data` | `SdsUserData` | Data type and content. |
| `TnsdsUnitdataIndication` | `calling_party_ssi` | `u32` | Sender ISSI. |
| `TnsdsUnitdataIndication` | `called_party_is_group` | `bool` | Whether received as group-addressed data; not the destination GSSI itself. |
| `TnsdsUnitdataIndication` | `user_data` | `SdsUserData` | Received data. |
| `TnsdsStatusRequest` | `called_party_ssi` | `u32` | Destination ISSI/GSSI; host rejects raw request. |
| `TnsdsStatusRequest` | `called_party_is_group` | `bool` | Group versus individual destination. |
| `TnsdsStatusRequest` | `status_number` | `u16` | Numeric pre-coded status, not an enum string. |
| `TnsdsStatusIndication` | `calling_party_ssi` | `u32` | Sender ISSI. |
| `TnsdsStatusIndication` | `status_number` | `u16` | Received numeric status. No group flag or destination field exists in this object. |

`SdsUserData` has exactly four externally tagged variants:

| Variant | Exact JSON shape | Meaning |
| --- | --- | --- |
| `Type1` | `{"Type1":4660}` | One `u16` value, 16 bits. |
| `Type2` | `{"Type2":305419896}` | One `u32` value, 32 bits. |
| `Type3` | `{"Type3":123456789012345}` | One `u64` value, 64 bits; preserve integer precision. |
| `Type4` | `{"Type4":[16,[18,52]]}` | Two-element tuple `[length_bits: u16, packed_bytes: u8[]]`; limit 2047 bits. |

For `Type4`, supply enough bytes for the bit count; meaningful bits start at
the first byte's high bit. Do not reinterpret it as the unpacked speech
array. Fixed types use their JSON integer, not a manually encoded byte array.

### `TnsdsMessageRequest` / `TnsdsMessageIndication`

These are the legacy-named TLSDS transfer objects. Each table row is a direct
field. There are no optional fields.

| Applies to | Field | Type | Meaning |
| --- | --- | --- | --- |
| Request only | `called_party_ssi` | `u32` | Destination. Host rejects raw request. |
| Indication only | `calling_party_ssi` | `u32` | Sender. |
| Both | `called_party_is_group` | `bool` | Group-addressed message. |
| Both | `protocol_id` | `u8` | Numeric SDS-TL protocol identifier; text is 130 (`0x82`). Not an enum string. |
| Both | `delivery_report_request` | `DeliveryReportRequest` | Requested end-to-end report. |
| Both | `message_reference` | `u8` | Eight-bit SDS-TL reference, 0..255; not a SAP handle, host command ID or durable message ID. |
| Both | `user_data` | `u8[]` | Packed application body, not automatically a JSON text string. |
| Both | `user_data_bits` | `u16` | Meaningful body bits; normally byte count times 8. Current outgoing body limit 2023 bits. |

A decoded transfer is exposed through `TnsdsMessageIndication`; raw bearer
content can instead arrive through `TnsdsUnitdataIndication`. Do not assume a
particular message produces both. A text body can contain a text-coding byte
before its characters. Do not strip it or assume UTF-8 for all protocol IDs.

### `TnsdsReportRequest`, `TnsdsReportIndication`, `TnsdsCancelRequest`

| Object | Field | Type | Meaning |
| --- | --- | --- | --- |
| `TnsdsReportRequest` | `called_party_ssi` | `u32` | Original sender, destination of remote report; raw request rejected. |
| `TnsdsReportRequest` | `message_reference` | `u8` | Original eight-bit message reference. |
| `TnsdsReportRequest` | `delivery_status` | `u8` | Numeric remote delivery status; 0 received, 2 consumed/read. |
| `TnsdsReportIndication` | `calling_party_ssi` | `u32` | Reporting peer. |
| `TnsdsReportIndication` | `message_reference` | `u8` | Reported eight-bit reference. |
| `TnsdsReportIndication` | `delivery_status` | `u8` | Numeric remote status, including statuses other than 0 and 2. |
| `TnsdsReportIndication` | `short_form` | `bool` | `true` if received via the short-report form; it is not a success flag. |
| `TnsdsCancelRequest` | `message_reference` | `u8` | Reference whose in-memory tracking entry is removed; no bearer cancellation or durable record update. |

**No local TNSDS transfer-result indication is available in this backend.**
The standardized local TNSDS-REPORT would report lower-layer transfer result
and local SDU handle. `TnsdsAck` is only admission.
`TnsdsReportIndication` is a remote TLSDS report and contains neither that
local handle nor proof that a particular host attempt transmitted successfully.
`TnmmReportIndication` concerns deregistration, not messages.

The legacy SDS-TL tracking table is keyed by the eight-bit reference. Reusing
a reference replaces its tracked destination, and a report can clear that
entry. A reference alone is not safe durable correlation. Use the host
message/attempt IDs and report its unknown outcomes honestly. Do not
automatically resend a message because no local transfer result was supplied.

## 9. Complete primitive enum values

Every item in these tables is an exact JSON **string**, including `"None"`.
Numbers in a variant name are part of its spelling. No enum below uses its
Rust integer discriminant as JSON.

### TNMM enums

| Type | All exact JSON values |
| --- | --- |
| `CellLoad` | `"CellLoadUnknown"`, `"LowCellLoadForCa"`, `"MediumCellLoadForCa"`, `"HighCellLoadForCa"`, `"CellLoadInformationIsNotAvailableForCa"`, `"LowTchLoadDa"`, `"Reserved"`, `"HighTchLoadDa"`, `"CellLoadInformationIsNotAvailableForTchInDa"`, `"LowPdchLoadDa"`, `"HighPdchLoadDa"`, `"CellLoadInformationIsNotAvailableForPdchInDa"`, `"LowCchSdsLoadDa"`, `"HighCchSdsLoadDa"`, `"CellLoadInformationIsNotAvailableForCchSdsInDa"` |
| `CellType` | `"CaCell"`, `"DaCell"` |
| `ClassOfUsage` | `"ClassOfUsage1"`, `"ClassOfUsage2"`, `"ClassOfUsage3"`, `"ClassOfUsage4"`, `"ClassOfUsage5"`, `"ClassOfUsage6"`, `"ClassOfUsage7"`, `"ClassOfUsage8"` |
| `DisableStatus` | `"Enabled"`, `"TemporaryDisabled"`, `"PermanentlyDisabled"` |
| `DualWatch` | `"StartingDualWatchMode"`, `"ModifyOrResumeDualWatchMode"`, `"DualWatchModeAccepted"`, `"DualWatchModeRejected"`, `"DualWatchModeNotSupported"`, `"TerminatingDualWatchMode"`, `"TerminatingDualWatchModeResponse"`, `"DualWatchEnergyEconomyGroupChangedBySwmi"`, `"DualWatchModeTerminatedBySwmi"` |
| `DirectMode` | `"StartOfDirectModeOperation"` |
| `EnergyEconomyMode` | `"StayAlive"`, `"EnergyEconomyMode1"`, `"EnergyEconomyMode2"`, `"EnergyEconomyMode3"`, `"EnergyEconomyMode4"`, `"EnergyEconomyMode5"`, `"EnergyEconomyMode6"`, `"EnergyEconomyMode7"` |
| `EnergyEconomyModeStatus` | `"Accepted"`, `"Rejected"` |
| `GroupIdentityAttachDetachTypeIdentifier` | `"Attachment"`, `"Detachment"` |
| `GroupIdentityLifetime` | `"PermanentAttachmentNotNeeded"`, `"AttachmentNeededForNextItsiAttach"`, `"AttachmentNotAllowedAfterNextItsiAttach"`, `"AttachmentNeededForNextLocationUpdate"` |
| `GroupIdentityDetachment` | `"PermanentlyDetached"`, `"Temporary1Detached"`, `"Temporary2Detached"`, `"UnknownGroupIdentity"` |
| `GroupIdentityDetachmentRequest` | `"UserInitiatedDetachment"` |
| `GroupIdentityReport` | `"ReportRequested"`, `"ReportNotRequested"` |
| `GroupIdentityAttachDetachMode` | `"Amendment"`, `"DetachTheCurrentlyActiveGroupIdentities"` |
| `RegistrationRejectCause` | `"ItsiUnknown"`, `"IllegalMs"`, `"LaNotAllowed"`, `"LaUnknown"`, `"NetworkFailure"`, `"Congestion"`, `"ForwardRegistrationFailure"`, `"ServiceNotSubscribed"`, `"MandatoryElementError"`, `"MessageConsistencyError"`, `"RoamingNotSupported"`, `"MigrationNotSupported"`, `"NoCipherKsg"`, `"IdentifiedCipherKsgNotSupported"`, `"RequestedCipherKeyTypeNotAvailable"`, `"IdentifiedCipherKeyNotAvailable"`, `"CipheringRequired"`, `"AuthenticationFailure"` |
| `RegistrationStatus` | `"Success"`, `"Failure"`, `"LaRegistrationExpired"`, `"NoPreferredCellFound"`, `"NoPermittedCellTypes"` |
| `RegistrationType` | `"PeriodicRegistration"`, `"RegistrationToIndicatedCell"` |
| `ServiceStatus` | `"InService"`, `"InGracefulServiceDegradationMode"`, `"InServiceWaitingForRegistration"`, `"OutOfService"`, `"MmBusy"`, `"MmIdle"` |
| `TransferResult` | `"TransferSuccessfulDone"`, `"TransferFail"` |

### TNCC enums

| Type | All exact JSON values |
| --- | --- |
| `AccessPriority` | `"LowPriority"`, `"HighPriority"`, `"EmergencyPriority"` |
| `AreaSelection` | `"AreaNotDefined"`, `"Area1"`, `"Area2"`, `"Area3"`, `"Area4"`, `"Area5"`, `"Area6"`, `"Area7"`, `"Area8"`, `"Area9"`, `"Area10"`, `"Area11"`, `"Area12"`, `"Area13"`, `"Area14"`, `"AllAreasInThisSystem"` |
| `CircuitModeService` | `"DataService"`, `"SpeechService"` |
| `CommunicationType` | `"PointToPoint"`, `"PointToMultipoint"`, `"PointToMultipointAcknowledged"`, `"Broadcast"` |
| `DataService` | `"Unprotected72KbitsNoInterleaving"`, `"LowProtection48KbitsShortInterleavingDepth1"`, `"LowProtection48KbitsMediumInterleavingDepth4"`, `"LowProtection48KbitsLongInterleavingDepth8"`, `"HighProtection24KbitsShortInterleavingDepth1"`, `"HighProtection24KbitsMediumInterleavingDepth4"`, `"HighProtection24KbitsLongInterleavingDepth8"` |
| `DataCallCapacity` | `"OneTimeSlot"`, `"TwoTimeSlots"`, `"ThreeTimeSlots"`, `"FourTimeSlots"` |
| `EncryptionFlag` | `"ClearEndToEndTransmission"`, `"EncryptedEndToEndTransmission"` |
| `SpeechService` | `"TetraEncodedOneTimeslotSpeech"`, `"ProprietaryEncodedOneTimeslotSpeech"` |
| `CallAmalgamation` | `"CallNotAmalgamated"`, `"CallAmalgamated"` |
| `CallOwnership` | `"ACallOwner"`, `"NotACallOwner"` |
| `CallPriority` | `"PriorityNotDefined"`, `"LowestPriority"`, `"Priority2"`, `"Priority3"`, `"Priority4"`, `"Priority5"`, `"Priority6"`, `"HighestNonPreEmptivePriority"`, `"LowestPreEmptivePriority"`, `"PreEmptivePriority9"`, `"PreEmptivePriority10"`, `"PreEmptivePriority11"`, `"PreEmptivePriority12"`, `"PreEmptivePriority13"`, `"SecondHighestPreEmptivePriority"`, `"EmergencyPreEmptivePriority"` |
| `CallQueued` | `"CallIsNotQueued"`, `"CallIsQueued"` |
| `CallStatus` | `"CallStatusUnknown"`, `"CallIsProgressing"`, `"CallIsQueued"`, `"RequestedSubscriberIsPaged"`, `"CallContinue"`, `"HangTimerHasExpired"` |
| `CallTimeout` | `"Infinite"`, `"Value1"`, `"Value2"`, `"Value3"`, `"Value4"`, `"Value5"`, `"Value6"`, `"Value7"`, `"Value8"`, `"Value9"`, `"Value10"`, `"Value11"`, `"Value12"`, `"Value13"`, `"Value14"`, `"Value15"` |
| `CallTimeoutSetupPhase` | `"PreDefined"`, `"Value1"`, `"Value2"`, `"Value3"`, `"Value4"`, `"Value5"`, `"Value6"`, `"Value7"` |
| `CalledPartyTypeIdentifier` | `"Sna"`, `"Ssi"`, `"Tsi"` |
| `ClirControl` | `"NotImplementedOrUseDefaultMode"`, `"PresentationNotRestricted"`, `"PresentationRestricted"` |
| `DisconnectCause` | `"CauseNotDefinedOrUnknown"`, `"UserRequestedDisconnection"`, `"NonCallOwnerRequestedDisconnection"`, `"CalledPartyBusy"`, `"CalledPartyNotReachable"`, `"CalledPartyDoesNotSupportEncryption"`, `"CongestionInInfrastructure"`, `"NotAllowedTrafficCase"`, `"IncompatibleTrafficCase"`, `"RequestedServiceNotAvailable"`, `"PreEmptiveUseOfResource"`, `"InvalidCallIdentifier"`, `"CallRejectedByTheCalledParty"`, `"NoIdleCcEntity"`, `"ExpiryOfTimer"`, `"SwmiRequestedDisconnection"`, `"AcknowledgedServiceNotCompleted"`, `"LossOfResources"`, `"UsageMarkerFailure"`, `"CalledPartyRequiresEncryption"`, `"ConcurrentSetUpNotSupported"`, `"CalledPartyIsUnderTheSameDmGateOfTheCallingParty"` |
| `DisconnectStatus` | `"DisconnectionSuccessful"`, `"DisconnectionUnsuccessfulTheUserIsReleasedFromTheCall"`, `"DisconnectionUnsuccessfulNotTheCallOwnerTheUserIsReleasedFromTheCall"`, `"DisconnectionUnsuccessfulUserNotAuthorizedTheUserIsReleasedFromTheCall"`, `"TheUserIsReleasedFromTheCall"` |
| `DisconnectType` | `"DisconnectCall"`, `"LeaveCallWithoutDisconnection"`, `"LeaveCallTemporarily"` |
| `DtmfDigit` | `"Digit0"`, `"Digit1"`, `"Digit2"`, `"Digit3"`, `"Digit4"`, `"Digit5"`, `"Digit6"`, `"Digit7"`, `"Digit8"`, `"Digit9"`, `"DigitStar"`, `"DigitHash"`, `"DigitA"`, `"DigitB"`, `"DigitC"`, `"DigitD"` |
| `DtmfResult` | `"DtmfNotSupported"`, `"DtmfNotSubscribed"` |
| `DtmfToneDelimiter` | `"Dtmf"`, `"ToneEnd"` |
| `HookMethodSelection` | `"NoHookSignallingDirectThroughConnect"`, `"HookOnHookOffSignallingOrCallAcceptanceSignalling"` |
| `RequestToTransmitSendData` | `"RequestToTransmitSendData"`, `"RequestThatOtherMsLsMayTransmitSendData"` |
| `SimplexDuplexSelection` | `"SimplexOperation"`, `"DuplexOperation"` |
| `TrafficStealing` | `"DoNotStealTraffic"`, `"StealTraffic"` |
| `TransmissionCondition` | `"RequestToTransmit"`, `"TransmissionCeased"` |
| `TransmissionGrant` | `"TransmissionGranted"`, `"TransmissionNotGranted"`, `"TransmissionRequestQueued"`, `"TransmissionGrantedToAnotherUser"` |
| `TransmissionRequestPermission` | `"AllowedToRequestForTransmission"`, `"NotAllowedToRequestForTransmission"` |
| `TransmissionStatus` | `"TransmissionCeased"`, `"TransmissionGranted"`, `"TransmissionNotGranted"`, `"TransmissionRequestQueued"`, `"TransmissionGrantedToAnotherUser"`, `"TransmissionInterrupt"`, `"TransmissionWait"`, `"TransmissionRequestFailed"` |
| `TxDemandPriority` | `"LowPriority"`, `"HighPriority"`, `"PreEmptivePriority"`, `"EmergencyPreEmptivePriority"` |

Timeouts are codes, not durations equal to the numeric suffix:

| Type | Current adapter interpretation |
| --- | --- |
| `CallTimeout` | `"Infinite"` infinite; `"Value1"` 30 s; `"Value2"` 45 s; `"Value3"` 60 s; `"Value4"` 2 min; `"Value5"` 3 min; `"Value6"` 4 min; `"Value7"` 5 min; `"Value8"` 6 min; `"Value9"` 8 min; `"Value10"` 10 min; `"Value11"` 12 min; `"Value12"` 15 min; `"Value13"` 20 min; `"Value14"` 30 min; `"Value15"` reserved |
| `CallTimeoutSetupPhase` | `"PreDefined"` predefined; `"Value1"` 1 s; `"Value2"` 2 s; `"Value3"` 5 s; `"Value4"` 10 s; `"Value5"` 20 s; `"Value6"` 30 s; `"Value7"` 60 s |

### SDS-TL enum

| Type | All exact JSON values |
| --- | --- |
| `DeliveryReportRequest` | `"None"` no remote report requested; `"Received"` destination receipt; `"Consumed"` destination consumption/read; `"ReceivedAndConsumed"` both |

`SdsUserData` is the payload-bearing enum defined in section 8.
`RegistrationState`, `CallState`, `CallKind` and `Floor` are completely listed
in section 2. This contract does not use integer-valued enums for
`status_number`, `protocol_id`, `delivery_status` or `notification_indicator`:
those fields really are numbers.

## 10. Speech fields and handling

The client performs vocoding; the engine does not accept microphone PCM.
The host speech lane requires **exactly 274 unpacked bytes**, each an integer
`0` or `1`, and `frame_bits:274`. These bits hold two 137-bit TETRA ACELP
speech frames. This is not a 35-byte packed SDS-style array, audio samples,
Base64, or a request to choose a codec. More permissive private adapter
packing is not the public input contract.

### Uplink `MsUplinkSpeech`

| Field | Type | Requirement |
| --- | --- | --- |
| `call_identifier` | `u16` | Current call with own floor grant and fresh transmit intent. |
| `frame_bits` | `u16` | Must equal 274. |
| `data` | `u8[]` | Exactly 274 entries, each 0 or 1. |

No `handle`, sequence or bad-frame flag exists on uplink. It is
fire-and-forget; there is no per-block `ControlResponse`. Invalid host input
is rejected, while stale, ungranted or no-longer-relevant queued speech can
be dropped. Stop producing uplink audio when TX is no longer active.

### Downlink `MsSpeechFrame`

| Field | Type | Meaning |
| --- | --- | --- |
| `call_identifier` | `u16` | Current call. |
| `timeslot` | `u8` | Radio timeslot attribution, normally 1..4, not a sample rate. |
| `sequence` | `u32` | Per-call frame counter for ordering and loss detection. Independent of inner signalling sequence. |
| `transmitting_party_ssi` | `u32?` | Current talker if known. |
| `frame_bits` | `u16` | Bit count; TCH/S normally 274. Check before decoding. |
| `bad_frame` | `bool` | When `true`, apply concealment/substitution/muting instead of treating data as valid speech. |
| `data` | `u8[]` | Unpacked one-bit-per-byte decoded traffic block. |

Use a bounded jitter buffer. Missing or late blocks are not commands to replay
stored radio speech. The host speech queues hold two blocks and discard blocks
older than 120 ms. These are local buffering/age policies, **not** measured
RF latency, RF timing guarantees or codec performance claims.

## 11. Literal JSON examples

These are complete **payload values**, not full host request envelopes.
Use the host's current generation and lease outside them. Example handles
are placeholders: the host replaces them. Call ID 7 is illustrative; use
the ID actually reported by the running engine.

### Private clear simplex speech setup

<!-- serde:ControlCommand -->
```json
{
  "TnccSetup": {
    "handle": 1,
    "request": {
      "access_priority": null,
      "area_selection": null,
      "basic_service_information": {
        "circuit_mode_service": "SpeechService",
        "communication_type": "PointToPoint",
        "data_service": null,
        "data_call_capacity": null,
        "encryption_flag": "ClearEndToEndTransmission",
        "speech_service": "TetraEncodedOneTimeslotSpeech"
      },
      "call_priority": "PriorityNotDefined",
      "called_party_type_identifier": "Ssi",
      "called_party_sna": null,
      "called_party_ssi": 1000002,
      "called_party_extension": null,
      "external_subscriber_number_called": null,
      "clir_control": null,
      "hook_method_selection": "HookOnHookOffSignallingOrCallAcceptanceSignalling",
      "request_to_transmit_send_data": "RequestThatOtherMsLsMayTransmitSendData",
      "simplex_duplex_selection": "SimplexOperation",
      "traffic_stealing": null
    }
  }
}
```

### Group clear simplex speech setup with initial TX request

This requests transmission; wait for its actual grant before sending speech.

<!-- serde:ControlCommand -->
```json
{
  "TnccSetup": {
    "handle": 2,
    "request": {
      "access_priority": null,
      "area_selection": null,
      "basic_service_information": {
        "circuit_mode_service": "SpeechService",
        "communication_type": "PointToMultipoint",
        "data_service": null,
        "data_call_capacity": null,
        "encryption_flag": "ClearEndToEndTransmission",
        "speech_service": "TetraEncodedOneTimeslotSpeech"
      },
      "call_priority": "PriorityNotDefined",
      "called_party_type_identifier": "Ssi",
      "called_party_sna": null,
      "called_party_ssi": 91,
      "called_party_extension": null,
      "external_subscriber_number_called": null,
      "clir_control": null,
      "hook_method_selection": "NoHookSignallingDirectThroughConnect",
      "request_to_transmit_send_data": "RequestToTransmitSendData",
      "simplex_duplex_selection": "SimplexOperation",
      "traffic_stealing": null
    }
  }
}
```

### Incoming on/off-hook call: alert, then answer

Send the setup response for the incoming call's actual hook/mode values:

<!-- serde:ControlCommand -->
```json
{
  "TnccSetupResponse": {
    "handle": 3,
    "call_identifier": 7,
    "response": {
      "access_priority": null,
      "basic_service_information": null,
      "clir_control": null,
      "hook_method_selection": "HookOnHookOffSignallingOrCallAcceptanceSignalling",
      "simplex_duplex_selection": "SimplexOperation",
      "traffic_stealing": null
    }
  }
}
```

When the user answers the on/off-hook call:

<!-- serde:ControlCommand -->
```json
{
  "TnccComplete": {
    "handle": 4,
    "call_identifier": 7,
    "request": {
      "access_priority": null,
      "basic_service_information_offered": null,
      "hook_method": "HookOnHookOffSignallingOrCallAcceptanceSignalling",
      "simplex_duplex": "SimplexOperation",
      "traffic_stealing": null
    }
  }
}
```

For a direct incoming call, use
`"hook_method_selection":"NoHookSignallingDirectThroughConnect"` in the
setup response instead. The incoming stored mode drives direct connection;
do not use `TnccComplete` to pretend an unconfirmed call is active.

### PTT press and release

Press, subject to permission:

<!-- serde:ControlCommand -->
```json
{
  "TnccTx": {
    "handle": 5,
    "call_identifier": 7,
    "request": {
      "access_priority": null,
      "encryption_flag": "ClearEndToEndTransmission",
      "traffic_stealing": null,
      "transmission_condition": "RequestToTransmit",
      "tx_demand_priority": "LowPriority"
    }
  }
}
```

Release:

<!-- serde:ControlCommand -->
```json
{
  "TnccTx": {
    "handle": 6,
    "call_identifier": 7,
    "request": {
      "access_priority": null,
      "encryption_flag": "ClearEndToEndTransmission",
      "traffic_stealing": null,
      "transmission_condition": "TransmissionCeased",
      "tx_demand_priority": "LowPriority"
    }
  }
}
```

### Disconnect the call

<!-- serde:ControlCommand -->
```json
{
  "TnccRelease": {
    "handle": 7,
    "call_identifier": 7,
    "request": {
      "access_priority": null,
      "disconnect_cause": "UserRequestedDisconnection",
      "disconnect_type": "DisconnectCall",
      "traffic_stealing": null
    }
  }
}
```

### Received SDS event inside its nested radio frame

This is the `ServerFrame` value in the host event's
`payload.payload`, not a standalone host event envelope. The packed Type-4
body has 16 meaningful bits in two bytes.

<!-- serde:ServerFrame -->
```json
{
  "type": "event",
  "session": "host",
  "sequence": 12,
  "payload": {
    "TnsdsUnitdataIndication": {
      "calling_party_ssi": 1000002,
      "called_party_is_group": false,
      "user_data": {
        "Type4": [16, [18, 52]]
      }
    }
  }
}
```

### Received SDS-TL transfer and remote report

These are individual `TelemetryEvent` values. The first body is three packed
bytes (24 bits); its meaning still depends on the text-coding convention.

<!-- serde:TelemetryEvent -->
```json
{
  "TnsdsMessageIndication": {
    "calling_party_ssi": 1000002,
    "called_party_is_group": false,
    "protocol_id": 130,
    "delivery_report_request": "ReceivedAndConsumed",
    "message_reference": 42,
    "user_data": [0, 72, 105],
    "user_data_bits": 24
  }
}
```

<!-- serde:TelemetryEvent -->
```json
{
  "TnsdsReportIndication": {
    "calling_party_ssi": 1000002,
    "message_reference": 42,
    "delivery_status": 2,
    "short_form": false
  }
}
```

The second event reports a peer's consumed status. It is not a local
transmission-success indication and does not contain a host message ID.

## 12. Unavailable services and interpretation limits

- **TNSS is absent.** There is no `Tnss*` command, event, generic supplementary
  service object or supported JSON request for forwarding, group assignment,
  dispatcher authorization or other TNSS services. A name in a standard or a
  CLIR/area field in a shared type does not create that capability.
- **TNCC-MODIFY is not exposed.** Its complete object definitions above do not
  make it sendable.
- **DMO, dual watch and energy economy are unavailable.** Their enum values
  and dormant payloads are not feature negotiation.
- **No local TNSDS transfer result is exposed.** Neither admission nor a
  remote TLSDS report closes that gap. Do not infer transmission from a
  missing error or invent a standard local result event.
- **No circuit-data or proprietary speech traffic API is defined here.**
  Basic-service values can be represented without complete user-plane support.
- **No encryption service is established by an enum value.** Key management,
  authentication and supplementary privacy procedures are not supplied by
  these shapes.

Known implementation differences clients must not depend on are explicit in
the field tables: ignored registration preferences; deregistration MCC/MNC
not compared; legacy tracking cancellation omitted from the host raw-request
deny-list; configured rather than measured colour code in the legacy runtime
snapshot; and survey colour code always unavailable.

The JSON examples establish serialization, not RF interoperability, network
acceptance, actual transmission, timing or physical power-loss safety.
State checks, the host lease, hardware safety limits and radio admission still
apply. Do not retry an uncertain call/message action blindly.

### Source scope

This appendix follows the serialized definitions and the actual host/MM/CC/SDS
adapters, rather than deriving JSON from standard names or integer encodings:

- `crates/tetra-saps/src/tncc/mod.rs`
- `crates/tetra-saps/src/tnsds/mod.rs`
- `crates/tetra-saps/src/tnmm/mod.rs` (non-serialized test placeholders only)
- `crates/tetra-saps/src/control/enums/sds_user_data.rs`
- `crates/tetra-entities/src/tnmm/mod.rs`
- `crates/tetra-entities/src/net_control/commands.rs`
- `crates/tetra-entities/src/net_telemetry/events.rs`
- `crates/tetra-entities/src/management/mod.rs`
- `crates/tetra-entities/src/ms_interface/mod.rs`
- `crates/tetra-entities/src/mm/mm_ms.rs`
- `crates/tetra-entities/src/cmce/cmce_ms.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/routes/tncc_sap.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/procedures/setup.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/procedures/uplink.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/adapter.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/lifecycle.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/pdu.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/uplane.rs`
- `crates/tetra-entities/src/cmce/subentities/cc_ms/sds_adapter.rs`
- `crates/tetra-entities/src/cmce/subentities/sds_ms.rs`
- `crates/tetra-ms-core/src/cmce.rs`
- `crates/tetra-ms-core/src/sds.rs`
- `bins/magentastation/src/host/service.rs`
- `bins/magentastation/src/host/engine.rs`
- `bins/magentastation/src/host/api.rs`
- `bins/magentastation/src/host/ipc.rs`

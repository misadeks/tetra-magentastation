# Management, programming, and shared-data contract

Read [MMI_PROTOCOL.md](MMI_PROTOCOL.md) for the connection and envelopes.
Every operation here is a host `request`; it is **not** a `ControlCommand`.
Only `radio.*` uses the radio controller lease. All other operations in this
file require the granted `management` role, except the read-only host status,
health, and bootstrap operations.

The [field reference](MMI_FIELDS.md) defines every named type below, including
all enum spellings, required fields, nullable fields, and defaults. It is
generated from the actual serialization declarations, not from database
tables. No Android implementation needs to read Rust to determine a field.

Notation in this guide: `T?` means JSON `T` or `null`. In **arguments**, nullable
fields may also be omitted. Other fields are required unless a default is
stated. In **results**, nullable fields are normally present as `null`.
`{}` means send an empty object, not `null`.

## Status, bootstrap, and health

| Operation | Arguments | Result |
| --- | --- | --- |
| `host.bootstrap` | `{}` | `Bootstrap` below |
| `host.status` | `{}` | `Status` below |
| `host.health` | `{}` | `Health` below |
| `health` | `{}` | alias of `host.health` |

`Bootstrap` has these fields:

| Field | Type and meaning |
| --- | --- |
| `schema_version` | `u32`, host-file format version, currently `1` |
| `bind` | string IP address, not necessarily a reachable destination |
| `port` | `u16`, configured listener port |
| `editor_enabled` | boolean |
| `authentication_configured` | boolean |
| `tls_configured` | boolean |
| `hardware` | `Hardware` below |
| `radio_limits` | `TargetProfile?`, administrator-configured limits, **not measured capabilities** |

`Hardware = {configured:boolean, device:SafeDevice?, reason:string?}`.
`SafeDevice = {backend:PhyBackend, soapysdr:SafeSoapy?}`.
`SafeSoapy` contains `sample_rate:number?`, `ppm_error:number`,
`rx_channel:usize?`, `tx_channel:usize?`, `rx_antenna:string?`,
`tx_antenna:string?`, `rx_gains:object<string,number>`,
`tx_gains:object<string,number>`, and `selector_configured:boolean`.
The real device selector, credential filenames, private keys, and token are
never returned. `DeviceConfig` in the field reference is **migration output**,
not the safe status projection or a writable host configuration operation.

`Status = {host_lifetime:string, storage:Storage, engine:EngineState,
controller:{held:boolean}, hardware:Hardware, capabilities:Capabilities,
discovery:DiscoveryStatus}`.
`Storage = {state:"ready"|"unavailable", reason:string?, heads:Heads?}`.
`Heads = {saved:RevisionToken, boot_selected:RevisionToken,
last_good:RevisionToken?}`.

`EngineState` fields and types are in [MMI_FIELDS](MMI_FIELDS.md#enginestate).
Its `state` is `stopped`, `starting`, `ready`, `stopping`, or `fault`.
`active` and `last_active`, when present, are:
`{revision:RevisionToken, engine_loaded_revision:RevisionToken,
engine_generation:u64, initialized_ms:u64}`.
`applying`, when present, is
`{revision:RevisionToken, operation_id:string, state:"applying"|"restarting"}`.
`active` is not available before successful host startup work or after the
child exits. `last_active` is historical. `backend` is a diagnostic backend
string such as `None` or `SoapySdr`, not a radio readiness indicator.

`runtime` is `MsRuntimeState?`; `calls` is an array of `CallSnapshot`;
`operator_state` is `ObservedOperator?`:
`{last_camped_freq_hz:u32?, call_active:boolean, selection_mode_manual:boolean,
survey:SurveyProgress, pending_camp:PendingCamp?,
operator_outcomes_dropped:u64, serving_rf:ServingRfState?,
uplink_policy_error:string?, pending_operations:[PendingOperation],
recent_operations:[RecentOperation]}`.
`PendingOperation = {handle:u32, operation_id:string}`.
`RecentOperation = {operation_id:string?, outcome:OperatorOutcome}`.
`ServingRfState`, `SurveyProgress`, `PendingCamp`, and `OperatorOutcome` have
their complete fields in the field reference. `serving_rf` is received RF
information, not proof of network registration or permission to transmit.

`Capabilities` currently contains:

| Fields | Values/types |
| --- | --- |
| `protocol`, `primitive_catalog` | `"magentastation-host-v1"`, `"bluestation-ms-interface-6"` |
| `document_schema`, `address_book_schema` | `2`, `1` |
| `management`, `controller_lease`, `configuration_cas`, `durable_history`, `durable_outbox`, `shared_contacts` | booleans, currently true |
| `standard_sds_transfer_result` | false; local admission is not a correlated bearer-transfer result |
| `sds_remote_report_correlation` | true; delivery/read reports are matched against unique retained protocol context |
| `sds_transfer_result_reason` | string explaining the missing lower-layer evidence |
| `speech_max_age_ms`, `speech_queue_frames` | `120`, `2` |
| `history_recording`, `radio_clock` | `"bounded_nonblocking"`, `"received_downlink_only"` |
| `event_sequence_scope`, `request_id_format` | `"session"`, `"increasing_decimal_u64"` |
| `roles` | array containing `"management"` and `"controller"` |
| `limits` | `{message_bytes:1048576,sessions:16,stages_per_session:1,history_page:100}` |

Read capabilities instead of treating a catalog shape as proof a feature is
implemented. Additive fields can be introduced without changing protocol 1.

`Health` contains all of:

| Field | Shape |
| --- | --- |
| `version`, `host_lifetime` | `1`, string |
| `host` | `{state:"running",uptime_ms:u64}` |
| `storage`, `engine` | `Storage`, `EngineState` |
| `measurements` | `{disk_free_bytes:Measurement,rss_bytes:Measurement,rx_sync:Measurement,rssi_dbfs:Measurement}` |
| `recording` | `{dropped:u64,unknown_tail:boolean,deadline_ms:250,max_observed_delay_ms:u64,max_commit_ms:u64,deadline_overruns:u64}` |
| `resources` | `{management_queue_depth:usize,management_queue_capacity:32,max_sessions:16}` |
| `tetra` | `{registration:RegistrationState?,reason:string?}` |
| `discovery` | `DiscoveryStatus` below |

`Measurement = {value:number|boolean|null,reason:string?,age_ms:u64?}`.
Disk/RSS values are bytes. RSSI is uncalibrated dBFS, not dBm. `rx_sync` is
currently unavailable (`value:null` and an explanation). Do not turn missing
measurements into zero. `initialized_ms` and measurement ages use the host's
monotonic domain, not Android wall time. Neither health nor a software latency
test proves RF timing.

`DiscoveryStatus` always has `state:"disabled"|"starting"|"running"|"error"`,
`reason:string?`, and `service_type:"_magentastation._tcp.local."`.
For an enabled reachable configuration it also has `name:string`,
`authority:string`, `port:u16`, and `tls:boolean`.
Do not require those additional fields when disabled or endpoint selection failed.
`running` means the daemon/registration is active, not that every network
interface can reach the station. `name` is the configured display name, not
necessarily the collision-renamed DNS-SD instance. A runtime discovery error
does not shut down the API. Invalid host configuration is still rejected at
startup; it is not silently repaired.

## Programming operations

| Operation | Arguments | Result |
| --- | --- | --- |
| `config.read` | `{revision:RevisionToken?}`; missing means saved | `ConfigRead` |
| `config.validate` | `{document:StationDocument}` | `Validation` |
| `config.stage` | `{document:StationDocument,base_revision:RevisionToken}` | `Stage` |
| `config.commit` | `{stage_id:string,expected_revision:RevisionToken}` | `{revision:RevisionToken,document:StationDocument}` |
| `config.apply` | `{revision:RevisionToken,allow_disruption:boolean=false}` | `Activation` |
| `config.select_startup` | `{revision:RevisionToken}` | `{boot_selected:RevisionToken}` |
| `engine.start` | `{}` | `Activation` with `state:"applying"` |
| `engine.stop` | `{allow_disruption:boolean=false}` | `{state:"stopping"}` |

`ConfigRead = {revision,document,boot_selected,active,applying,last_good}`:
`revision`, `boot_selected`, and non-null `last_good` are `RevisionToken`;
`document` is `StationDocument`; `active`/`applying` are the same nullable
objects defined for `EngineState`.

`Validation = {valid:boolean,errors:[{path:string,message:string}],
warnings:[string],restart_required:boolean?}`.
Paths currently include `$`, `$host.device`, or `$host.radio_limits`; clients
must also display errors that cannot be attached to a form field.
`valid:false` is a successful validation **result**, not a failed save.
Staging/commit failures instead return `error.code:"validation_failed"` with
`details:{validation:Validation}`.

`Stage = {stage_id:string,base_revision:RevisionToken,
document:StationDocument,validation:Validation,
diff:{changed_paths:[string]},restart_required:boolean?}`.
One stage per session replaces that session's earlier stage. Stages expire
after five minutes, and at most 16 exist. Do not retain a stage across
reconnect. Changed-path lists are bounded to 256 entries and are a UI hint,
not a patch or complete audit trail.

`Activation = {revision:RevisionToken,operation_id:string,
state:"active"|"applying"}`. `"active"` means a metadata-only Apply completed
without restarting the live radio. `"applying"` requires watching status;
it is not a successful radio startup. `engine.start` uses the boot-selected
version and does not quietly use the newest save.

`RevisionToken = {store_id:string,recovery_epoch:string,revision_id:string}`.
Treat the full object as opaque; no ordering or incrementing IDs. Save uses
the expected saved version. A different client's save produces `conflict`,
not last-writer-wins. Save does not select the boot target or restart the
radio. Apply selects the exact supplied saved version. A label-only Apply
updates `active.revision` but leaves `engine_loaded_revision` unchanged.
`ready` is not published until the host has saved initial operator choices
and completed startup bookkeeping.

The radio itself checks calls and pending call attempts before an ordinary
stop/restart. Use `allow_disruption:true` only after a deliberate user action.
A commit can succeed while Apply fails; show **saved, not applied**, retain
the returned version, and retry Apply only after a new explicit decision.
Never silently resave over someone else's newer version.

### Complete programming data

Every programming object and enum is defined in
[MMI_FIELDS](MMI_FIELDS.md#stationdocument). The root is
`{schema_version:2,subscriber:Subscriber,legacy_seeds:LegacySeeds,codeplug:Codeplug}`.
`legacy_seeds` may be omitted and then defaults to no frequency seeds plus
zero/false cell fields. New clients should not author seeds unless needed
for an explicitly supported workflow.

`Subscriber.registration` may be omitted; its defaults are in
`mmi-examples.json.registration_defaults`. All five registration flags default
false, `energy_saving_mode` defaults null, and `class_of_ms` uses the checked
numeric default in that file (`1572960`, hex `0x180060`). `class_of_ms` is an MM capability bitfield,
not PHY output power or subscriber class. ISSI is 1..16777215; subscriber
class is 1..16.

`Codeplug` requires `id`, `home_network`, and `networks`. `folders`,
`talkgroups`, `frequency_lists`, `acquisition`, `scanlists`, `gateways`, and
`legacy.carrier_hints` default to empty arrays. `features` defaults to
`{home_display:null}`. `startup` defaults to
`{attach_talkgroups:[],raw_attach_groups:[],enabled_scanlists:[],
choice:{mode:"programmed",home:{talkgroup:null,folder:null,scanlist:null}}}`.
These are API defaults, not permission to create a station identity when
storage is missing. Contacts and host hardware are not codeplug members.

IDs are stable nonempty keys up to 128 UTF-8 bytes with no control characters
or leading/trailing whitespace.
Keep references by ID, never by display name. Objects within each category
have unique IDs; list references must exist and must not repeat.
Folders, lists, and groups use integer `order` for sorting, with stable-ID
tie breaking. It is storage order, not a radio priority.

The overall programming limit is 768 KiB and 4096 combined network/folder/
talkgroup/frequency-list/scanlist/gateway/carrier-hint objects. Host messages
are limited to 1 MiB, so leave room for the envelope and validation output.
Configured limits may be smaller. The host checks limits again before commit
and Apply; Android-side validation is only helpful feedback.

| Data | Current rules and behavior |
| --- | --- |
| `Network` | MCC 0..1023, MNC 0..16383; home ID must exist. `duplex` is a JSON object with string keys `"0"`..`"7"` and `u32` Hz spacings. Zero is representable; it is not a receive-only flag. Unlisted entries use ETSI defaults for the received band. No global or home fallback for a different network. |
| `Talkgroup` | GSSI 1..16777215; nullable folder ID must exist; a folder deletion must explicitly move or remove its groups. |
| `FrequencySource.List` | `{kind:"list",frequencies_hz:[u32]}`; 1..4096 positive entries; distinct expanded frequencies and per-list/active-union capacity checked against host limits (at most 256). |
| `FrequencySource.Range` | `{kind:"range",band,start_carrier,stop_carrier,step,offsets_hz}`; band 0..8, carriers 0..3999, step positive, start <= stop, offsets drawn from -6250/0/6250/12500 Hz. Expands to received downlink candidates, not a TX permission. |
| `acquisition` | ordered frequency-list IDs; unused lists remain stored and still must fit configured limits. |
| `Scanlist` | ordered, unique talkgroup IDs. A list is not an independent copy of those groups. |
| `StartupChoice` | `{mode:"programmed",home:HomeSelection}` or `{mode:"last_valid",fallback:HomeSelection}`. All home fields nullable/default null. |
| `HomeSelection` | optional talkgroup/folder/scanlist IDs. Explicit talkgroup must fit the supplied folder/list. A folder picks the first group by `(order,id)`, not all groups; a list enables monitoring of its groups. |
| `raw_attach_groups` | legacy-only 24-bit base groups; legacy zero can be preserved with a warning but is not a valid new programmed talkgroup. |
| `Gateway` | stable ID, name/order, `gateway_issi` 1..16777215, optional prefix. External contacts keep their gateway reference even when that gateway is absent from a different program. |
| `priority_hint`, `class_of_usage_hint`, `dwell_ms_hint`, `legacy.carrier_hints` | stored hints; the current runtime does not implement these as independent priorities/timers/overrides. `rx_only_hint` is **not a TX inhibit**. Dwell hint must be positive. |
| `home_display` | nullable `{enabled:boolean,pid:u8}`, SDS protocol ID configuration, not a host-authentication feature. |

## Operator choices

| Operation | Arguments | Result |
| --- | --- | --- |
| `operator.read` | `{}` | `OperatorRecord` |
| `operator.update` | `{expected_version:u64,state:OperatorState}` | `OperatorRecord` with `radio_admission` below |

`OperatorState` defaults to the complete `operator_defaults` object in
`mmi-examples.json`. It has nullable selected talkgroup/contact/folder IDs,
`enabled_scanlists:[string]`, `manual_talkgroups:[string]`, and
`selection_mode:"automatic"|"manual"`. Selected talkgroup and contact are
mutually exclusive. The selected talkgroup is both a TX destination and a
desired receive group. Changing it requests reception on the new group without
removing explicit manual groups or scanlists. Manual groups, the selected
talkgroup and enabled scanlists are combined with programmed base groups within
the host's limit (never more than 63). Duplicate groups count once.
Selection does not prove network affiliation or permission to transmit.

Updates conflict on `expected_version`. Starting/stopping/applying states
reject an update as `busy`. A newly selected external contact must have an
available route. Removing its gateway later does not block unrelated radio
settings or start.

`radio_admission` is either
`{state:"accepted",network_affiliation_confirmed:false}` or
`{state:"pending_next_start",reason:string,network_affiliation_confirmed:false}`.
These are local results, not network acceptance. A saved choice rejected by
a running radio returns an error:
`{code:"busy",message:string,details:{operator:OperatorRecord,intent_saved:true}}`.
Keep the saved record and explain that it did not take effect on the radio.

Accepted current intent survives a child-radio restart within one host run.
A saved-but-rejected choice remains saved and is not overwritten by that
restart's readiness bookkeeping. The running radio can still use the last
accepted intent. Read the saved operator record and current radio state
separately, and retry admission explicitly with the returned record version.
A host restart follows HOME/LAST policy. A deleted contact clears only that
selection, not valid receive groups/lists. No API restores calls, PTT,
registration grants, or uncertain transmissions.

## Shared address book

| Operation | Arguments | Result |
| --- | --- | --- |
| `contacts.list` | `{scope:AddressBookScope?,after:string?,limit:u16?}`; default 100 | `{scope,contacts:[ContactView],next:string?}` |
| `contacts.get` | `{id:string}` | `ContactView` |
| `contacts.save` | `{scope:AddressBookScope,expected_version:u64,contact:Contact}` | `ContactView` |
| `contacts.delete` | `{scope:AddressBookScope,id:string,expected_version:u64}` | `{scope,id,version:u64,deleted:true}` |

`AddressBookScope={store_id:string,recovery_epoch:string}`.
`ContactView={contact:Contact,version:u64,
route_error:{code:"route_unavailable",message:string}?}`.
`Contact={id:string,name:string,callsign:string?,target:ContactTarget}`.
Targets are `{kind:"issi",issi:u32}` or
`{kind:"external",gateway:string,number:string}`. Name is nonblank, up to 256
UTF-8 bytes; callsign up to 128; neither allows control characters. Number
is at most 128 characters and must satisfy the gateway's dial-number rules.
There is no contact `order` field.

Pages are ordered by stable ID, have limits 1..100, and include `next` only
as an `after` value for another page. Pass the original scope on continuation.
There is no server-side search. Search results are incomplete until all
pages have been loaded. The book has at most 4096 live contacts; deletion
frees capacity.

Use expected version 0 for an explicit create; use the exact returned version
for update/delete. Versions are opaque change numbers, not row counters.
Deleted IDs may be created again, with a new version. An old update version
does not match the recreated contact. Never replace the client's stale scope
with a new one and replay a write after restore.

The host emits `contacts.changed {scope,id,version,deleted}` after commit.
Refresh on reconnect, that notice, and programming changes. Preserve dirty
forms and their original versions on conflict. A missing gateway is a read
`route_error`, not a substitute route or permission to delete the contact.
Contact operations do not save/apply programming or restart the radio.

## History and change synchronization

| Operation | Arguments | Result |
| --- | --- | --- |
| `history.sync` | `{}` | `SyncStatus` |
| `history.page` | `{entity:"message"|"call",boundary:PageBoundary?,after:PageKey?,limit:u16?}`; default 50 | `Page<MessageRecord>` or `Page<CallRecord>` |
| `history.changes` | `{cursor:ChangeCursor,limit:u16?}`; default 100 | `Changes` |
| `history.get` | `{entity:"message"|"call",id:string}` | `MessageRecord` or `CallRecord` |
| `history.read` | `{id:string,expected_version:u64,is_read:boolean}` | updated `MessageRecord` |
| `history.delete` | `{entity:"message"|"call",id:string,expected_version:u64}` | deleted `MessageRecord` or `CallRecord` |
| `history.gaps` | `{limit:u16?}`; default 100 | `{gaps:[[id:string,RecordingGap],...]}` |

All page/change/gap limits are 1..100. Full DTOs, including `EventTime`,
`MessageBody`, `CallBody`, cursors, and deleted-record markers, are in the
field reference. `body:null,deleted:true` is a deleted marker, not an empty
message/call. Deletion is version-checked and may return `too_late` for
unresolved work or an active call.

`Entity` also has `"operator"`, `"gap"`, and `"contact"` for the change list.
Those are not accepted by history.page/get/delete. Use `operator.read`,
`history.gaps`, or contacts operations to fetch their current data.

To synchronize: capture `history.sync.head`, read pages separately for
messages/calls using each returned fixed `boundary`, then consume changes
after the captured head. Continue with returned `next` while `has_more`.
For each change fetch current data or remove the ID if `deleted:true`.
An update can occur during paging; the changes pass closes that gap. Do not
replace a newer cached row with an older row version.

`ChangeCursor` and `PageBoundary` carry store and recovery identity.
`resync_required` means discard those cursors and take a new snapshot, not
retry them with edited IDs. Retention can expire an otherwise same-store
cursor. History event sequences and durable cursors are unrelated.

`EventTime={boot_id:string,monotonic_ms:u64,utc_ms:i64?,
clock_quality:"unknown"|"estimated"|"synchronized"}`.
Unknown clock quality means UTC is null. Compare monotonic times only within
the same boot domain; never subtract an Android uptime value. Interruption
across host boots is explicitly marked rather than invented as a measured
call duration.

History body payloads are **packed** bytes, most significant bit first.
Length must be exactly `ceil(bit_length/8)`; unused low bits of the last byte
must be zero. History accepts up to 2047 bits; durable outgoing submission
has the stricter 2023-bit user-data limit below.

## Durable outgoing SDS

| Operation | Arguments | Result |
| --- | --- | --- |
| `messages.submit` | `Submit` below | `MessageRecord` |
| `messages.cancel` | `{id:string}` | `MessageRecord` |
| `messages.attempts` | `{id:string}` | `{attempts:[AttemptRecord]}` |
| `messages.retry` | `{id:string,acknowledge_duplicate_risk:boolean}` | `MessageRecord` |

`Submit={submission_key:SubmissionKey,destination:u32,group:boolean=false,
pid:u8,payload:[u8],bit_length:u32,
delivery_report_request:ReportRequest?}`.
`SubmissionKey={epoch:string,key:string}`: obtain epoch from
`history.sync.submission_epoch`, generate/persist a unique client key.
Key is nonempty, no controls, at most 128 bytes. Destination is 1..16777215,
PID 128..255, user data 0..2023 bits with the exact packed length/tail rule.
Report request is `"None"`, `"Received"`, `"Consumed"` or
`"ReceivedAndConsumed"`; omission/null defaults to none. It is saved with
the message and included in submission identity. Reporting for group
submissions is unsupported; no individual receipt is fabricated for a group.

The host saves a submission before replying. Same epoch/key/content returns
the same message. Same key with different content conflicts. Reconnecting
clients may reconcile a persisted submission key; they must not invent a
new key and silently resend when the outcome is unknown. The station owns an
accepted job even after the MMI disconnects.

`OutboxState` spellings are `queued`, `dispatching`, `admitted`, `local_result`,
`remote_report`, `unknown`, `cancelled`, `admission_rejected`.
Only the existing backend's actual evidence changes state. `admitted`
means local radio processing accepted the request, **not** transmitted or
delivered. The backend still has no correlated local bearer-transfer result.
Actual report observations are matched by destination/reference and, when
present, protocol identifier. Assigned references are persisted before
handoff and are not reused while their attempt context is retained, including
across engine/host restarts. An actual late report can resolve an unknown
attempt. Ambiguous, mismatched or unsupported observations stay unmatched;
SDS-ACK frames are not delivery/read evidence.

`MessageRecord.remote_report` is optional and derives the strongest recorded
remote evidence across the message's attempts: read, delivered or rejected.
It is separate from the current attempt's local outcome. A duplicate delivery
report must not downgrade read. Do not infer delivered/read from a raw
eight-bit reference in a radio event.

Incoming `MessageBody.delivery_report_request` is optional; null/omitted
means legacy intent was not retained. For a new individual message requesting
consumed reporting, `history.read` atomically marks it read and queues one
read receipt. The original protocol identifier/reference/destination are
preserved. The receipt waits for registered service before dispatch.
`MessageRecord.read_receipt` optionally reports its local state, generation,
handle and reason. Admitted receipt state is not proof of transmission.
Duplicate reads and unread/read toggles do not resend it. An explicitly
rejected local admission can be retried with version-checked `history.read`
and `is_read:true`, including after marking the message unread. The read flag
and requeue commit together. Unknown handoffs are never retried this way.

There are 256 report-reference values per destination. Allocation fails
explicitly when retained contexts occupy them all. Explicit
`maintenance.retain` with `close_submission_epoch:true` expires old retry
keys and can prune completed tombstones; unresolved work and messages still
awaiting read reports remain protected. Only retire old contexts when late
reports for them are no longer expected. The radio report has no host epoch.
Deletion and retention check all attempts, not just the latest outcome.
A read or rejection for one retry does not settle an earlier attempt that
still has unknown custody or is waiting for its own read report.

Cancel succeeds only while queued (or already cancelled). After dispatch it
is too late. Retry requires true acknowledgement of duplicate risk and an
eligible final/unknown attempt state; queued/dispatching/admitted/cancelled
jobs cannot simply be retried. At most 16 attempts are stored per job.
`AttemptEvidence` distinguishes `local_admission`, `local_result`, remote
report, reasons, generation string, and optional lower-layer handle.

## Radio key commissioning

These operations use the existing management role and `/ms` connection, not
radio controller commands. See [radio authentication](MS_AUTHENTICATION.md)
for the supported TAA1 subset, local preparation and private record formats.

`RadioKeyScope={host_lifetime:string,generation:u64}` comes from status.
`operation_id` must be a non-nil UUID. Every write requires a stopped engine,
matching boot-selected ITSI, authenticated HTTPS, expected generation and host
lifetime. An explicitly configured trusted-private-link exception additionally
requires `acknowledge_insecure_provisioning:true` on each write.

| Operation | Arguments | Result |
| --- | --- | --- |
| `radio.key.status` | `{}` | `{configured_on_host,commissioning_allowed,reason?,scope?,identity?:{issi,mcc,mnc},record?:Metadata,secure_commissioning?,engine_stopped?}` |
| `radio.key.import` | `{scope:RadioKeyScope,operation_id:string,key:string,acknowledge_replacement:boolean=false,acknowledge_insecure_provisioning:boolean=false}` | `{saved:true,metadata:Metadata,replayed:boolean,requires_engine_start:true}` |
| `radio.key.generate` | `{scope:RadioKeyScope,operation_id:string,acknowledge_replacement:boolean=false,acknowledge_insecure_provisioning:boolean=false}` | import result plus `{generated_key:string|null,key_can_be_read_back:false}` |
| `radio.key.set_enabled` | `{scope:RadioKeyScope,operation_id:string,enabled:boolean,acknowledge_network_key:boolean=false,acknowledge_insecure_provisioning:boolean=false}` | `{saved:true,metadata:Metadata,requires_engine_start:true}` |

`Metadata={format_version:u8,generation:u64,configured:boolean,enabled:boolean,
last_operation:string|null,last_operation_kind:"initialize"|"import"|"generate"|"enable"|null}`.
No status/event/result contains a stored key, key path, key hash or file bytes.
`radio.key.changed` broadcasts `{metadata:Metadata}` only. The first successful
generation response alone contains the new 32-hex-character key. It is not a
hardware non-exportability guarantee.

Import/generation save the key **disabled**. Replacing an existing key requires
`acknowledge_replacement:true`. Enabling requires
`acknowledge_network_key:true` after provisioning the same key in the SwMI.
None of these operations starts/stops the radio or changes ordinary portal
login. A fault with pending automatic retries is not a stopped engine.

The latest operation can be retried immediately with its original scope and
UUID: import must still supply the same key, and enabled-state retry the same
value. Generation replay confirms Save but returns `generated_key:null`.
Other competing/stale edits return `conflict`, never overwrite. A lost
generation response cannot be recovered by retry or status. Never silently
regenerate or enable a key whose matching network value is unknown.

Errors include `busy`, `forbidden`, `confirmation_required`, `conflict`,
`key_store_unavailable`, `key_store_invalid`, `key_store_recovery_required`,
`key_not_configured`, `entropy_unavailable`, and `key_commit_unknown`.
The last means publication may have occurred; reread status and explicitly
confirm the latest operation before any new write. Key-storage errors leave a
healthy SQLite store available. Keys are excluded from configuration exports
and SQLite backups; protect host key files and their recovery copies separately.

## Import, backup, retention, and recovery

| Operation | Arguments | Result |
| --- | --- | --- |
| `maintenance.export` | `{format:"station_json"|"codeplug_json",revision:RevisionToken?}` | `{format,document:StationDocument|PortableCodeplug,revision}` |
| `maintenance.import` | `{format:string,document:json,base_revision:RevisionToken}` | `Stage` plus `{contacts:[Contact],import_warnings:[string],host_device:DeviceConfig?}` |
| `maintenance.backup` | `{}` | `{id:string,bytes:u64}` |
| `maintenance.list_backups` | `{}` | `{backups:[{id:string,bytes:u64}]}` |
| `maintenance.restore` | `{id:string,allow_disruption:boolean=false}` | `{restored:true,heads:Heads,requires_engine_start:true,report_references_quarantined:boolean}` |
| `maintenance.retain` | `RetentionPolicy` | `RetentionOutcome` |
| `store.initialize` | `{document:StationDocument}` | `{heads:Heads,requires_engine_start:true}` |
| `store.initialize_legacy` | `{document:string}` | initialization result plus `{document:StationDocument,contacts:[Contact],warnings:[string],host_device:DeviceConfig?}` |
| `store.finalize_initialization` | `{}` | `{heads:Heads,requires_engine_start:true}` |
| `store.adopt` | `{}` | same result |
| `store.resume_initialization` | `{document:StationDocument}` | same result |
| `store.resume_adoption` | `{}` | same result |
| `store.resume_restore` | `{id:string,allow_disruption:boolean=false}` | restore result |

Export JSON stays document schema 2. Portable codeplug excludes subscriber,
contacts, history, and hardware. Import accepts native `"station_json"` and
`"codeplug_json"` only at version 2; explicit old formats are
`"station_v1_json"` (old full JSON), `"codeplug_v1_json"` (old portable
`{schema_version:1,codeplug}`), and `"legacy_toml"` (TOML string). Older embedded
contacts are returned separately. An import is a stage, not a save, Apply,
contact update, or hardware adoption. Explicitly save reviewed contact rows
with expected version 0 for create-only import and report each conflict.
Address-book file format is `AddressBookDocument={schema_version:1,contacts}`.
There is no bulk contacts import/export RPC: list/row operations are the API.

Backups require a configured backup directory; at most 16 are listed/allowed.
IDs are generated UUIDs, never caller paths. Restore needs the radio stopped
or explicit disruption approval, changes recovery/submission identity,
clears stages, blocks uncertain sends from replaying, and does not start RF.
Clients must refetch status/programming/book/history scope and not rewrite
stale requests into the new recovery epoch.
The host validates backup identity and schema before releasing the current
store or stopping the radio. An invalid backup returns `invalid_request`
without disabling a healthy store. Failure after restore has begun keeps
the recovery fence; it is not permission to reopen an unrelated dataset.

`RetentionPolicy.close_submission_epoch` defaults false. Closing it is an
explicit maintenance choice, not an automatic retry or reset. Restore
quarantines old receipt handoffs and does not generate new read receipts for
restored incoming references. Retired reference guards prevent reuse and
exclude restored attempts from new report matching for those slots. When
`report_references_quarantined` is true, all report references are blocked;
show this recovery warning instead of promising report-enabled sends.
Database format 4 is required; migrate older
formats offline with a protected backup. Historical rows without retained
report intent remain unknown rather than generating guessed receipts.

Retention policy fields: `keep_read_messages` and `keep_ended_calls` each
0..10000, `journal_entries` 1..20000. It affects eligible read/resolved messages
and ended calls, not unread or uncertain jobs. Returned
`RetentionOutcome={messages_tombstoned:u32,calls_tombstoned:u32,
tombstones_pruned:u32,expired_cursors_before:i64}`.
Storage bounds also include 10000 messages/64 MiB payloads, 10000 calls,
20000 journal entries, and 1024 recording gaps. Full storage produces an
explicit error, not automatic loss of user data.

Initialization, adoption, and resume operations are administrator recovery
actions, not a normal Android reconnect sequence. Missing/corrupt storage is
not proof the station is new. Never show an automatic reset, create an
identity, or call these operations merely because config.read failed.
Existing database/binding files are not silently replaced by initialization.
Schema migration is an explicit **offline local CLI** operation with a backup;
there is no remote migrate RPC.

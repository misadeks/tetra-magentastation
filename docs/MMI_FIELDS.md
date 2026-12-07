# MMI field reference

Generated from the actual Serde declarations. Do not edit by hand.
Read [MMI_PROTOCOL.md](MMI_PROTOCOL.md) first for accepted operations and narrower runtime limits.
This defines JSON fields, not on-air TETRA bit layouts.

`u8`=0..255; `u16`=0..65535; `u32`=0..4294967295; `u64`=0..18446744073709551615.
`i16`, `i32`, `i64` are signed 16/32/64-bit integers. `usize` is a nonnegative host-sized integer;
use the smaller operation limits, not the host word size. `number` is finite JSON numeric data.
`json` means a dynamic JSON value whose concrete operation shape is defined in the protocol guide.
Keep 64-bit values exact (Kotlin Long where in range; arbitrary precision for full unsigned values).
Object map keys are JSON strings, even for numeric indices. Arrays of u8 are numbers, not Base64.

An enum with no tag uses `"UnitVariant"`, `{"Variant":value}` for one unnamed field,
`{"Variant":[...]}` for multiple unnamed fields, or `{"Variant":{...fields...}}` for named fields.
An enum with a tag puts the named variant in that field, next to its named fields.
Null fields are normally emitted; the Output column identifies exceptions.
Type defaults are described in [MMI_MANAGEMENT.md](MMI_MANAGEMENT.md); don't substitute null for non-null defaults.

## AccessPriority

Encoding: external variant name. Unknown object fields: ignore.

### AccessPriority.LowPriority

Shape: unit.

### AccessPriority.HighPriority

Shape: unit.

### AccessPriority.EmergencyPriority

Shape: unit.

## AddressBookDocument

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `schema_version` | `u32` | no | present |
| `contacts` | `array<Contact>` | no | present |

## AddressBookPage

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `AddressBookScope` | no | present |
| `contacts` | `array<ContactRecord>` | no | present |
| `next` | `string or null` | yes; null | present |

## AddressBookScope

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `store_id` | `string` | no | present |
| `recovery_epoch` | `string` | no | present |

## ApiError

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `code` | `string` | no | present |
| `message` | `string` | no | present |
| `details` | `json or null` | yes; null | omitted when `Option::is_none` |

## ApplyArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `revision` | `RevisionToken` | no | present |
| `allow_disruption` | `boolean` | yes; type default | present |

## AreaSelection

Encoding: external variant name. Unknown object fields: ignore.

### AreaSelection.AreaNotDefined

Shape: unit.

### AreaSelection.Area1

Shape: unit.

### AreaSelection.Area2

Shape: unit.

### AreaSelection.Area3

Shape: unit.

### AreaSelection.Area4

Shape: unit.

### AreaSelection.Area5

Shape: unit.

### AreaSelection.Area6

Shape: unit.

### AreaSelection.Area7

Shape: unit.

### AreaSelection.Area8

Shape: unit.

### AreaSelection.Area9

Shape: unit.

### AreaSelection.Area10

Shape: unit.

### AreaSelection.Area11

Shape: unit.

### AreaSelection.Area12

Shape: unit.

### AreaSelection.Area13

Shape: unit.

### AreaSelection.Area14

Shape: unit.

### AreaSelection.AllAreasInThisSystem

Shape: unit.

## AttemptEvidence

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `observed` | `EventTime` | no | present |
| `engine_generation` | `string` | no | present |
| `local_handle` | `u64 or null` | yes; null | present |
| `local_admission` | `boolean or null` | yes; null | present |
| `admission_reason` | `string or null` | yes; null | present |
| `uncertainty_reason` | `string or null` | yes; null | present |
| `remote_reference` | `u8 or null` | yes; null | present |
| `remote_peer` | `u32 or null` | yes; type default | omitted when `Option::is_none` |
| `remote_protocol` | `u8 or null` | yes; type default | omitted when `Option::is_none` |
| `local_result` | `LocalTransferResult or null` | yes; null | present |
| `remote_report` | `RemoteReport or null` | yes; null | present |

## AttemptRecord

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `message_id` | `string` | no | present |
| `state` | `OutboxState` | no | present |
| `evidence` | `AttemptEvidence` | no | present |

## CallAmalgamation

Encoding: external variant name. Unknown object fields: ignore.

### CallAmalgamation.CallNotAmalgamated

Shape: unit.

### CallAmalgamation.CallAmalgamated

Shape: unit.

## CallBody

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `direction` | `Direction` | no | present |
| `kind` | `CallKind` | no | present |
| `peer` | `u32 or null` | yes; null | present |
| `group` | `u32 or null` | yes; null | present |
| `started` | `EventTime` | no | present |
| `connected` | `EventTime or null` | yes; null | present |
| `ended` | `EventTime or null` | yes; null | present |
| `end_reason` | `string or null` | yes; null | present |
| `interrupted` | `boolean` | no | present |
| `live_call_id` | `u16 or null` | yes; null | present |
| `engine_generation` | `string or null` | yes; null | present |

## CallKind

Encoding: external variant name. Unknown object fields: ignore.

### CallKind.group

Shape: unit.

### CallKind.private

Shape: unit.

### CallKind.external

Shape: unit.

### CallKind.unknown

Shape: unit.

## CallKindWire

Encoding: external variant name. Unknown object fields: ignore.

### CallKindWire.Individual

Shape: unit.

### CallKindWire.Group

Shape: unit.

### CallKindWire.AcknowledgedGroup

Shape: unit.

### CallKindWire.Broadcast

Shape: unit.

## CallOwnership

Encoding: external variant name. Unknown object fields: ignore.

### CallOwnership.ACallOwner

Shape: unit.

### CallOwnership.NotACallOwner

Shape: unit.

## CallPriority

Encoding: external variant name. Unknown object fields: ignore.

### CallPriority.PriorityNotDefined

Shape: unit.

### CallPriority.LowestPriority

Shape: unit.

### CallPriority.Priority2

Shape: unit.

### CallPriority.Priority3

Shape: unit.

### CallPriority.Priority4

Shape: unit.

### CallPriority.Priority5

Shape: unit.

### CallPriority.Priority6

Shape: unit.

### CallPriority.HighestNonPreEmptivePriority

Shape: unit.

### CallPriority.LowestPreEmptivePriority

Shape: unit.

### CallPriority.PreEmptivePriority9

Shape: unit.

### CallPriority.PreEmptivePriority10

Shape: unit.

### CallPriority.PreEmptivePriority11

Shape: unit.

### CallPriority.PreEmptivePriority12

Shape: unit.

### CallPriority.PreEmptivePriority13

Shape: unit.

### CallPriority.SecondHighestPreEmptivePriority

Shape: unit.

### CallPriority.EmergencyPreEmptivePriority

Shape: unit.

## CallQueued

Encoding: external variant name. Unknown object fields: ignore.

### CallQueued.CallIsNotQueued

Shape: unit.

### CallQueued.CallIsQueued

Shape: unit.

## CallRecord

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `sequence` | `i64` | no | present |
| `version` | `u64` | no | present |
| `body` | `CallBody or null` | yes; null | present |
| `deleted` | `boolean` | no | present |

## CallSnapshot

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `state` | `CallStateWire` | no | present |
| `kind` | `CallKindWire` | no | present |
| `basic_service` | `TnccBasicServiceInformation or null` | yes; null | present |
| `called_party_ssi` | `u32 or null` | yes; null | present |
| `calling_party_ssi` | `u32 or null` | yes; null | present |
| `current_speaker_ssi` | `u32 or null` | yes; null | present |
| `floor` | `FloorWire` | no | present |
| `transmission_request_allowed` | `boolean` | no | present |
| `pending_tx_request` | `boolean` | no | present |
| `receive_active` | `boolean` | no | present |
| `transmit_active` | `boolean` | no | present |
| `duplex` | `boolean` | no | present |

## CallStateWire

Encoding: external variant name. Unknown object fields: ignore.

### CallStateWire.Idle

Shape: unit.

### CallStateWire.MoCallSetup

Shape: unit.

### CallStateWire.MtCallSetup

Shape: unit.

### CallStateWire.CallActive

Shape: unit.

### CallStateWire.Wait

Shape: unit.

### CallStateWire.Restore

Shape: unit.

### CallStateWire.Disconnect

Shape: unit.

### CallStateWire.Release

Shape: unit.

## CallStatus

Encoding: external variant name. Unknown object fields: ignore.

### CallStatus.CallStatusUnknown

Shape: unit.

### CallStatus.CallIsProgressing

Shape: unit.

### CallStatus.CallIsQueued

Shape: unit.

### CallStatus.RequestedSubscriberIsPaged

Shape: unit.

### CallStatus.CallContinue

Shape: unit.

### CallStatus.HangTimerHasExpired

Shape: unit.

## CallTimeout

Encoding: external variant name. Unknown object fields: ignore.

### CallTimeout.Infinite

Shape: unit.

### CallTimeout.Value1

Shape: unit.

### CallTimeout.Value2

Shape: unit.

### CallTimeout.Value3

Shape: unit.

### CallTimeout.Value4

Shape: unit.

### CallTimeout.Value5

Shape: unit.

### CallTimeout.Value6

Shape: unit.

### CallTimeout.Value7

Shape: unit.

### CallTimeout.Value8

Shape: unit.

### CallTimeout.Value9

Shape: unit.

### CallTimeout.Value10

Shape: unit.

### CallTimeout.Value11

Shape: unit.

### CallTimeout.Value12

Shape: unit.

### CallTimeout.Value13

Shape: unit.

### CallTimeout.Value14

Shape: unit.

### CallTimeout.Value15

Shape: unit.

## CallTimeoutSetupPhase

Encoding: external variant name. Unknown object fields: ignore.

### CallTimeoutSetupPhase.PreDefined

Shape: unit.

### CallTimeoutSetupPhase.Value1

Shape: unit.

### CallTimeoutSetupPhase.Value2

Shape: unit.

### CallTimeoutSetupPhase.Value3

Shape: unit.

### CallTimeoutSetupPhase.Value4

Shape: unit.

### CallTimeoutSetupPhase.Value5

Shape: unit.

### CallTimeoutSetupPhase.Value6

Shape: unit.

### CallTimeoutSetupPhase.Value7

Shape: unit.

## CalledPartyTypeIdentifier

Encoding: external variant name. Unknown object fields: ignore.

### CalledPartyTypeIdentifier.Sna

Shape: unit.

### CalledPartyTypeIdentifier.Ssi

Shape: unit.

### CalledPartyTypeIdentifier.Tsi

Shape: unit.

## CarrierHint

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |
| `band` | `u8` | no | present |
| `carrier` | `u16` | no | present |
| `offset_hz` | `i16` | no | present |
| `colour_code` | `u8 or null` | yes; null | present |
| `duplex_index` | `u8 or null` | yes; null | present |
| `custom_duplex_spacing` | `u32 or null` | yes; null | present |
| `rx_only_hint` | `boolean` | no | present |

## CellLoad

Encoding: external variant name. Unknown object fields: ignore.

### CellLoad.CellLoadUnknown

Shape: unit.

### CellLoad.LowCellLoadForCa

Shape: unit.

### CellLoad.MediumCellLoadForCa

Shape: unit.

### CellLoad.HighCellLoadForCa

Shape: unit.

### CellLoad.CellLoadInformationIsNotAvailableForCa

Shape: unit.

### CellLoad.LowTchLoadDa

Shape: unit.

### CellLoad.Reserved

Shape: unit.

### CellLoad.HighTchLoadDa

Shape: unit.

### CellLoad.CellLoadInformationIsNotAvailableForTchInDa

Shape: unit.

### CellLoad.LowPdchLoadDa

Shape: unit.

### CellLoad.HighPdchLoadDa

Shape: unit.

### CellLoad.CellLoadInformationIsNotAvailableForPdchInDa

Shape: unit.

### CellLoad.LowCchSdsLoadDa

Shape: unit.

### CellLoad.HighCchSdsLoadDa

Shape: unit.

### CellLoad.CellLoadInformationIsNotAvailableForCchSdsInDa

Shape: unit.

## CellSeed

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `main_carrier` | `u16` | yes; type default | present |
| `band` | `u8` | yes; type default | present |
| `offset_hz` | `i16` | yes; type default | present |
| `duplex_index` | `u8` | yes; type default | present |
| `custom_duplex_spacing` | `u32 or null` | yes; type default | present |
| `reverse_operation` | `boolean` | yes; type default | present |
| `location_area` | `u16` | yes; type default | present |
| `colour_code` | `u8` | yes; type default | present |

## CellType

Encoding: external variant name. Unknown object fields: ignore.

### CellType.CaCell

Shape: unit.

### CellType.DaCell

Shape: unit.

## CfgMmRegistration

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `class_of_ms` | `u32` | yes; type default | present |
| `initial_class_of_ms` | `boolean` | yes; type default | present |
| `initial_ssi` | `boolean` | yes; type default | present |
| `initial_mni` | `boolean` | yes; type default | present |
| `initial_groups` | `boolean` | yes; type default | present |
| `request_to_append_la` | `boolean` | yes; type default | present |
| `energy_saving_mode` | `u8 or null` | yes; type default | present |

## Change

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `sequence` | `i64` | no | present |
| `entity` | `Entity` | no | present |
| `id` | `string` | no | present |
| `version` | `u64` | no | present |
| `deleted` | `boolean` | no | present |

## ChangeCursor

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `store_id` | `string` | no | present |
| `recovery_epoch` | `string` | no | present |
| `sequence` | `i64` | no | present |

## Changes

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `entries` | `array<Change>` | no | present |
| `next` | `ChangeCursor` | no | present |
| `has_more` | `boolean` | no | present |
| `lower_cursor` | `ChangeCursor` | no | present |
| `head_cursor` | `ChangeCursor` | no | present |

## CircuitModeService

Encoding: external variant name. Unknown object fields: ignore.

### CircuitModeService.DataService

Shape: unit.

### CircuitModeService.SpeechService

Shape: unit.

## ClassOfUsage

Encoding: external variant name. Unknown object fields: ignore.

### ClassOfUsage.ClassOfUsage1

Shape: unit.

### ClassOfUsage.ClassOfUsage2

Shape: unit.

### ClassOfUsage.ClassOfUsage3

Shape: unit.

### ClassOfUsage.ClassOfUsage4

Shape: unit.

### ClassOfUsage.ClassOfUsage5

Shape: unit.

### ClassOfUsage.ClassOfUsage6

Shape: unit.

### ClassOfUsage.ClassOfUsage7

Shape: unit.

### ClassOfUsage.ClassOfUsage8

Shape: unit.

## ClientFrame

Encoding: internal tag `type`. Unknown object fields: reject.

### ClientFrame.hello

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `version` | `u16` | no | present |
| `token` | `string or null` | yes; null | present |
| `roles` | `array<Role>` | no | present |

### ClientFrame.request

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `id` | `string` | no | present |
| `op` | `string` | no | present |
| `args` | `json` | yes; `{}` | present |

### ClientFrame.speech

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `engine_generation` | `u64` | no | present |
| `lease` | `u64` | no | present |
| `payload` | `ControlCommand` | no | present |

## ClirControl

Encoding: external variant name. Unknown object fields: ignore.

### ClirControl.NotImplementedOrUseDefaultMode

Shape: unit.

### ClirControl.PresentationNotRestricted

Shape: unit.

### ClirControl.PresentationRestricted

Shape: unit.

## ClockQuality

Encoding: external variant name. Unknown object fields: ignore.

### ClockQuality.unknown

Shape: unit.

### ClockQuality.estimated

Shape: unit.

### ClockQuality.synchronized

Shape: unit.

## Codeplug

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `home_network` | `string` | no | present |
| `networks` | `array<Network>` | no | present |
| `folders` | `array<Folder>` | yes; type default | present |
| `talkgroups` | `array<Talkgroup>` | yes; type default | present |
| `frequency_lists` | `array<FrequencyList>` | yes; type default | present |
| `acquisition` | `array<string>` | yes; type default | present |
| `scanlists` | `array<Scanlist>` | yes; type default | present |
| `startup` | `Startup` | yes; type default | present |
| `gateways` | `array<Gateway>` | yes; type default | present |
| `features` | `Features` | yes; type default | present |
| `legacy` | `LegacyHints` | yes; type default | present |

## CommandArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `engine_generation` | `u64` | no | present |
| `lease` | `u64` | no | present |
| `payload` | `ControlCommand` | no | present |

## CommunicationType

Encoding: external variant name. Unknown object fields: ignore.

### CommunicationType.PointToPoint

Shape: unit.

### CommunicationType.PointToMultipoint

Shape: unit.

### CommunicationType.PointToMultipointAcknowledged

Shape: unit.

### CommunicationType.Broadcast

Shape: unit.

## Contact

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `callsign` | `string or null` | yes; null | present |
| `target` | `ContactTarget` | no | present |

## ContactRecord

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `contact` | `Contact` | no | present |
| `version` | `u64` | no | present |

## ContactTarget

Encoding: internal tag `kind`. Unknown object fields: reject.

### ContactTarget.issi

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |

### ContactTarget.external

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `gateway` | `string` | no | present |
| `number` | `string` | no | present |

## ControlCommand

Encoding: external variant name. Unknown object fields: reject.

### ControlCommand.SendSds

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `source_ssi` | `u32` | no | present |
| `dest_ssi` | `u32` | no | present |
| `dest_is_group` | `boolean` | no | present |
| `len_bits` | `u16` | no | present |
| `payload` | `array<u8>` | no | present |

### ControlCommand.CommandA

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `parameter` | `u32` | no | present |

### ControlCommand.TestCmdB

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `source_ssi` | `u32` | no | present |
| `is_group` | `boolean` | no | present |
| `payload` | `array<u8>` | no | present |

### ControlCommand.TnmmRegistration

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnmmRegistrationRequest` | no | present |

### ControlCommand.TnmmDeregistration

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnmmDeregistrationRequest` | no | present |

### ControlCommand.TnmmAttachDetachGroupIdentity

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnmmAttachDetachGroupIdentityRequest` | no | present |

### ControlCommand.TnmmStatus

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnmmStatusRequest` | no | present |

### ControlCommand.TnmmEnergySaving

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnmmEnergySavingRequest` | no | present |

### ControlCommand.TnccSetup

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnccSetupRequest` | no | present |

### ControlCommand.TnccSetupResponse

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `call_identifier` | `u16` | no | present |
| `response` | `TnccSetupResponse` | no | present |

### ControlCommand.TnccComplete

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `call_identifier` | `u16` | no | present |
| `request` | `TnccCompleteRequest` | no | present |

### ControlCommand.TnccTx

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `call_identifier` | `u16` | no | present |
| `request` | `TnccTxRequest` | no | present |

### ControlCommand.TnccDtmf

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `call_identifier` | `u16` | no | present |
| `request` | `TnccDtmfRequest` | no | present |

### ControlCommand.TnccRelease

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `call_identifier` | `u16` | no | present |
| `request` | `TnccReleaseRequest` | no | present |

### ControlCommand.TnsdsUnitdata

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnsdsUnitdataRequest` | no | present |

### ControlCommand.TnsdsStatus

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnsdsStatusRequest` | no | present |

### ControlCommand.TnsdsSendMessage

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnsdsMessageRequest` | no | present |

### ControlCommand.TnsdsSendReport

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnsdsReportRequest` | no | present |

### ControlCommand.TnsdsCancel

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `request` | `TnsdsCancelRequest` | no | present |

### ControlCommand.MsUplinkSpeech

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `frame_bits` | `u16` | no | present |
| `data` | `array<u8>` | no | present |

### ControlCommand.Management

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `ManagementCommand` | no | present |

## ControlResponse

Encoding: external variant name. Unknown object fields: ignore.

### ControlResponse.CommandAResponse

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `result` | `u32` | no | present |

### ControlResponse.SendSdsResponse

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `success` | `boolean` | no | present |

### ControlResponse.TnmmAck

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `accepted` | `boolean` | no | present |
| `detail` | `string or null` | yes; null | present |

### ControlResponse.TnccAck

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `accepted` | `boolean` | no | present |
| `detail` | `string or null` | yes; null | present |

### ControlResponse.TnsdsAck

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `accepted` | `boolean` | no | present |
| `detail` | `string or null` | yes; null | present |

### ControlResponse.Management

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `ManagementResponse` | no | present |

## DataCallCapacity

Encoding: external variant name. Unknown object fields: ignore.

### DataCallCapacity.OneTimeSlot

Shape: unit.

### DataCallCapacity.TwoTimeSlots

Shape: unit.

### DataCallCapacity.ThreeTimeSlots

Shape: unit.

### DataCallCapacity.FourTimeSlots

Shape: unit.

## DataService

Encoding: external variant name. Unknown object fields: ignore.

### DataService.Unprotected72KbitsNoInterleaving

Shape: unit.

### DataService.LowProtection48KbitsShortInterleavingDepth1

Shape: unit.

### DataService.LowProtection48KbitsMediumInterleavingDepth4

Shape: unit.

### DataService.LowProtection48KbitsLongInterleavingDepth8

Shape: unit.

### DataService.HighProtection24KbitsShortInterleavingDepth1

Shape: unit.

### DataService.HighProtection24KbitsMediumInterleavingDepth4

Shape: unit.

### DataService.HighProtection24KbitsLongInterleavingDepth8

Shape: unit.

## DeliveryReportRequest

Encoding: external variant name. Unknown object fields: ignore.

### DeliveryReportRequest.None

Shape: unit.

### DeliveryReportRequest.Received

Shape: unit.

### DeliveryReportRequest.Consumed

Shape: unit.

### DeliveryReportRequest.ReceivedAndConsumed

Shape: unit.

## DeviceConfig

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `backend` | `PhyBackend` | no | present |
| `soapysdr` | `SoapyDevice or null` | yes; null | present |

## DirectMode

Encoding: external variant name. Unknown object fields: ignore.

### DirectMode.StartOfDirectModeOperation

Shape: unit.

## Direction

Encoding: external variant name. Unknown object fields: ignore.

### Direction.incoming

Shape: unit.

### Direction.outgoing

Shape: unit.

## DisableStatus

Encoding: external variant name. Unknown object fields: ignore.

### DisableStatus.Enabled

Shape: unit.

### DisableStatus.TemporaryDisabled

Shape: unit.

### DisableStatus.PermanentlyDisabled

Shape: unit.

## DisconnectCause

Encoding: external variant name. Unknown object fields: ignore.

### DisconnectCause.CauseNotDefinedOrUnknown

Shape: unit.

### DisconnectCause.UserRequestedDisconnection

Shape: unit.

### DisconnectCause.NonCallOwnerRequestedDisconnection

Shape: unit.

### DisconnectCause.CalledPartyBusy

Shape: unit.

### DisconnectCause.CalledPartyNotReachable

Shape: unit.

### DisconnectCause.CalledPartyDoesNotSupportEncryption

Shape: unit.

### DisconnectCause.CongestionInInfrastructure

Shape: unit.

### DisconnectCause.NotAllowedTrafficCase

Shape: unit.

### DisconnectCause.IncompatibleTrafficCase

Shape: unit.

### DisconnectCause.RequestedServiceNotAvailable

Shape: unit.

### DisconnectCause.PreEmptiveUseOfResource

Shape: unit.

### DisconnectCause.InvalidCallIdentifier

Shape: unit.

### DisconnectCause.CallRejectedByTheCalledParty

Shape: unit.

### DisconnectCause.NoIdleCcEntity

Shape: unit.

### DisconnectCause.ExpiryOfTimer

Shape: unit.

### DisconnectCause.SwmiRequestedDisconnection

Shape: unit.

### DisconnectCause.AcknowledgedServiceNotCompleted

Shape: unit.

### DisconnectCause.LossOfResources

Shape: unit.

### DisconnectCause.UsageMarkerFailure

Shape: unit.

### DisconnectCause.CalledPartyRequiresEncryption

Shape: unit.

### DisconnectCause.ConcurrentSetUpNotSupported

Shape: unit.

### DisconnectCause.CalledPartyIsUnderTheSameDmGateOfTheCallingParty

Shape: unit.

## DisconnectStatus

Encoding: external variant name. Unknown object fields: ignore.

### DisconnectStatus.DisconnectionSuccessful

Shape: unit.

### DisconnectStatus.DisconnectionUnsuccessfulTheUserIsReleasedFromTheCall

Shape: unit.

### DisconnectStatus.DisconnectionUnsuccessfulNotTheCallOwnerTheUserIsReleasedFromTheCall

Shape: unit.

### DisconnectStatus.DisconnectionUnsuccessfulUserNotAuthorizedTheUserIsReleasedFromTheCall

Shape: unit.

### DisconnectStatus.TheUserIsReleasedFromTheCall

Shape: unit.

## DisconnectType

Encoding: external variant name. Unknown object fields: ignore.

### DisconnectType.DisconnectCall

Shape: unit.

### DisconnectType.LeaveCallWithoutDisconnection

Shape: unit.

### DisconnectType.LeaveCallTemporarily

Shape: unit.

## DocumentArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `document` | `StationDocument` | no | present |

## DtmfDigit

Encoding: external variant name. Unknown object fields: ignore.

### DtmfDigit.Digit0

Shape: unit.

### DtmfDigit.Digit1

Shape: unit.

### DtmfDigit.Digit2

Shape: unit.

### DtmfDigit.Digit3

Shape: unit.

### DtmfDigit.Digit4

Shape: unit.

### DtmfDigit.Digit5

Shape: unit.

### DtmfDigit.Digit6

Shape: unit.

### DtmfDigit.Digit7

Shape: unit.

### DtmfDigit.Digit8

Shape: unit.

### DtmfDigit.Digit9

Shape: unit.

### DtmfDigit.DigitStar

Shape: unit.

### DtmfDigit.DigitHash

Shape: unit.

### DtmfDigit.DigitA

Shape: unit.

### DtmfDigit.DigitB

Shape: unit.

### DtmfDigit.DigitC

Shape: unit.

### DtmfDigit.DigitD

Shape: unit.

## DtmfResult

Encoding: external variant name. Unknown object fields: ignore.

### DtmfResult.DtmfNotSupported

Shape: unit.

### DtmfResult.DtmfNotSubscribed

Shape: unit.

## DtmfToneDelimiter

Encoding: external variant name. Unknown object fields: ignore.

### DtmfToneDelimiter.Dtmf

Shape: unit.

### DtmfToneDelimiter.ToneEnd

Shape: unit.

## DualWatch

Encoding: external variant name. Unknown object fields: ignore.

### DualWatch.StartingDualWatchMode

Shape: unit.

### DualWatch.ModifyOrResumeDualWatchMode

Shape: unit.

### DualWatch.DualWatchModeAccepted

Shape: unit.

### DualWatch.DualWatchModeRejected

Shape: unit.

### DualWatch.DualWatchModeNotSupported

Shape: unit.

### DualWatch.TerminatingDualWatchMode

Shape: unit.

### DualWatch.TerminatingDualWatchModeResponse

Shape: unit.

### DualWatch.DualWatchEnergyEconomyGroupChangedBySwmi

Shape: unit.

### DualWatch.DualWatchModeTerminatedBySwmi

Shape: unit.

## Empty

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |

## EnableRadioKeyArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `RadioKeyScope` | no | present |
| `operation_id` | `string` | no | present |
| `enabled` | `boolean` | no | present |
| `acknowledge_network_key` | `boolean` | yes; type default | present |
| `acknowledge_insecure_provisioning` | `boolean` | yes; type default | present |

## EncryptionFlag

Encoding: external variant name. Unknown object fields: ignore.

### EncryptionFlag.ClearEndToEndTransmission

Shape: unit.

### EncryptionFlag.EncryptedEndToEndTransmission

Shape: unit.

## EnergyEconomyMode

Encoding: external variant name. Unknown object fields: ignore.

### EnergyEconomyMode.StayAlive

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode1

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode2

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode3

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode4

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode5

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode6

Shape: unit.

### EnergyEconomyMode.EnergyEconomyMode7

Shape: unit.

## EnergyEconomyModeStatus

Encoding: external variant name. Unknown object fields: ignore.

### EnergyEconomyModeStatus.Accepted

Shape: unit.

### EnergyEconomyModeStatus.Rejected

Shape: unit.

## EngineState

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `state` | `string` | no | present |
| `generation` | `u64` | no | present |
| `process_id` | `u32 or null` | yes; null | present |
| `reason` | `string or null` | yes; null | present |
| `active` | `json or null` | yes; null | present |
| `applying` | `json or null` | yes; null | present |
| `backend` | `string or null` | yes; null | present |
| `runtime` | `json or null` | yes; null | present |
| `calls` | `array<json>` | no | present |
| `pending_originations` | `usize` | no | present |
| `restarts` | `u32` | no | present |
| `last_observation_ms` | `u64 or null` | yes; null | present |
| `last_active` | `json or null` | yes; null | present |
| `operator_state` | `json or null` | yes; null | present |
| `warnings` | `array<string>` | no | present |

## Entity

Encoding: external variant name. Unknown object fields: ignore.

### Entity.message

Shape: unit.

### Entity.call

Shape: unit.

### Entity.operator

Shape: unit.

### Entity.gap

Shape: unit.

### Entity.contact

Shape: unit.

## EventTime

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `boot_id` | `string` | no | present |
| `monotonic_ms` | `u64` | no | present |
| `utc_ms` | `i64 or null` | yes; null | present |
| `clock_quality` | `ClockQuality` | no | present |

## Features

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `home_display` | `HomeDisplay or null` | yes; type default | present |

## FloorWire

Encoding: external variant name. Unknown object fields: ignore.

### FloorWire.None

Shape: unit.

### FloorWire.GrantedSelf

Shape: unit.

### FloorWire.RequestQueued

Shape: unit.

### FloorWire.GrantedOther

Shape: unit.

### FloorWire.Waiting

Shape: unit.

### FloorWire.Interrupted

Shape: unit.

## Folder

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |

## FrequencyList

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |
| `source` | `FrequencySource` | no | present |
| `dwell_ms_hint` | `u32` | no | present |

## FrequencySource

Encoding: internal tag `kind`. Unknown object fields: reject.

### FrequencySource.list

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `frequencies_hz` | `array<u32>` | no | present |

### FrequencySource.range

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `band` | `u8` | no | present |
| `start_carrier` | `u16` | no | present |
| `stop_carrier` | `u16` | no | present |
| `step` | `u16` | no | present |
| `offsets_hz` | `array<i16>` | no | present |

## Gateway

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |
| `gateway_issi` | `u32` | no | present |
| `prefix` | `string or null` | yes; null | present |

## GenerateRadioKeyArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `RadioKeyScope` | no | present |
| `operation_id` | `string` | no | present |
| `acknowledge_replacement` | `boolean` | yes; type default | present |
| `acknowledge_insecure_provisioning` | `boolean` | yes; type default | present |

## GroupIdentity

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `gtsi` | `u64` | no | present |
| `group_identity_attach_detach_type_identifier` | `GroupIdentityAttachDetachTypeIdentifier` | no | present |
| `group_identity_lifetime` | `GroupIdentityLifetime or null` | yes; null | present |
| `class_of_usage` | `ClassOfUsage or null` | yes; null | present |
| `group_identity_detachment_reason` | `GroupIdentityDetachment or null` | yes; null | present |

## GroupIdentityAttachDetachMode

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityAttachDetachMode.Amendment

Shape: unit.

### GroupIdentityAttachDetachMode.DetachTheCurrentlyActiveGroupIdentities

Shape: unit.

## GroupIdentityAttachDetachTypeIdentifier

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityAttachDetachTypeIdentifier.Attachment

Shape: unit.

### GroupIdentityAttachDetachTypeIdentifier.Detachment

Shape: unit.

## GroupIdentityDetachment

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityDetachment.PermanentlyDetached

Shape: unit.

### GroupIdentityDetachment.Temporary1Detached

Shape: unit.

### GroupIdentityDetachment.Temporary2Detached

Shape: unit.

### GroupIdentityDetachment.UnknownGroupIdentity

Shape: unit.

## GroupIdentityDetachmentRequest

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityDetachmentRequest.UserInitiatedDetachment

Shape: unit.

## GroupIdentityLifetime

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityLifetime.PermanentAttachmentNotNeeded

Shape: unit.

### GroupIdentityLifetime.AttachmentNeededForNextItsiAttach

Shape: unit.

### GroupIdentityLifetime.AttachmentNotAllowedAfterNextItsiAttach

Shape: unit.

### GroupIdentityLifetime.AttachmentNeededForNextLocationUpdate

Shape: unit.

## GroupIdentityReport

Encoding: external variant name. Unknown object fields: ignore.

### GroupIdentityReport.ReportRequested

Shape: unit.

### GroupIdentityReport.ReportNotRequested

Shape: unit.

## GroupIdentityRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `gtsi` | `u64` | no | present |
| `group_identity_attach_detach_type_identifier` | `GroupIdentityAttachDetachTypeIdentifier` | no | present |
| `class_of_usage` | `ClassOfUsage or null` | yes; null | present |
| `group_identity_detachment_request` | `GroupIdentityDetachmentRequest or null` | yes; null | present |

## Heads

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `saved` | `RevisionToken` | no | present |
| `boot_selected` | `RevisionToken` | no | present |
| `last_good` | `RevisionToken or null` | yes; null | present |

## HomeDisplay

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `enabled` | `boolean` | no | present |
| `pid` | `u8` | no | present |

## HomeSelection

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `talkgroup` | `string or null` | yes; type default | present |
| `folder` | `string or null` | yes; type default | present |
| `scanlist` | `string or null` | yes; type default | present |

## HookMethodSelection

Encoding: external variant name. Unknown object fields: ignore.

### HookMethodSelection.NoHookSignallingDirectThroughConnect

Shape: unit.

### HookMethodSelection.HookOnHookOffSignallingOrCallAcceptanceSignalling

Shape: unit.

## ImportRadioKeyArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `RadioKeyScope` | no | present |
| `operation_id` | `string` | no | present |
| `key` | `string` | no | present |
| `acknowledge_replacement` | `boolean` | yes; type default | present |
| `acknowledge_insecure_provisioning` | `boolean` | yes; type default | present |

## LegacyHints

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `carrier_hints` | `array<CarrierHint>` | yes; type default | present |

## LegacySeeds

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `initial_downlink_hz` | `number or null` | yes; type default | present |
| `initial_uplink_hz` | `number or null` | yes; type default | present |
| `cell` | `CellSeed` | yes; type default | present |

## LocalTransferResult

Encoding: external variant name. Unknown object fields: ignore.

### LocalTransferResult.success

Shape: unit.

### LocalTransferResult.failure

Shape: unit.

### LocalTransferResult.delayed

Shape: unit.

### LocalTransferResult.unknown

Shape: unit.

## ManagementCommand

Encoding: external variant name. Unknown object fields: reject.

### ManagementCommand.GetState

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.GetInterfaceVersion

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.GetConfig

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.SetConfig

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `toml` | `string` | no | present |

### ManagementCommand.ApplyConfig

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.ActivateScanlist

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `name` | `string` | no | present |
| `active` | `boolean` | no | present |

### ManagementCommand.SetCellSelectionMode

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `manual` | `boolean` | no | present |

### ManagementCommand.StartCellScan

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.StopCellScan

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |

### ManagementCommand.CampOnCell

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `carrier_hz` | `u32` | no | present |
| `register` | `boolean` | no | present |

## ManagementResponse

Encoding: external variant name. Unknown object fields: ignore.

### ManagementResponse.State

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `state` | `MsRuntimeState` | no | present |

### ManagementResponse.InterfaceVersion

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `version` | `string` | no | present |

### ManagementResponse.Config

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `toml` | `string` | no | present |

### ManagementResponse.Ack

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `accepted` | `boolean` | no | present |
| `restart_required` | `boolean` | no | present |
| `message` | `string` | no | present |

### ManagementResponse.Error

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `message` | `string` | no | present |

## MessageBody

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `kind` | `MessageKind` | yes; type default | present |
| `peer` | `u32 or null` | yes; null | present |
| `destination` | `u32 or null` | yes; null | present |
| `group` | `boolean` | no | present |
| `mcc` | `u16 or null` | yes; null | present |
| `mnc` | `u16 or null` | yes; null | present |
| `pid` | `u8 or null` | yes; null | present |
| `sds_reference` | `u8 or null` | yes; type default | present |
| `report_status` | `u8 or null` | yes; type default | present |
| `delivery_report_request` | `ReportRequest or null` | yes; type default | omitted when `Option::is_none` |
| `payload` | `array<u8>` | no | present |
| `bit_length` | `u32` | no | present |
| `observed` | `EventTime` | no | present |

## MessageKind

Encoding: external variant name. Unknown object fields: ignore.

### MessageKind.unspecified

Shape: unit.

### MessageKind.unitdata

Shape: unit.

### MessageKind.status

Shape: unit.

### MessageKind.sds_tl

Shape: unit.

### MessageKind.unmatched_tlsds_report

Shape: unit.

## MessageRecord

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `sequence` | `i64` | no | present |
| `version` | `u64` | no | present |
| `direction` | `Direction` | no | present |
| `body` | `MessageBody or null` | yes; null | present |
| `is_read` | `boolean` | no | present |
| `deleted` | `boolean` | no | present |
| `outbox` | `OutboxStatus or null` | yes; null | present |
| `remote_report` | `RemoteReport or null` | yes; type default | omitted when `Option::is_none` |
| `read_receipt` | `ReadReceipt or null` | yes; type default | omitted when `Option::is_none` |

## Metadata

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `format_version` | `u8` | no | present |
| `generation` | `u64` | no | present |
| `configured` | `boolean` | no | present |
| `enabled` | `boolean` | no | present |
| `last_operation` | `string or null` | yes; null | present |
| `last_operation_kind` | `Operation or null` | yes; null | present |

## MsRuntimeState

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `registration_state` | `RegistrationState` | no | present |
| `service_status` | `ServiceStatus` | no | present |
| `own_issi` | `u32` | no | present |
| `home_mcc` | `u16` | no | present |
| `home_mnc` | `u16` | no | present |
| `serving_la` | `u16` | no | present |
| `rssi_dbfs` | `number or null` | yes; null | present |
| `colour_code` | `u8` | no | present |
| `attached_groups` | `array<u32>` | no | present |
| `active_scanlists` | `array<string>` | no | present |
| `restart_required` | `boolean` | no | present |
| `selection_mode_manual` | `boolean` | no | present |

## Network

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string or null` | yes; null | present |
| `order` | `u32` | no | present |
| `mcc` | `u16` | no | present |
| `mnc` | `u16` | no | present |
| `priority_hint` | `u32` | no | present |
| `duplex` | `object<string(u8), u32>` | yes; type default | present |

## Operation

Encoding: external variant name. Unknown object fields: ignore.

### Operation.initialize

Shape: unit.

### Operation.import

Shape: unit.

### Operation.generate

Shape: unit.

### Operation.enable

Shape: unit.

## OperatorAction

Encoding: internal tag `kind`. Unknown object fields: ignore.

### OperatorAction.selection_mode

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `manual` | `boolean` | no | present |

### OperatorAction.start_survey

Shape: unit.

### OperatorAction.stop_survey

Shape: unit.

### OperatorAction.camp

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `carrier_hz` | `u32` | no | present |
| `force_register` | `boolean` | no | present |

## OperatorContext

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `handle` | `u32` | no | present |
| `controller_generation` | `u64` | no | present |

## OperatorOutcome

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `context` | `OperatorContext` | no | present |
| `action` | `OperatorAction` | no | present |
| `status` | `OperatorStatus` | no | present |
| `detail` | `string or null` | yes; null | present |
| `found` | `u32 or null` | yes; null | present |
| `scanned` | `u32 or null` | yes; null | present |

## OperatorRecord

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `version` | `u64` | no | present |
| `state` | `OperatorState` | no | present |

## OperatorState

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `selected_talkgroup` | `string or null` | yes; type default | present |
| `selected_contact` | `string or null` | yes; type default | present |
| `selected_folder` | `string or null` | yes; type default | present |
| `enabled_scanlists` | `array<string>` | yes; type default | present |
| `manual_talkgroups` | `array<string>` | yes; type default | present |
| `selection_mode` | `SelectionMode` | yes; type default | present |

## OperatorStatus

Encoding: external variant name. Unknown object fields: ignore.

### OperatorStatus.running

Shape: unit.

### OperatorStatus.completed

Shape: unit.

### OperatorStatus.cancelled

Shape: unit.

### OperatorStatus.failed

Shape: unit.

## OutboxState

Encoding: external variant name. Unknown object fields: ignore.

### OutboxState.queued

Shape: unit.

### OutboxState.dispatching

Shape: unit.

### OutboxState.admitted

Shape: unit.

### OutboxState.local_result

Shape: unit.

### OutboxState.remote_report

Shape: unit.

### OutboxState.unknown

Shape: unit.

### OutboxState.cancelled

Shape: unit.

### OutboxState.admission_rejected

Shape: unit.

## OutboxStatus

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `state` | `OutboxState` | no | present |
| `updated` | `EventTime` | no | present |

## Page

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `records` | `array<T>` | no | present |
| `boundary` | `PageBoundary` | no | present |
| `next` | `PageKey or null` | yes; null | present |

## PageBoundary

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `store_id` | `string` | no | present |
| `recovery_epoch` | `string` | no | present |
| `entity` | `Entity` | no | present |
| `max_sequence` | `i64` | no | present |
| `journal_high_water` | `i64` | no | present |

## PageKey

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `sequence` | `i64` | no | present |
| `id` | `string` | no | present |

## PageRequest

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `boundary` | `PageBoundary or null` | yes; type default | present |
| `after` | `PageKey or null` | yes; type default | present |
| `limit` | `u16` | yes; type default | present |

## PendingCamp

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `context` | `OperatorContext` | no | present |
| `carrier_hz` | `u32` | no | present |
| `force_register` | `boolean` | no | present |

## PhyBackend

Encoding: external variant name. Unknown object fields: ignore.

### PhyBackend.Undefined

Shape: unit.

### PhyBackend.None

Shape: unit.

### PhyBackend.SoapySdr

Shape: unit.

## PortableCodeplug

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `schema_version` | `u32` | no | present |
| `codeplug` | `Codeplug` | no | present |

## RadioKeyScope

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `host_lifetime` | `string` | no | present |
| `generation` | `u64` | no | present |

## ReadReceipt

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `state` | `OutboxState` | no | present |
| `engine_generation` | `string or null` | yes; null | present |
| `local_handle` | `u64 or null` | yes; null | present |
| `reason` | `string or null` | yes; null | present |

## RecordingGap

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `started` | `EventTime` | no | present |
| `ended` | `EventTime or null` | yes; null | present |
| `known_dropped` | `u64 or null` | yes; null | present |
| `unknown_tail` | `boolean` | no | present |
| `reason` | `string` | no | present |

## RegistrationRejectCause

Encoding: external variant name. Unknown object fields: ignore.

### RegistrationRejectCause.ItsiUnknown

Shape: unit.

### RegistrationRejectCause.IllegalMs

Shape: unit.

### RegistrationRejectCause.LaNotAllowed

Shape: unit.

### RegistrationRejectCause.LaUnknown

Shape: unit.

### RegistrationRejectCause.NetworkFailure

Shape: unit.

### RegistrationRejectCause.Congestion

Shape: unit.

### RegistrationRejectCause.ForwardRegistrationFailure

Shape: unit.

### RegistrationRejectCause.ServiceNotSubscribed

Shape: unit.

### RegistrationRejectCause.MandatoryElementError

Shape: unit.

### RegistrationRejectCause.MessageConsistencyError

Shape: unit.

### RegistrationRejectCause.RoamingNotSupported

Shape: unit.

### RegistrationRejectCause.MigrationNotSupported

Shape: unit.

### RegistrationRejectCause.NoCipherKsg

Shape: unit.

### RegistrationRejectCause.IdentifiedCipherKsgNotSupported

Shape: unit.

### RegistrationRejectCause.RequestedCipherKeyTypeNotAvailable

Shape: unit.

### RegistrationRejectCause.IdentifiedCipherKeyNotAvailable

Shape: unit.

### RegistrationRejectCause.CipheringRequired

Shape: unit.

### RegistrationRejectCause.AuthenticationFailure

Shape: unit.

## RegistrationState

Encoding: external variant name. Unknown object fields: ignore.

### RegistrationState.Idle

Shape: unit.

### RegistrationState.Registering

Shape: unit.

### RegistrationState.Registered

Shape: unit.

### RegistrationState.Detaching

Shape: unit.

## RegistrationStatus

Encoding: external variant name. Unknown object fields: ignore.

### RegistrationStatus.Success

Shape: unit.

### RegistrationStatus.Failure

Shape: unit.

### RegistrationStatus.LaRegistrationExpired

Shape: unit.

### RegistrationStatus.NoPreferredCellFound

Shape: unit.

### RegistrationStatus.NoPermittedCellTypes

Shape: unit.

## RegistrationType

Encoding: external variant name. Unknown object fields: ignore.

### RegistrationType.PeriodicRegistration

Shape: unit.

### RegistrationType.RegistrationToIndicatedCell

Shape: unit.

## RemoteReport

Encoding: external variant name. Unknown object fields: ignore.

### RemoteReport.delivered

Shape: unit.

### RemoteReport.read

Shape: unit.

### RemoteReport.rejected

Shape: unit.

## ReportRequest

Encoding: external variant name. Unknown object fields: ignore.

### ReportRequest.None

Shape: unit.

### ReportRequest.Received

Shape: unit.

### ReportRequest.Consumed

Shape: unit.

### ReportRequest.ReceivedAndConsumed

Shape: unit.

## RequestToTransmitSendData

Encoding: external variant name. Unknown object fields: ignore.

### RequestToTransmitSendData.RequestToTransmitSendData

Shape: unit.

### RequestToTransmitSendData.RequestThatOtherMsLsMayTransmitSendData

Shape: unit.

## RetentionOutcome

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `messages_tombstoned` | `u32` | no | present |
| `calls_tombstoned` | `u32` | no | present |
| `tombstones_pruned` | `u32` | no | present |
| `expired_cursors_before` | `i64` | no | present |

## RetentionPolicy

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `keep_read_messages` | `u32` | no | present |
| `keep_ended_calls` | `u32` | no | present |
| `journal_entries` | `u32` | no | present |
| `close_submission_epoch` | `boolean` | yes; type default | present |

## RevisionArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `revision` | `RevisionToken` | no | present |

## RevisionToken

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `store_id` | `string` | no | present |
| `recovery_epoch` | `string` | no | present |
| `revision_id` | `string` | no | present |

## Role

Encoding: external variant name. Unknown object fields: ignore.

### Role.management

Shape: unit.

### Role.controller

Shape: unit.

## Scanlist

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |
| `talkgroups` | `array<string>` | no | present |

## SdsUserData

Encoding: external variant name. Unknown object fields: ignore.

### SdsUserData.Type1

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `u16` | no | present |

### SdsUserData.Type2

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `u32` | no | present |

### SdsUserData.Type3

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `u64` | no | present |

### SdsUserData.Type4

Shape: tuple.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `u16` | no | present |
| `1` | `array<u8>` | no | present |

## SelectionMode

Encoding: external variant name. Unknown object fields: ignore.

### SelectionMode.automatic

Shape: unit.

### SelectionMode.manual

Shape: unit.

## ServerFrame

Encoding: internal tag `type`. Unknown object fields: reject.

### ServerFrame.welcome

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `version` | `u16` | no | present |
| `schema` | `string` | no | present |
| `session` | `string` | no | present |
| `max_message_bytes` | `usize` | no | present |
| `heartbeat_seconds` | `u64` | no | present |
| `timeout_seconds` | `u64` | no | present |
| `speech_max_age_ms` | `u64` | no | present |

### ServerFrame.snapshot

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `sequence` | `u64` | no | present |
| `state` | `MsRuntimeState` | no | present |
| `calls` | `array<CallSnapshot>` | no | present |
| `pending_originations` | `usize` | no | present |

### ServerFrame.response

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `id` | `u32` | no | present |
| `payload` | `ControlResponse` | no | present |

### ServerFrame.event

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `sequence` | `u64` | no | present |
| `payload` | `TelemetryEvent` | no | present |

### ServerFrame.speech

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `session` | `string` | no | present |
| `payload` | `TelemetryEvent` | no | present |

### ServerFrame.error

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `code` | `string` | no | present |

## ServiceStatus

Encoding: external variant name. Unknown object fields: ignore.

### ServiceStatus.InService

Shape: unit.

### ServiceStatus.InGracefulServiceDegradationMode

Shape: unit.

### ServiceStatus.InServiceWaitingForRegistration

Shape: unit.

### ServiceStatus.OutOfService

Shape: unit.

### ServiceStatus.MmBusy

Shape: unit.

### ServiceStatus.MmIdle

Shape: unit.

## ServingRfState

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `mcc` | `u16` | no | present |
| `mnc` | `u16` | no | present |
| `downlink_hz` | `u32` | no | present |
| `uplink_hz` | `u32` | no | present |
| `duplex_index` | `u8` | no | present |
| `spacing_hz` | `u32` | no | present |
| `override_applied` | `boolean` | no | present |

## SimplexDuplexSelection

Encoding: external variant name. Unknown object fields: ignore.

### SimplexDuplexSelection.SimplexOperation

Shape: unit.

### SimplexDuplexSelection.DuplexOperation

Shape: unit.

## SoapyDevice

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `selector` | `string or null` | yes; null | present |
| `sample_rate` | `number or null` | yes; null | present |
| `ppm_error` | `number` | no | present |
| `rx_channel` | `usize or null` | yes; null | present |
| `tx_channel` | `usize or null` | yes; null | present |
| `rx_antenna` | `string or null` | yes; null | present |
| `tx_antenna` | `string or null` | yes; null | present |
| `rx_gains` | `object<string(string), number>` | yes; type default | present |
| `tx_gains` | `object<string(string), number>` | yes; type default | present |

## SpeechService

Encoding: external variant name. Unknown object fields: ignore.

### SpeechService.TetraEncodedOneTimeslotSpeech

Shape: unit.

### SpeechService.ProprietaryEncodedOneTimeslotSpeech

Shape: unit.

## StackState

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `last_camped_freq_hz` | `u32 or null` | yes; null | present |
| `call_active` | `boolean` | no | present |
| `selection_mode_manual` | `boolean` | no | present |
| `survey` | `SurveyProgress` | no | present |
| `pending_camp` | `PendingCamp or null` | yes; null | present |
| `operator_outcomes_dropped` | `u64` | no | present |
| `serving_rf` | `ServingRfState or null` | yes; null | present |
| `uplink_policy_error` | `string or null` | yes; null | present |

## Startup

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `attach_talkgroups` | `array<string>` | yes; type default | present |
| `raw_attach_groups` | `array<u32>` | yes; type default | present |
| `enabled_scanlists` | `array<string>` | yes; type default | present |
| `choice` | `StartupChoice` | yes; type default | present |

## StartupChoice

Encoding: internal tag `mode`. Unknown object fields: reject.

### StartupChoice.programmed

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `home` | `HomeSelection` | no | present |

### StartupChoice.last_valid

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `fallback` | `HomeSelection` | no | present |

## StationDocument

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `schema_version` | `u32` | no | present |
| `subscriber` | `Subscriber` | no | present |
| `legacy_seeds` | `LegacySeeds` | yes; type default | present |
| `codeplug` | `Codeplug` | no | present |

## SubmissionKey

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `epoch` | `string` | no | present |
| `key` | `string` | no | present |

## Subscriber

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |
| `subscriber_class` | `u8` | no | present |
| `registration` | `CfgMmRegistration` | yes; type default | present |

## SurveyPhase

Encoding: external variant name. Unknown object fields: ignore.

### SurveyPhase.idle

Shape: unit.

### SurveyPhase.waiting_for_detach

Shape: unit.

### SurveyPhase.starting

Shape: unit.

### SurveyPhase.running

Shape: unit.

### SurveyPhase.stopping

Shape: unit.

### SurveyPhase.completed

Shape: unit.

### SurveyPhase.cancelled

Shape: unit.

### SurveyPhase.failed

Shape: unit.

## SurveyProgress

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `context` | `OperatorContext or null` | yes; null | present |
| `phase` | `SurveyPhase` | no | present |
| `found` | `u32` | no | present |
| `scanned` | `u32` | no | present |

## SyncStatus

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `head` | `ChangeCursor` | no | present |
| `lower` | `ChangeCursor` | no | present |
| `submission_epoch` | `string` | no | present |
| `operator_version` | `u64` | no | present |

## Talkgroup

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `name` | `string` | no | present |
| `order` | `u32` | no | present |
| `gssi` | `u32` | no | present |
| `folder` | `string or null` | yes; null | present |
| `class_of_usage_hint` | `u8 or null` | yes; null | present |

## TargetProfile

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `target_id` | `string` | no | present |
| `max_scan_candidates` | `usize` | no | present |
| `max_initial_groups` | `usize` | no | present |
| `min_frequency_hz` | `u32` | no | present |
| `max_frequency_hz` | `u32` | no | present |
| `allowed_sample_rates` | `array<u32>` | no | present |
| `gain_limits` | `object<string(string), [number, number]>` | no | present |

## TelemetryEvent

Encoding: external variant name. Unknown object fields: ignore.

### TelemetryEvent.MsRegistration

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |

### TelemetryEvent.MsDeregistration

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |

### TelemetryEvent.MsGroupAttach

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |
| `gssis` | `array<u32>` | no | present |

### TelemetryEvent.MsGroupDetach

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32` | no | present |
| `gssis` | `array<u32>` | no | present |

### TelemetryEvent.TnmmRegistrationIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmRegistrationIndication` | no | present |

### TelemetryEvent.TnmmRegistrationConfirm

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmRegistrationConfirm` | no | present |

### TelemetryEvent.TnmmAttachDetachGroupIdentityIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmAttachDetachGroupIdentityIndication` | no | present |

### TelemetryEvent.TnmmAttachDetachGroupIdentityConfirm

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmAttachDetachGroupIdentityConfirm` | no | present |

### TelemetryEvent.TnmmReportIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmReportIndication` | no | present |

### TelemetryEvent.TnmmServiceIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmServiceIndication` | no | present |

### TelemetryEvent.TnmmStatusIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmStatusIndication` | no | present |

### TelemetryEvent.TnmmStatusConfirm

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmStatusConfirm` | no | present |

### TelemetryEvent.TnmmEnergySavingIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmEnergySavingIndication` | no | present |

### TelemetryEvent.TnmmEnergySavingConfirm

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnmmEnergySavingConfirm` | no | present |

### TelemetryEvent.TnccAlertIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccAlertIndication` | no | present |

### TelemetryEvent.TnccCompleteIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccCompleteIndication` | no | present |

### TelemetryEvent.TnccCompleteConfirm

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `confirm` | `TnccCompleteConfirm` | no | present |

### TelemetryEvent.TnccNotifyIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccNotifyIndication` | no | present |

### TelemetryEvent.TnccDtmfIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccDtmfIndication` | no | present |

### TelemetryEvent.TnccProceedIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccProceedIndication` | no | present |

### TelemetryEvent.TnccReleaseIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccReleaseIndication` | no | present |

### TelemetryEvent.TnccReleaseConfirm

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `confirm` | `TnccReleaseConfirm` | no | present |

### TelemetryEvent.TnccSetupIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccSetupIndication` | no | present |

### TelemetryEvent.TnccSetupConfirm

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `confirm` | `TnccSetupConfirm` | no | present |

### TelemetryEvent.TnccTxIndication

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `indication` | `TnccTxIndication` | no | present |

### TelemetryEvent.TnccTxConfirm

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `confirm` | `TnccTxConfirm` | no | present |

### TelemetryEvent.TnsdsUnitdataIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnsdsUnitdataIndication` | no | present |

### TelemetryEvent.TnsdsStatusIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnsdsStatusIndication` | no | present |

### TelemetryEvent.TnsdsMessageIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnsdsMessageIndication` | no | present |

### TelemetryEvent.TnsdsReportIndication

Shape: newtype.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `0` | `TnsdsReportIndication` | no | present |

### TelemetryEvent.MsSpeechFrame

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_identifier` | `u16` | no | present |
| `timeslot` | `u8` | no | present |
| `sequence` | `u32` | no | present |
| `transmitting_party_ssi` | `u32 or null` | yes; null | present |
| `frame_bits` | `u16` | no | present |
| `bad_frame` | `boolean` | no | present |
| `data` | `array<u8>` | no | present |

### TelemetryEvent.MsScanResult

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `carrier_hz` | `u32` | no | present |
| `mcc` | `u16` | no | present |
| `mnc` | `u16` | no | present |
| `location_area` | `u16 or null` | yes; null | present |
| `colour_code` | `u8 or null` | yes; null | present |
| `rssi_dbfs` | `number or null` | yes; null | present |
| `registration_required` | `boolean or null` | yes; null | present |
| `late_entry_supported` | `boolean` | no | present |

### TelemetryEvent.MsScanComplete

Shape: object.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `found` | `u32` | no | present |
| `scanned` | `u32` | no | present |

## TnccAlertIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `basic_service_information_offered` | `TnccBasicServiceInformation or null` | yes; null | present |
| `call_queued` | `CallQueued or null` | yes; null | present |
| `call_time_out_set_up_phase` | `CallTimeoutSetupPhase` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `simplex_duplex` | `SimplexDuplexSelection` | no | present |

## TnccBasicServiceInformation

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `circuit_mode_service` | `CircuitModeService` | no | present |
| `communication_type` | `CommunicationType` | no | present |
| `data_service` | `DataService or null` | yes; null | present |
| `data_call_capacity` | `DataCallCapacity or null` | yes; null | present |
| `encryption_flag` | `EncryptionFlag` | no | present |
| `speech_service` | `SpeechService or null` | yes; null | present |

## TnccCompleteConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_time_out` | `CallTimeout` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `transmission_grant` | `TransmissionGrant` | no | present |
| `transmission_request_permission` | `TransmissionRequestPermission` | no | present |
| `transmission_status` | `TransmissionStatus` | no | present |

## TnccCompleteIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_time_out` | `CallTimeout` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `transmission_grant` | `TransmissionGrant` | no | present |
| `transmission_request_permission` | `TransmissionRequestPermission` | no | present |
| `transmission_status` | `TransmissionStatus` | no | present |

## TnccCompleteRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `basic_service_information_offered` | `TnccBasicServiceInformation or null` | yes; null | present |
| `hook_method` | `HookMethodSelection` | no | present |
| `simplex_duplex` | `SimplexDuplexSelection` | no | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccDtmfIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `dtmf_tone_delimiter` | `DtmfToneDelimiter or null` | yes; null | present |
| `dtmf_result` | `DtmfResult or null` | yes; null | present |
| `number_of_dtmf_digits` | `u8 or null` | yes; null | present |
| `dtmf_digits` | `array<DtmfDigit> or null` | yes; null | present |

## TnccDtmfRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `dtmf_tone_delimiter` | `DtmfToneDelimiter` | no | present |
| `number_of_dtmf_digits` | `u8 or null` | yes; null | present |
| `dtmf_digits` | `array<DtmfDigit> or null` | yes; null | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccModifyIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `basic_service_information_new` | `TnccBasicServiceInformation or null` | yes; null | present |
| `call_time_out` | `CallTimeout or null` | yes; null | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `simplex_duplex` | `SimplexDuplexSelection or null` | yes; null | present |

## TnccModifyRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `basic_service_information_new` | `TnccBasicServiceInformation or null` | yes; null | present |
| `simplex_duplex` | `SimplexDuplexSelection or null` | yes; null | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccNotifyIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `call_status` | `CallStatus or null` | yes; null | present |
| `call_time_out_in_set_up_phase` | `CallTimeoutSetupPhase or null` | yes; null | present |
| `call_time_out` | `CallTimeout or null` | yes; null | present |
| `call_ownership` | `CallOwnership or null` | yes; null | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `poll_response_percentage` | `u8 or null` | yes; null | present |
| `poll_response_number` | `u8 or null` | yes; null | present |
| `poll_response_addresses` | `array<u64> or null` | yes; null | present |
| `poll_request` | `boolean or null` | yes; null | present |

## TnccProceedIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `basic_service_information_offered` | `TnccBasicServiceInformation or null` | yes; null | present |
| `call_status` | `CallStatus or null` | yes; null | present |
| `hook_method` | `HookMethodSelection or null` | yes; null | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `simplex_duplex` | `SimplexDuplexSelection or null` | yes; null | present |

## TnccReleaseConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `disconnect_cause` | `DisconnectCause` | no | present |
| `disconnect_status` | `DisconnectStatus` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |

## TnccReleaseIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `disconnect_cause` | `DisconnectCause` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |

## TnccReleaseRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `disconnect_cause` | `DisconnectCause` | no | present |
| `disconnect_type` | `DisconnectType` | no | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccSetupConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `basic_service_information` | `TnccBasicServiceInformation` | no | present |
| `call_priority` | `CallPriority or null` | yes; null | present |
| `call_ownership` | `CallOwnership` | no | present |
| `call_amalgamation` | `CallAmalgamation` | no | present |
| `call_time_out` | `CallTimeout` | no | present |
| `hook_method_selection` | `HookMethodSelection` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | no | present |
| `transmission_grant` | `TransmissionGrant` | no | present |
| `transmission_request_permission` | `TransmissionRequestPermission` | no | present |

## TnccSetupIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `basic_service_information` | `TnccBasicServiceInformation` | no | present |
| `call_priority` | `CallPriority` | no | present |
| `call_time_out` | `CallTimeout` | no | present |
| `called_party_ssi` | `u32` | no | present |
| `called_party_extension` | `u32 or null` | yes; null | present |
| `calling_party_ssi` | `u32 or null` | yes; null | present |
| `calling_party_extension` | `u32 or null` | yes; null | present |
| `external_subscriber_number_calling` | `string or null` | yes; null | present |
| `clir_control` | `ClirControl or null` | yes; null | present |
| `hook_method_selection` | `HookMethodSelection` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | no | present |
| `transmission_grant` | `TransmissionGrant` | no | present |
| `transmission_request_permission` | `TransmissionRequestPermission` | no | present |

## TnccSetupRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `area_selection` | `AreaSelection or null` | yes; null | present |
| `basic_service_information` | `TnccBasicServiceInformation` | no | present |
| `call_priority` | `CallPriority` | no | present |
| `called_party_type_identifier` | `CalledPartyTypeIdentifier` | no | present |
| `called_party_sna` | `u32 or null` | yes; null | present |
| `called_party_ssi` | `u32 or null` | yes; null | present |
| `called_party_extension` | `u32 or null` | yes; null | present |
| `external_subscriber_number_called` | `string or null` | yes; null | present |
| `clir_control` | `ClirControl or null` | yes; null | present |
| `hook_method_selection` | `HookMethodSelection` | no | present |
| `request_to_transmit_send_data` | `RequestToTransmitSendData` | no | present |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | no | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccSetupResponse

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `basic_service_information` | `TnccBasicServiceInformation or null` | yes; null | present |
| `clir_control` | `ClirControl or null` | yes; null | present |
| `hook_method_selection` | `HookMethodSelection` | no | present |
| `simplex_duplex_selection` | `SimplexDuplexSelection` | no | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |

## TnccTxConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `encryption_flag` | `EncryptionFlag` | no | present |
| `transmit_request_permission` | `TransmissionRequestPermission` | no | present |
| `transmission_status` | `TransmissionStatus` | no | present |

## TnccTxIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `encryption_flag` | `EncryptionFlag` | no | present |
| `notification_indicator` | `u8 or null` | yes; null | present |
| `transmitting_party_ssi` | `u32 or null` | yes; null | present |
| `transmitting_party_extension` | `u32 or null` | yes; null | present |
| `external_subscriber_number` | `string or null` | yes; null | present |
| `transmit_request_permission` | `TransmissionRequestPermission` | no | present |
| `transmission_status` | `TransmissionStatus` | no | present |

## TnccTxRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `access_priority` | `AccessPriority or null` | yes; null | present |
| `encryption_flag` | `EncryptionFlag` | no | present |
| `traffic_stealing` | `TrafficStealing or null` | yes; null | present |
| `transmission_condition` | `TransmissionCondition` | no | present |
| `tx_demand_priority` | `TxDemandPriority` | no | present |

## TnmmAttachDetachGroupIdentityConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode` | no | present |
| `group_identity_report` | `GroupIdentityReport or null` | yes; null | present |
| `group_identities` | `array<GroupIdentity>` | no | present |

## TnmmAttachDetachGroupIdentityIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `group_identities` | `array<GroupIdentity>` | no | present |

## TnmmAttachDetachGroupIdentityRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode` | no | present |
| `group_identity_request` | `array<GroupIdentityRequest>` | no | present |
| `group_identity_report` | `GroupIdentityReport or null` | yes; null | present |

## TnmmDeregistrationRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `issi` | `u32 or null` | yes; null | present |
| `mcc` | `u16 or null` | yes; null | present |
| `mnc` | `u16 or null` | yes; null | present |

## TnmmEnergySavingConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `energy_economy_mode` | `EnergyEconomyMode` | no | present |
| `energy_economy_mode_status` | `EnergyEconomyModeStatus` | no | present |

## TnmmEnergySavingIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |
| `energy_economy_mode_status` | `EnergyEconomyModeStatus or null` | yes; null | present |

## TnmmEnergySavingRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `energy_economy_mode` | `EnergyEconomyMode` | no | present |

## TnmmRegistrationConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `registration_status` | `RegistrationStatus` | no | present |
| `registration_reject_cause` | `RegistrationRejectCause or null` | yes; null | present |
| `cell_type_where_registered` | `CellType` | no | present |
| `la_where_registered` | `u16` | no | present |
| `mcc_where_registered` | `u16` | no | present |
| `mnc_where_registered` | `u16` | no | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |
| `energy_economy_mode_status` | `EnergyEconomyModeStatus or null` | yes; null | present |
| `group_identities` | `array<GroupIdentity> or null` | yes; null | present |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode or null` | yes; null | present |

## TnmmRegistrationIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `registration_status` | `RegistrationStatus` | no | present |
| `registration_reject_cause` | `RegistrationRejectCause or null` | yes; null | present |
| `cell_type_where_registered` | `CellType` | no | present |
| `la_where_registered` | `u16` | no | present |
| `mcc_where_registered` | `u16` | no | present |
| `mnc_where_registered` | `u16` | no | present |
| `swmis_required_cell_types` | `array<CellType> or null` | yes; null | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |
| `energy_economy_mode_status` | `EnergyEconomyModeStatus or null` | yes; null | present |
| `group_identities` | `array<GroupIdentity> or null` | yes; null | present |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode or null` | yes; null | present |

## TnmmRegistrationRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `registration_type` | `RegistrationType` | no | present |
| `required_cell_type_list` | `array<CellType> or null` | yes; null | present |
| `preferred_cell_type_list` | `array<CellType> or null` | yes; null | present |
| `preferred_la_list` | `array<u16> or null` | yes; null | present |
| `preferred_mcc_list` | `array<u16> or null` | yes; null | present |
| `preferred_mnc_list` | `array<u16> or null` | yes; null | present |
| `issi` | `u32` | no | present |
| `mcc_of_issi` | `u16` | no | present |
| `mnc_of_issi` | `u16` | no | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |
| `group_identity_request` | `array<GroupIdentityRequest> or null` | yes; null | present |
| `group_identity_attach_detach_mode` | `GroupIdentityAttachDetachMode or null` | yes; null | present |

## TnmmReportIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `transfer_result` | `TransferResult` | no | present |

## TnmmServiceIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `service_status` | `ServiceStatus` | no | present |
| `disable_status` | `DisableStatus` | no | present |

## TnmmStatusConfirm

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `dual_watch` | `DualWatch or null` | yes; null | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |

## TnmmStatusIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `service_status` | `ServiceStatus` | no | present |
| `disable_status` | `DisableStatus` | no | present |
| `dual_watch` | `DualWatch or null` | yes; null | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |
| `cell_load` | `CellLoad or null` | yes; null | present |

## TnmmStatusRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `direct_mode` | `DirectMode or null` | yes; null | present |
| `dual_watch` | `DualWatch or null` | yes; null | present |
| `energy_economy_mode` | `EnergyEconomyMode or null` | yes; null | present |

## TnsdsCancelRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `message_reference` | `u8` | no | present |

## TnsdsMessageIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `calling_party_ssi` | `u32` | no | present |
| `called_party_is_group` | `boolean` | no | present |
| `protocol_id` | `u8` | no | present |
| `delivery_report_request` | `DeliveryReportRequest` | no | present |
| `message_reference` | `u8` | no | present |
| `user_data` | `array<u8>` | no | present |
| `user_data_bits` | `u16` | no | present |

## TnsdsMessageRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `called_party_ssi` | `u32` | no | present |
| `called_party_is_group` | `boolean` | no | present |
| `protocol_id` | `u8` | no | present |
| `delivery_report_request` | `DeliveryReportRequest` | no | present |
| `message_reference` | `u8` | no | present |
| `user_data` | `array<u8>` | no | present |
| `user_data_bits` | `u16` | no | present |

## TnsdsReportIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `calling_party_ssi` | `u32` | no | present |
| `message_reference` | `u8` | no | present |
| `delivery_status` | `u8` | no | present |
| `short_form` | `boolean` | no | present |

## TnsdsReportRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `called_party_ssi` | `u32` | no | present |
| `message_reference` | `u8` | no | present |
| `delivery_status` | `u8` | no | present |

## TnsdsStatusIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `calling_party_ssi` | `u32` | no | present |
| `status_number` | `u16` | no | present |

## TnsdsStatusRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `called_party_ssi` | `u32` | no | present |
| `called_party_is_group` | `boolean` | no | present |
| `status_number` | `u16` | no | present |

## TnsdsUnitdataIndication

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `calling_party_ssi` | `u32` | no | present |
| `called_party_is_group` | `boolean` | no | present |
| `user_data` | `SdsUserData` | no | present |

## TnsdsUnitdataRequest

Shape: object. Unknown fields: ignore.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `called_party_ssi` | `u32` | no | present |
| `called_party_is_group` | `boolean` | no | present |
| `user_data` | `SdsUserData` | no | present |

## TrafficStealing

Encoding: external variant name. Unknown object fields: ignore.

### TrafficStealing.DoNotStealTraffic

Shape: unit.

### TrafficStealing.StealTraffic

Shape: unit.

## TransferResult

Encoding: external variant name. Unknown object fields: ignore.

### TransferResult.TransferSuccessfulDone

Shape: unit.

### TransferResult.TransferFail

Shape: unit.

## TransmissionCondition

Encoding: external variant name. Unknown object fields: ignore.

### TransmissionCondition.RequestToTransmit

Shape: unit.

### TransmissionCondition.TransmissionCeased

Shape: unit.

## TransmissionGrant

Encoding: external variant name. Unknown object fields: ignore.

### TransmissionGrant.TransmissionGranted

Shape: unit.

### TransmissionGrant.TransmissionNotGranted

Shape: unit.

### TransmissionGrant.TransmissionRequestQueued

Shape: unit.

### TransmissionGrant.TransmissionGrantedToAnotherUser

Shape: unit.

## TransmissionRequestPermission

Encoding: external variant name. Unknown object fields: ignore.

### TransmissionRequestPermission.AllowedToRequestForTransmission

Shape: unit.

### TransmissionRequestPermission.NotAllowedToRequestForTransmission

Shape: unit.

## TransmissionStatus

Encoding: external variant name. Unknown object fields: ignore.

### TransmissionStatus.TransmissionCeased

Shape: unit.

### TransmissionStatus.TransmissionGranted

Shape: unit.

### TransmissionStatus.TransmissionNotGranted

Shape: unit.

### TransmissionStatus.TransmissionRequestQueued

Shape: unit.

### TransmissionStatus.TransmissionGrantedToAnotherUser

Shape: unit.

### TransmissionStatus.TransmissionInterrupt

Shape: unit.

### TransmissionStatus.TransmissionWait

Shape: unit.

### TransmissionStatus.TransmissionRequestFailed

Shape: unit.

## TxDemandPriority

Encoding: external variant name. Unknown object fields: ignore.

### TxDemandPriority.LowPriority

Shape: unit.

### TxDemandPriority.HighPriority

Shape: unit.

### TxDemandPriority.PreEmptivePriority

Shape: unit.

### TxDemandPriority.EmergencyPreEmptivePriority

Shape: unit.

## config.commitArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `stage_id` | `string` | no | present |
| `expected_revision` | `RevisionToken` | no | present |

## config.readArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `revision` | `RevisionToken or null` | yes; null | present |

## config.stageArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `document` | `StationDocument` | no | present |
| `base_revision` | `RevisionToken` | no | present |

## contacts.deleteArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `AddressBookScope` | no | present |
| `id` | `string` | no | present |
| `expected_version` | `u64` | no | present |

## contacts.getArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |

## contacts.listArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `AddressBookScope or null` | yes; null | present |
| `after` | `string or null` | yes; null | present |
| `limit` | `u16 or null` | yes; null | present |

## contacts.saveArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `scope` | `AddressBookScope` | no | present |
| `expected_version` | `u64` | no | present |
| `contact` | `Contact` | no | present |

## engine.stopArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `allow_disruption` | `boolean` | yes; type default | present |

## history.changesArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `cursor` | `ChangeCursor` | no | present |
| `limit` | `u16 or null` | yes; null | present |

## history.deleteArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `entity` | `Entity` | no | present |
| `id` | `string` | no | present |
| `expected_version` | `u64` | no | present |

## history.gapsArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `limit` | `u16 or null` | yes; null | present |

## history.getArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `entity` | `Entity` | no | present |
| `id` | `string` | no | present |

## history.pageArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `entity` | `Entity` | no | present |
| `boundary` | `PageBoundary or null` | yes; null | present |
| `after` | `PageKey or null` | yes; null | present |
| `limit` | `u16 or null` | yes; null | present |

## history.readArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `expected_version` | `u64` | no | present |
| `is_read` | `boolean` | no | present |

## maintenance.exportArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `format` | `string` | no | present |
| `revision` | `RevisionToken or null` | yes; null | present |

## maintenance.importArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `format` | `string` | no | present |
| `document` | `json` | no | present |
| `base_revision` | `RevisionToken` | no | present |

## maintenance.restoreArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `allow_disruption` | `boolean` | yes; type default | present |

## messages.attemptsArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |

## messages.cancelArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |

## messages.retryArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `id` | `string` | no | present |
| `acknowledge_duplicate_risk` | `boolean` | no | present |

## messages.submitArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `submission_key` | `SubmissionKey` | no | present |
| `destination` | `u32` | no | present |
| `group` | `boolean` | yes; type default | present |
| `pid` | `u8` | no | present |
| `payload` | `array<u8>` | no | present |
| `bit_length` | `u32` | no | present |
| `delivery_report_request` | `ReportRequest or null` | yes; null | present |

## operator.updateArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `expected_version` | `u64` | no | present |
| `state` | `OperatorState` | no | present |

## store.initialize_legacyArgs

Shape: object. Unknown fields: reject.

| Field | JSON value | May omit in request | Output |
| --- | --- | --- | --- |
| `document` | `string` | no | present |


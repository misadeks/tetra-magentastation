# MS application primitives and protocol boundaries

An MMI or other client uses the radio's call, mobility and short-data services.
ETSI calls the boundary for each service a service access point (SAP).
A SAP defines requests and events. It does not define a WebSocket, JSON format
or graphical interface.

The [external interface specification](../examples/ms-interface/README.md)
defines the actual connection and JSON contract. The standard names below
explain the services behind it. They do not mean every service or parameter
is implemented.

## Using this from an MMI

The tables later in this document cover the shared radio adapters and legacy
interface too. A declared payload type is not permission to send it through
every host operation.

| Need | Current host-v1 operation |
| --- | --- |
| Calls, floor control and DTMF | Supported TNCC payloads in `radio.command` |
| Registration/deregistration | Supported TNMM payloads in `radio.command`; identity checks still apply |
| Current receive groups, scanlists and selection mode | `operator.update`, not raw legacy write wrappers |
| Saved codeplug editing | `config.read/stage/commit/apply` |
| Contacts | Shared address-book API, not codeplug writes |
| Outgoing messages | `messages.submit/cancel/attempts/retry`, not raw transient TNSDS send wrappers |
| Speech | Separate host speech frame; see the exact bit layout in the host API |

The host rejects old configuration writes, placeholder commands and raw SDS
send wrappers. Durable outgoing support is currently SDS-TL; raw Type-1/2/3
and status library support does not make them available through that API.
See [`HOST_API.md`](../bins/magentastation/HOST_API.md) for the exact operations,
permissions and arguments.

## Standards and edition boundaries

This inventory was researched on 2026-12-03. The application message baseline is
**ETSI TS 100 392-2 V3.10.1 (2023-03)**. Security, supplementary services, PEI and
DMO have their own editions. Use the cited edition for each service rather
than assuming all newer definitions are part of the current stack.

| Source | Relevant boundary |
| --- | --- |
| [TS 100 392-2 V3.10.1](https://www.etsi.org/deliver/etsi_ts/100300_100399/10039202/03.10.01_60/ts_10039202v031001p.pdf) | TNCC 11.3; TNSS 12.3; TNSDS 13.3; TNMM 15.3; SN 28.2.3; SDS-TL 29.2.2; MEX 30.4.3; TMD 20.4.4 |
| [TS 100 392-7 V4.2.1 (2026-04)](https://www.etsi.org/deliver/etsi_ts/100300_100399/10039207/04.02.01_60/ts_10039207v040201p.pdf) | Security TNMM primitives 4.3.1-4.3.4; disabling/enabling 5.4.7; registration extension Table 6.8 |
| [EN 300 392-7 V3.5.1 (2019-07)](https://www.etsi.org/deliver/etsi_en/300300_300399/30039207/03.05.01_60/en_30039207v030501p.pdf) | Earlier security edition; not interchangeable with TS V4.2.1's extended security vocabulary |
| [EN 300 392-9 V1.7.1 (2020-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/30039209/01.07.01_60/en_30039209v010701p.pdf) | Generic supplementary-service SAP naming, clause 5; individual services use the 392-12 series |
| [EN 300 392-5 V2.7.1 (2020-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/30039205/02.07.01_60/en_30039205v020701p.pdf) | Standardized PEI: AT commands and TNP1 application/SAP mapping |
| [EN 300 396-3 V1.4.1 (2011-12)](https://www.etsi.org/deliver/etsi_en/300300_300399/30039603/01.04.01_60/en_30039603v010401p.pdf) | Separate DMO DMCC and DMTL-SDS application boundaries |

These references are not an ETSI/TCCA certification claim. The WebSocket
interface is neither TNP1 nor the AT-command PEI. Here, "user application"
can mean any client, not one particular GUI. Internal radio-layer SAPs are
different from the application SAPs listed here.

## Standardized application primitive inventory

In the following tables **R** = request, **I** = indication, **C** = confirm and
**Rs** = response. These are standard message kinds. The coverage section
below says what the code actually supports.

### TNCC: call control

TS 100 392-2 clause 11.3.3, Tables 11.1-11.9, defines the complete following
families. Read the referenced tables and clause 11.3.4 for parameters and the
conditions under which they are present.

| Primitive | Kinds | Table / clause |
| --- | --- | --- |
| TNCC-ALERT | I | 11.1 / 11.3.3.1 |
| TNCC-COMPLETE | R, I, C | 11.2 / 11.3.3.2 |
| TNCC-DTMF | R, I | 11.3 / 11.3.3.3 |
| TNCC-MODIFY | R, I | 11.4 / 11.3.3.4 |
| TNCC-NOTIFY | I | 11.5 / 11.3.3.5 |
| TNCC-PROCEED | I | 11.6 / 11.3.3.6 |
| TNCC-RELEASE | R, I, C | 11.7 / 11.3.3.7 |
| TNCC-SETUP | R, I, Rs, C | 11.8 / 11.3.3.8 |
| TNCC-TX | R, I, C | 11.9 / 11.3.3.9 |

For example, setup's addressing/service/priority fields are not interchangeable
with TX's grant/request-permission/status fields. Supplementary-service options
such as CLIR and area selection reference their own service definitions.

### TNMM: mobility and security

| Primitive | Kinds | Table / clause |
| --- | --- | --- |
| TNMM-ATTACH DETACH GROUP IDENTITY | R, I, C | 15.1 / 15.3.3.1; group element Tables 15.8-15.9 |
| TNMM-DEREGISTRATION | R | 15.2 / 15.3.3.2 |
| TNMM-DISABLING | I | TS 100 392-7 5.4.7, Table 5.3 |
| TNMM-ENABLING | I | TS 100 392-7 5.4.7, Table 5.4 |
| TNMM-ENERGY SAVING | R, I, C | 15.3 / 15.3.3.5 |
| TNMM-REPORT | I | 15.4 / 15.3.3.6 |
| TNMM-REGISTRATION | R, I, C | 15.5 / 15.3.3.7; security extension in 392-7 Table 6.8 |
| TNMM-SERVICE | I | 15.6 / 15.3.3.8 |
| TNMM-STATUS | R, I, C | 15.7 / 15.3.3.9 |
| TNMM-AUTHENTICATE | R, I, C | TS 100 392-7 V4.2.1 4.3.1 |
| TNMM-SCK | R, I, C | TS 100 392-7 V4.2.1 4.3.2 |
| TNMM-GCK | R, I, C | TS 100 392-7 V4.2.1 4.3.3 |
| TNMM-GSKO | R, I, C | TS 100 392-7 V4.2.1 4.3.4 |

TNMM-REPORT reports the local outcome of U-ITSI DETACH, not a generic remote
message acknowledgement. The nine-value enable/disable status in security Table 5.5 is different from
TNMM-SERVICE's disable-status values. Security Table 6.8 adds encryption/key
information to registration. This project's registration support does not
include those security fields.

There is an editorial inconsistency in clause 15.3.2's TNMM-STATUS prose, which
mentions a response; Table 15.7 and Figure 15.1 specify R/I/C. This inventory
follows the actual parameter columns and does not invent a response message.

### TNSDS and SDS-TL: different report semantics

| Primitive | Kinds | Table / clause |
| --- | --- | --- |
| TNSDS-STATUS | R, I | 13.1 / 13.3.2.1 |
| TNSDS-REPORT | I | 13.2 / 13.3.2.2 |
| TNSDS-UNITDATA | R, I | 13.3 / 13.3.2.3 |
| TNSDS-CANCEL | R | 13.3.2.4; no parameter table |
| TLSDS-TRANSFER | R, I | 29.1-29.2 / 29.2.2 |
| TLSDS-REPORT | R, I | 29.3-29.4 / 29.2.2 |
| TLSDS-ACK | R, I | 29.5-29.6 / 29.2.2 |
| TLSDS-TNSDS-REPORT | I | 29.2.2, referring to 13.3.2.2 |
| TLSDS-UNITDATA | R, I | 29.2.2 |

**TNSDS-REPORT is a local transfer result with a local SDU handle.** It
distinguishes successful transmission, exhausted retries/loss and delayed
transmission still being attempted. It is not a delivery/read report from the
peer, and there is no standardized TNSDS-REPORT request.

Remote delivery/read reports belong to **TLSDS-REPORT**. They use the SDS-TL
message reference and report status. TLSDS-TNSDS-REPORT carries a local
lower-layer result. Neither is the host's acknowledgement that it accepted
a request.

TNSDS-UNITDATA covers fixed-length Type-1/2/3 data and Type-4 data. Pre-coded
status uses TNSDS-STATUS. TNSDS-CANCEL is defined only for cancellation before a
first on-air send; the standard supplies no parameter table. Clearing local
tracking of an already-sent SDS-TL message is a different operation.

### TNSS: supplementary services

TS 100 392-2 clause 12.3 delegates individual supplementary-service primitives to
the 392-9 and 392-12 series. Its generic table has access priority plus
service-dependent parameters; it does not define a universal complete TNSS JSON
payload for every service.

EN 300 392-9 clause 5 uses the naming form
`TNSS-<service>-<primitive> <kind>` and defines a generic NOTIFICATION indication.
The R/I/Rs/C kinds depend on the individual service. Names such as
`TNSS-SERVICE`/`TNSS-INFO` in architecture diagrams are not enough to derive a
parameter schema.

The [per-service TNSS catalog](MS_TNSS_CATALOG.md) lists the primitive names,
kinds and clauses in all 23 located 392-12 source editions, including
identification, forwarding, dispatcher authorization, group assignment and the
other supplementary services. Transfer of control (12-15) is explicitly
unlocated; no message set is guessed for it. Source inconsistencies
are recorded in that catalog.

### Packet data and MEX

Packet data is not another invented `TNPD`/`TNSNDCP` family. TS 100 392-2 clause
28.2.3 defines the **SN-SAP**:

| Primitive | Kinds | Table |
| --- | --- | --- |
| SN-DATA | R, I | 28.1 |
| SN-DELIVERY | I | 28.2 |
| SN-NSAPI ALLOC | R, I, C | 28.3 |
| SN-NSAPI CONFIGURE | R, C | 28.4 |
| SN-NSAPI DEALLOC | R, I | 28.5 |
| SN-NSAPI MODIFY | R, I, C | 28.6 |
| SN-QOS | R, I | 28.7; retained for backward compatibility |
| SN-UNITDATA | R, I | 28.8 |
| SN-PAGE | R, I, Rs, C | 28.9 |

Clause 30 additionally defines **TNMXIT-SAP** (applications inside the mobile
termination) and **TNMXPI-SAP** (through PEI). Their primitive names are
`MEX-*`, not `TNMXIT-*`. The following kinds come from the parameter-table
columns, not the differently named PEI wire PDUs:

| Primitive | Kinds | Table / clause |
| --- | --- | --- |
| MEX-CAPABILITY | R, I | 30.8 / 30.4.3.2 |
| MEX-CONNECT | R, C | 30.9 / 30.4.3.3 |
| MEX-BYPASS DATA | R, I | 30.10 / 30.4.3.4 |
| MEX-DELIVERY | I | 30.11 / 30.4.3.5 |
| MEX-END | R, I, C | 30.12 / 30.4.3.6 |
| MEX-HANDLE | R, I | 30.13 / 30.4.3.7 |
| MEX-MODIFY | R, I, C | 30.14 / 30.4.3.8 |
| MEX-PAGE | I, Rs | 30.15 / 30.4.3.9 |
| MEX-QOS | R, I | 30.16 / 30.4.3.10 |
| MEX-QOSCLASS | R, C | 30.17 / 30.4.3.11 |

PAGE and QOS are available only at TNMXIT-SAP. The overview list calls the data
primitive MEX-DATA, while Table 30.10 calls it MEX-BYPASS DATA. None of these
packet-data services is implemented here.

### Circuit-mode traffic and DMO

The standardized speech-codec/circuit-application user-plane boundary is
**TMD-SAP**, clause 20.4.4: TMD-UNITDATA R/I (Table 20.60) and TMD-REPORT I
(Table 20.59). It is not a TNCC signaling primitive. MagentaStation's
`MsSpeechFrame`/`MsUplinkSpeech` transport is a custom application mapping, not
an ETSI-defined network framing of TMD.

DMO has separate **DMCC-SAP** and **DMTL-SDS-SAP** definitions in EN 300 396-3,
not additional TMO TNCC primitives. Clause 5 defines DMCC-COMPLETE I,
DMCC-RELEASE R/I, DMCC-REPORT I, DMCC-SDS DATA R/I/Rs/C,
DMCC-SDS REPORT I, DMCC-SDS UNITDATA R/I, DMCC-SETUP R/I/Rs/C,
DMCC-TPNI I and DMCC-TX CEASED R/I (Tables 1-9). Clause 6.3.5.1 defines:

| Primitive | Kinds | Reference |
| --- | --- | --- |
| DMTL-SDS-TRANSFER | R, I, C | Table 9A |
| DMTL-SDS-REPORT | R, I, C | Table 9B |
| DMTL-SDS-ACK | R, I, C | Table 9C |
| DMTL-SDS-DATA | R, I, Rs, C | References 5.3.4, Table 4 |
| DMTL-SDS-UNITDATA | R, I | References 5.3.6, Table 6 |
| DMTL-CCSDS-REPORT | I | Local transmission-result note in 6.3.5.1 |

These are outside the implemented TMO runtime; no DMO command should be inferred
from the network schema. In particular, DMO SDS REPORT and TMO TLSDS-REPORT
must not be treated as identical merely because the names include REPORT.

### PEI is a separate standardized wire interface

EN 300 392-5's TNP1A/TNP1B SAPs and TECC/TESS/TESDS/TESDS-TL/TEMM/TEMAC/
TEMTA/TEMX PDUs map standardized services over PEI; its AT commands are another
interface. The JSON server does not implement either.

There are inconsistencies between the PEI mapping table (7.13) and PDU list
(8.253), including generic TESS names. Use the actual PDU clause/table when
implementing a future PEI adapter; do not generate binary PDU identifiers from
this inventory or assume a one-to-one name mapping. TNP1 does not provide a
TESDS-CANCEL PDU. Its circuit data does not turn the custom WebSocket speech
path into standardized PEI voice transport.

## Reading the coverage inventory

- **Implemented subset:** the listed procedure works, but not every standard option.
- **Schema only:** a Rust type exists; the procedure is not implemented.
- **Rejected:** the request has a type, but the radio refuses it.
- **Not exposed:** there is no matching external command or event.
- **Implementation-defined:** this project defines the wrapper or behavior.

Requests and responses travel application-to-service; indications and confirms
travel service-to-application. A response is not a synonym for a confirm.
Likewise, `TnccAck`, `TnmmAck` and `TnsdsAck` only say whether the local request
was accepted. They do not prove successful transmission.

The TNCC adapter rejects unsupported non-default call/access priority, area,
presentation and addressing options instead of silently turning them into an
ordinary call. Explicit traffic-stealing policy, end-to-end encrypted calls,
circuit-data calls and temporary leave/rejoin are also rejected. The full
supported field rules are in [the radio contract](MMI_RADIO.md#7-tncc-field-definitions).

## Repository coverage

### Call control

Types are in [`tetra-saps::tncc`](../crates/tetra-saps/src/tncc/mod.rs).
External commands are in
[`ControlCommand`](../crates/tetra-entities/src/net_control/commands.rs), outbound
primitives in
[`TelemetryEvent`](../crates/tetra-entities/src/net_telemetry/events.rs), and the
adapter in [`CmceMs`](../crates/tetra-entities/src/cmce/cmce_ms.rs).

| Primitive family | External application to MS | External MS to application | Coverage |
| --- | --- | --- | --- |
| TNCC-ALERT | None | `TnccAlertIndication` | Implemented subset |
| TNCC-COMPLETE | `TnccComplete` request | `TnccCompleteIndication`, `TnccCompleteConfirm` | Implemented subset |
| TNCC-DTMF | `TnccDtmf` request | `TnccDtmfIndication` | Implemented subset |
| TNCC-MODIFY | None | None | Request/indication Rust types only; not exposed |
| TNCC-NOTIFY | None | `TnccNotifyIndication` | Implemented subset |
| TNCC-PROCEED | None | `TnccProceedIndication` | Implemented subset |
| TNCC-RELEASE | `TnccRelease` request | `TnccReleaseIndication`, `TnccReleaseConfirm` | Implemented subset |
| TNCC-SETUP | `TnccSetup` request, `TnccSetupResponse` | `TnccSetupIndication`, `TnccSetupConfirm` | Implemented subset |
| TNCC-TX | `TnccTx` request | `TnccTxIndication`, `TnccTxConfirm` | Implemented subset |

`call_identifier` selects a local call instance. The wrapper's request
correlation fields are not additional ETSI TNCC parameters. A transmit request's
admission acknowledgement does not authorize microphone traffic: the applicable
call/floor state must permit transmission.

### Mobility management

The application-facing definitions are in
[`tetra-entities::tnmm`](../crates/tetra-entities/src/tnmm/mod.rs), not the legacy
`TnmmTestDemand`/`TnmmTestResponse` placeholders in `tetra-saps::tnmm`.
[`MmMs`](../crates/tetra-entities/src/mm/mm_ms.rs) adapts those definitions to the
portable mobility-management implementation.

| Primitive family | External application to MS | External MS to application | Coverage |
| --- | --- | --- | --- |
| TNMM-ATTACH DETACH GROUP IDENTITY | `TnmmAttachDetachGroupIdentity` request | Corresponding indication and confirm | Implemented subset |
| TNMM-DEREGISTRATION | `TnmmDeregistration` request | Service/registration state changes | Implemented subset; no invented deregistration confirm |
| TNMM-DISABLING / TNMM-ENABLING | None | None | Security procedures not implemented or exposed |
| TNMM-ENERGY SAVING | `TnmmEnergySaving` request | Indication/confirm types exist | Request rejected; indications/confirms dormant |
| TNMM-REGISTRATION | `TnmmRegistration` request | Corresponding indication and confirm | Implemented subset, one configured ITSI |
| TNMM-REPORT | None | `TnmmReportIndication` | Implemented transfer-result subset |
| TNMM-SERVICE | None | `TnmmServiceIndication` | Implemented subset |
| TNMM-STATUS | `TnmmStatus` request | Indication/confirm types exist | Request rejected; indications/confirms dormant |

The MS owns its provisioned identity. Selecting an identity in a primitive does
not grant an application permission to change that identity, and schema fields
for direct mode, dual watch or energy economy do not make those features
available.

### Short data and SDS transport-layer helpers

This table describes the library/legacy adapter. The persistent host uses
the durable message operations listed near the top of this page instead.

Payload definitions are in
[`tetra-saps::tnsds`](../crates/tetra-saps/src/tnsds/mod.rs); execution is in
[`SdsMsSubentity`](../crates/tetra-entities/src/cmce/subentities/sds_ms.rs) and the
CMCE adapter.

| External operation | Application to MS | MS to application | Actual behavior |
| --- | --- | --- | --- |
| Raw short data | `TnsdsUnitdata` | `TnsdsUnitdataIndication` | Implemented Type-1 through Type-4 data subset |
| Pre-coded status | `TnsdsStatus` | `TnsdsStatusIndication` | Implemented status subset |
| Local transfer result | None | None | Standard TNSDS-REPORT indication is not exposed with its Table 13.2 payload |
| SDS-TL message helper | `TnsdsSendMessage` | `TnsdsMessageIndication` | Local convenience API over SDS-TRANSFER |
| SDS-TL delivery/read-report helper | `TnsdsSendReport` | `TnsdsReportIndication` | Legacy `Tnsds` spelling; corresponds to a subset of TLSDS-REPORT R/I |
| Outstanding-message cancellation | `TnsdsCancel` | Admission response | Local removal of SDS-TL tracking, not an on-air recall |

The `Tnsds` prefix does not make a helper a new standard primitive. Keep
request acceptance, transmission and remote delivery/read results separate.
The old cancellation helper forgets tracking; it does not cancel transmission.

The implemented addressing subset uses SSI individual/group destinations.
Unimplemented extended, short-number, external-subscriber and other addressing
options must not be inferred from the complete ETSI parameter tables.

### Other services

Supplementary services are not exposed as an operational application SAP.
[`SsMsSubentity`](../crates/tetra-entities/src/cmce/subentities/ss_ms.rs)
explicitly reports unsupported `D-FACILITY` processing rather than simulating a
successful supplementary service. [Class-1 TAA1 authentication](MS_AUTHENTICATION.md)
is handled automatically by MM when the host has a privately provisioned key;
it does not expose security keys through this user SAP. Packet-data service,
direct mode, TAA2, OTAR and air-interface encryption are outside the implemented runtime
capabilities. See [MS architecture and limits](MS_MODE.md).

## Implementation-defined protocol

The following are deliberately local extensions, not new ETSI primitives:

| Concern | Local definition | Contract |
| --- | --- | --- |
| Connection/session lifecycle | Version negotiation, controller ownership, session identity, snapshot/event ordering and errors | External interface specification |
| Request admission | `TnmmAck`, `TnccAck`, `TnsdsAck` | Correlated acceptance/rejection, not on-air success |
| Provisioning and state | `Management` commands and responses | Non-standard Plane B; [`management` definitions](../crates/tetra-entities/src/management/mod.rs) |
| Speech transport | `MsUplinkSpeech`, `MsSpeechFrame` | Application transport of encoded speech bits, not a new TNCC signaling primitive |
| Cell survey | `MsScanResult`, `MsScanComplete`, management scan/camp commands | Local operator workflow over radio capabilities |
| Operator results | Generation/handle-correlated `OperatorOutcome` and survey/camp observations | Host `radio.operation` events; execution failures/cancellation are distinct from admission |
| SDS-TL convenience operations | Message/report helpers and tracking cancellation | Explicit adapters over SDS-TL, not additional ETSI SAP names |
| Legacy events/placeholders | `MsRegistration`, `MsDeregistration`, `MsGroupAttach`, `MsGroupDetach`, `CommandA`, `TestCmdB`, `SendSds` | Historical schema entries, not standards-conformance evidence |

The external interface specification is authoritative for allowed envelopes,
payloads, limits, timeout/error handling and session behavior. Do not invent
fallback success messages for unimplemented services.

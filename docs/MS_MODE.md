# How the MS works

MagentaStation implements the mobile-station side of TETRA V+D.
[BlueStation](https://github.com/MidnightBlueLabs/tetra-bluestation) is its
original project and base-station counterpart. The stack references
ETSI TS 100 392-2 V3.10.1.

## Parts

```text
Browser editor / native MMI
    | authenticated HTTP and WebSocket
MS host: setup, codeplug, shared data, health and controller ownership
    | commands, observations and coded speech
Radio child: protocol adapters, timing and device I/O
    |
Portable protocol and channel-coding libraries
    |
SDR
```

The host stays running when radio programming requires a child restart.
The editor can save a draft while the radio is active. Saved, selected for
the next start, and actually running are separate states.

Host TOML holds device/service setup. SQLite holds codeplug versions and
shared user data. Database writes, parsing, backups and migrations stay off
the radio-processing path. Stored settings and shared records use typed SQL
columns and relations, not JSON record bodies. See [Settings](MS_CONFIG.md)
and the [full SQLite schema](SQLITE_SCHEMA.md).

The portable libraries contain the protocol state machines. Host adapters
connect them to devices, sockets and files. `tetra-ms-types` does not need
`std` or an allocator by default. The other portable cores are also usable
without an OS; the caller supplies the device layer and clock.
The optional C ABI exposes these same components, not another stack.
See the [library boundary](PORTABLE_MS.md#portability-boundary).

Radio time comes from received downlink slots. Management and health timers
do not invent TDMA ticks. Backend `None` supports offline management but does
not simulate registration, calls or speech.

The SDR receives the serving cell and transmits on granted uplink slots.
The engine uses the received network's duplex table and fresh SYSINFO for
TX tuning. Losing or retuning the cell clears TX readiness.
The native client handles audio devices and ACELP coding.

## Selecting work is not proof of transmission

MAC can select a signalling or speech block before the device has sent it.
`tetra_ms_core::mac::ownership::Handoff` keeps the caller's buffer until the
device reports what happened. It allows one selected item at a time; the
normal MAC queue limits do not change.

| Feedback | Meaning |
| --- | --- |
| `Deferred` | Still pending; keep the buffer |
| `Refused` | Rejected before transmission |
| `Complete` | The transport proved full physical completion |
| `PartialUnknown` | Some transmission may have happened |
| `RestoreFailed` | The transport could not restore the expected state |

Cancellation prevents more work but keeps an already selected buffer until
its final result. Old results cannot update a newer/reset operation.
Construct MAC with `Default` or `init_in_place` and keep its handoff object
alive across reset.

The current device interface proves sample generation, not full RF emission.
That difference matters:

- Default `UmacMs::new` / `try_new` use `CompletionPolicy::LegacyGeneration`.
  Their completion means generated samples under the older behavior.
- `UmacMs::new_physical` / `try_new_physical` use strict physical feedback for
  reserved/direct/traffic work. Without real completion evidence, the result
  is unknown, not successful.
- A device with that evidence can call `PhyMs::physical_feedback`.
  Strict physical random access is not supported by this adapter.

`physical_recovery` / `take_physical_recovery` return an uncertain result
with its actual payload. The caller must take responsibility before another
physical selection. Do not retry an uncertain transmission automatically.

The older native reserved/traffic APIs and C ABI v1 remain selection-based
interfaces. Their receipt handles do not prove physical emission. Offline
tests do not qualify RF timing or interoperability.

## What is supported

| Area | Implemented | Limits |
| --- | --- | --- |
| PHY/LMAC | Downlink sync/demodulation, NUB/CUB uplink, control/TCH/S coding and STCH stealing | Other modulation modes; device timing needs qualification |
| MAC | AACH/SYSINFO/RESOURCE/FRAG/END receive, identity filtering, access and fragmentation | No encrypted fragments or full extended allocations; bounded queues |
| LLC | Basic-link sequencing, acknowledgements, checked/generated FCS and retries | Duplicate downlink delivery remains possible |
| MLE | Ordered initial selection, manual survey/camp, suitability, BREAK/REOPEN and routing | No full neighbour handover or strongest-cell ranking |
| MM | ITSI attach, retry/reject, group affiliation, detach, supported location updates and optional class-1 TAA1 authentication | No alias adoption, TAA2/OTAR, energy economy or enable/disable |
| CMCE | Group/individual/duplex calls, floor control, restoration, DTMF and call arbitration | No full supplementary-service implementation |
| SDS | Data/status and supported SDS-TL handling | No concatenated messages; durable result limits below |
| Speech | Downlink bits/BFI and grant-checked uplink bits | No in-stack ACELP codec or audio device |
| Host | Codeplug versions, shared contacts/history/outbox, health and radio restart | No exactly-once RF guarantee or automatic speech recording |

There is no base-station or monitor runtime, DMO, air encryption or SNDCP
packet-data service. Declared message types do not mean every procedure works.
The [SAP catalogue](MS_USER_SAP.md) marks implemented, partial and unsupported
procedures. The [supplementary-service catalogue](MS_TNSS_CATALOG.md) does the
same for TNSS.

Carrier hints such as `rx_only` are kept for imports but are not an enforced
TX lock. An empty affiliation list does not disable registration.

## Clients and stored history

One configured listener serves the editor and `/ms`, using
`magentastation-host-v1`. Clients sign in and receive their allowed roles.
Several management clients can coexist with one radio controller.
Opening the editor does not take control from the native MMI.

Each connection starts with current state. Slow clients disconnect and reload
that state. Old-session commands and speech cannot control a new session.
Disconnect stops client transmit intent without deregistering the station.
PTT/release uses reliable commands; expired speech is dropped.

The station records messages and calls even without an MMI. Contacts and read
state are shared. Frontend caches are not the authority.
`recording_gaps` notes known lost observations or an uncertain history ending;
it does not contain audio.

The outbox separates a saved job, stack acceptance, transmission and a remote
report. Retained destination/protocol/reference bindings match unambiguous
delivery/read reports across ordinary restarts; ambiguous reports remain
unmatched. The backend still cannot match a local physical-transfer result to
every send. Acceptance is not "sent" or "delivered", and restored uncertain
sends are not automatically repeated.

On a scan retune, receive synchronization starts at the next actual input
sample's counter, not at sample zero. This alignment is not evidence of sample
loss. Real subsequent discontinuities are reported separately. An engine that
is running but has no usable received cell is still OutOfService; process
readiness does not prove RF service.

See the [API guide](../examples/ms-interface/README.md) and
[exact host contract](../bins/magentastation/HOST_API.md). The native MMI is
a separate consumer; this repository does not change it.

## Transport choice

WebSocket with JSON gives browsers and native clients one bidirectional API.
It carries commands, observations and coded speech. It does not need a browser
proxy, protobuf toolchain or separate settings service.

JSON is less compact than binary speech. Protobuf would shrink some payloads,
but would not fix TCP blocking or prove RF delivery. Keep large management
transfers on a separate authenticated management connection while audio runs;
both connections still use the same listener.

The [offline regression](../bins/magentastation/tests/persistent_host.rs)
measures control round trips while two clients read a large saved codeplug.
That is a software check, not a live speech, RF or storage-media guarantee.
Change the encoding only if target measurements show a real need.

## Source map

Adapter paths start at `crates/tetra-entities/src`; portable paths start at
`crates`.

| Layer | Host adapter | Portable code |
| --- | --- | --- |
| LLC | `llc/llc_ms.rs`, `llc/ms_adapter.rs` | `tetra-ms-core/src/llc.rs` |
| MAC | `umac/umac_ms.rs`, `umac/subcomp/ms_*.rs` | `tetra-ms-core/src/mac/`, `random_access.rs`, `reassembly.rs` |
| MLE | `mle/mle_ms.rs` | `tetra-ms-core/src/mle.rs` |
| MM | `mm/mm_ms.rs` | `tetra-ms-core/src/mm.rs` |
| CMCE/SDS | `cmce/cmce_ms.rs`, `cmce/subentities/` | `tetra-ms-core/src/cmce.rs`, `sds.rs` |
| Coding | `lmac/lmac_ms.rs`, `lmac/components/` | `tetra-phy-core/src/` |
| PHY | `phy/phy_ms.rs`, `phy/components/` | Caller/device adapter |

Shared network PDU parsers are needed to receive infrastructure messages.
Older `bluestation-*` identifiers and enum positions remain compatibility
names; they do not enable a base-station runtime.

# MS architecture and limitations

MagentaStation implements the mobile-station side of TETRA V+D.
[BlueStation](https://github.com/MidnightBlueLabs/tetra-bluestation) is its
original project and base-station counterpart. The implementation references
ETSI TS 100 392-2 V3.10.1 (2023-03).

## Components

```text
Slint MMI or another application (UI, microphone/speaker, ACELP)
    | outbound client -> MS-owned WebSocket: versioned JSON text sessions
Application/platform adapters (tetra-entities, tetra-config)
    | events and actions
tetra-ms-core (LLC, MAC/RA/reassembly, MM, MLE, CMCE, SDS)
    |
tetra-ms-types (TDMA, identities, packed bits, frequencies)

Host PHY/LMAC -> tetra-phy-core (logical-channel coding)
    |
SoapySDR: receive downlink, transmit granted uplink bursts
```

The protocol state machines live in the allocator-free core. Application adapters
translate SAPs/buffers, track receipts, queue speech, log events, and handle
configuration, threads and drivers. The optional C ABI exposes independently
owned protocol components; it is not another implementation of the stack.

Portable types in `tetra-ms-types` need neither `std` nor an allocator by default.
The application-support crates use `std`, allocating buffers and shared metadata;
they are not GUI-specific and can run on headless or embedded-Linux hosts.
An OS-less target supplies its own HAL and calls the portable libraries.
See the [dependency boundary](PORTABLE_MS.md#portability-boundary).

`MessageRouter` takes its protocol clock from recovered downlink slots.
While unsynchronized it can service configuration/state management, but does
not invent TDMA ticks. `backend = "None"` is an offline management backend,
not a radio simulator.

The SDR receives the serving-cell downlink and transmits discontinuous uplink
bursts. The uplink carrier comes from SYSINFO; PHY rejects bursts before the
TX retune. Speech coding runs in the external application, not the radio.

### Physical ownership

Native `tetra_ms_core::mac::ownership::Handoff` retains one caller-owned immutable
signalling/traffic payload. `select_reserved`, `select_fragment`, and
`select_traffic` select work, not emission. MAC's existing queue capacities are
unchanged. A second selection returns bounded backpressure while feedback is
missing, including while the retained attempt has been cancelled.

Feedback distinguishes `Deferred` (keep ownership), `Refused` (before emission),
`Complete`, `PartialUnknown`, and `RestoreFailed`. Terminal feedback returns the
exact selected payload for caller-driven recovery, not automatic retransmission.
In the strict API only full physical completion advances a reserved continuation; completing an
intermediate block does not complete the SDU receipt. Cancellation revokes future
work but retains the old payload until terminal feedback. Reset epochs and attempt
sequences do not wrap; old/cancelled completions cannot mutate newer MAC state.
Keep the handoff paired with its MAC and alive across reset. Construct MAC through
`Default` or `init_in_place`; its ownership fields are private.

Desktop UMAC/LMAC/PHY carry revocable physical attempts through SAP envelopes.
Queueing or channel encoding does not mark a receipt transmitted. A PHY transport
error/retune after presentation is `PartialUnknown`; a readiness rejection before
presentation is `Refused`. The current device API's generation frontier proves
only sample generation, **not full physical emission**.

Default `UmacMs::new`/`try_new` preserve desktop progression using explicit
`CompletionPolicy::LegacyGeneration` and `TxAttempt::new_legacy`. Frontier
retirement emits distinct `TpGenerationFeedback`/`TmvGenerationFeedback`, not
physical `Complete`. `Handoff::legacy_generation_complete` returns a separate
`LegacyCompletion` without any physical disposition and advances only the legacy
compatibility state. The legacy LLC receipt may become “transmitted” at this
generation-feedback boundary, never when queued; this means transport generation
under the compatibility contract and is **not physical emission evidence**.

`UmacMs::new_physical`/`try_new_physical` opt into strict reserved/direct/traffic
handoffs using `CompletionPolicy::Physical` (`TxAttempt::new`). For these attempts,
frontier retirement is `PartialUnknown`, never a fabricated physical completion.
A transport with genuine completion evidence can explicitly call
`PhyMs::physical_feedback`; mocked offline tests exercise that path. Desktop
random access remains explicitly legacy even with these constructors; strict
physical desktop RA is unsupported. The current device interface cannot
independently prove full emission or restoration failure.
Desktop `UmacMs::physical_recovery`/`take_physical_recovery` expose one retained
uncertain outcome with its actual payload and receipt reporter. It blocks further
physical selection until the application takes recovery responsibility. The
legacy receipt remains pending: an uncertain emission is neither a successful
transmission nor a pre-emission rejection that could trigger automatic retries.
This retained outcome survives reset; no uncertain payload is replaced by a
receipt-only placeholder.

Legacy native `reserved`/`traffic` and C ABI v1 remain eager selection adapters.
C v1's fixed action layouts do not support the physical attempt/retention
contract; receipt handles alone must not be interpreted as emission evidence.
This API and its offline tests do not qualify RF timing or interoperability.

## Capabilities and limits

| Area | Implemented | Not implemented / limits |
| --- | --- | --- |
| PHY/LMAC | Downlink sync/demodulation, NUB/CUB uplink, control/TCH/S coding and STCH stealing | Other modulation modes; sample transport remains driver-dependent |
| MAC | AACH/SYSINFO/RESOURCE/FRAG/END receive, identity filtering, random/reserved access and fragmentation | Encrypted fragments, extended allocation procedures; bounded queues |
| LLC | Basic-link sequencing, early/piggyback/automatic ACKs, FCS and retries | Duplicate downlink delivery is retained; an outbound FCS flag does not append an FCS |
| MLE | Initial selection, ordered scanning, manual survey/camp, network/class suitability, BREAK/REOPEN and routing | Full neighbor reselection/handover; no strongest-cell ranking |
| MM | ITSI attach, retry/reject handling, group affiliation, detach and supported location updates | Alias adoption, authentication/OTAR, energy economy and enable/disable |
| CMCE | Group, individual and duplex calls, floor control, restoration paths, DTMF and concurrent-call arbitration | Full supplementary services |
| SDS | Data/status, SDS-TL transfer/report/ACK tracking, delivery/read reports and cancellation | Concatenated messages |
| Speech | Decoded downlink bits/BFI and grant-gated uplink bits | No in-stack ACELP codec or audio device |
| Interfaces | TNMM/TNCC/TNSDS, state, codeplug/config persistence and supervised restart | Management is application-defined, not standardized PEI |

There is no BS or monitor runtime, DMO, air-interface encryption or SNDCP
packet-data service. Carrier override hints (including `rx_only`) are stored
but not enforced by the radio; see the [configuration reference](MS_CONFIG.md#carrier-overrides).
Schema entries for dormant procedures do not imply those procedures work.
The [user-SAP catalog](MS_USER_SAP.md) distinguishes standardized primitives,
implemented subsets, schema-only types and custom extensions.

The default std application gateway listens on loopback port 9100, `/ms`, and
shares one full-duplex connection for commands/responses/events/speech.
Authentication and schema negotiation precede controller ownership; a shared
router snapshot orders registration and call/floor state against later events.
Session revocation fences queued/deferred commands and controller audio/TX,
without deregistering the radio or clearing receive-only calls. Slow critical
consumers disconnect/resnapshot; speech expires. This is implementation-defined
platform policy, not portable core behavior or standardized PEI.
See the [wire contract](../examples/ms-interface/README.md) for all bounds and
explicit legacy compatibility. The old Slint MMI requires migration or Legacy mode.

Software regression and cross-compilation do not establish live RF
interoperability. Driver/sample timing, RF performance and embedded stack
watermarks must be measured on the target setup.

## Source map

Adapter paths below are relative to `crates/tetra-entities/src`; portable paths
are relative to `crates`:

| Layer | Application/platform adapter | Portable implementation |
| --- | --- | --- |
| LLC | `llc/llc_ms.rs`, `llc/ms_adapter.rs` | `tetra-ms-core/src/llc.rs` |
| MAC/RA | `umac/umac_ms.rs`, `umac/subcomp/ms_*.rs` | `tetra-ms-core/src/mac/`, `random_access.rs`, `reassembly.rs` |
| MLE | `mle/mle_ms.rs` | `tetra-ms-core/src/mle.rs` |
| MM | `mm/mm_ms.rs` | `tetra-ms-core/src/mm.rs` |
| CMCE/SDS | `cmce/cmce_ms.rs`, `cmce/subentities/` | `tetra-ms-core/src/cmce.rs`, `sds.rs` |
| Coding | `lmac/lmac_ms.rs`, `lmac/components/` | `tetra-phy-core/src/` |
| PHY | `phy/phy_ms.rs`, `phy/components/` | Platform adapter |

Shared network PDU parsers remain because receiving infrastructure messages is
part of MS operation. Existing `bluestation-*` interface identifiers and legacy
external enum slots are compatibility vocabulary, not BS runtime selection.

See [setup](MS_GETTING_STARTED.md), [configuration](MS_CONFIG.md),
[application interface](../examples/ms-interface/README.md) and
[portable Rust/C integration](PORTABLE_MS.md).

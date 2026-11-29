# Portable MS libraries

The portable libraries provide allocator-free `no_std` protocol components
and logical-channel coding. The caller supplies time, entropy, transport
completion, configuration and action routing.

| Crate | Contents |
| --- | --- |
| `tetra-ms-types` | Addresses, TDMA arithmetic, bounded packed bits, carrier/duplex arithmetic |
| `tetra-ms-core` | LLC/FCS, MAC/random access/reassembly, MM, MLE, CMCE/floor control and SDS |
| `tetra-phy-core` | CRC, scrambling, interleaving, convolutional/Viterbi, RM coding and traffic reorder |
| `tetra-ms-ffi` | Optional C ABI for seven independently owned components |

Default portable builds use neither `std` nor `alloc`, sockets, filesystem,
audio, a logger, locks or an OS scheduler. Optional `desktop-codecs` on types
enables serde/bitcode representations; `std` enables host conveniences/examples.
Application adapters own SAP/BitBuffer conversion, logging, RNG, reporter sidecars,
speech FIFOs, TOML and platform I/O. See the [source map](MS_MODE.md#source-map).

## Dependencies

```text
magentastation -> tetra-entities -> tetra-ms-core -> tetra-ms-types
                   |              tetra-ms-ffi ------^
                   +-> tetra-phy-core
                   +-> tetra-pdus -> tetra-core, tetra-saps, tetra-config
                   +-> tetra-core, tetra-saps, tetra-config

tetra-saps   -> tetra-core
tetra-config -> tetra-core, tetra-ms-core [shared MM configuration bounds]
tetra-core   -> tetra-ms-types [desktop-codecs]
```

`tetra-ms-ffi` is optional: Rust callers can depend directly on the core.
`tetra-phy-core` has no runtime dependencies.

## Portability boundary

| Layer | Dependencies and role |
| --- | --- |
| `tetra-ms-types`, `tetra-ms-core`, `tetra-phy-core` | Default builds are `no_std` and allocator-free; protocol types, state machines and coding have no OS or device dependency |
| `tetra-core` | `std`-based application support: allocating `BitBuffer`, shared atomic receipts, logging and metadata; addresses and TDMA types reexport `tetra-ms-types`, and frequency arithmetic delegates to it |
| `tetra-saps`, `tetra-pdus`, `tetra-config` | Application SAP/PDU representations and TOML/codeplug support; they depend on `tetra-core` and other `std`-based libraries |
| `tetra-entities` and `magentastation` | Host/platform integration: entity routing, sockets, threads, persistence and SoapySDR sample I/O |

`std`-based does not mean graphical-desktop-only. These crates support headless
and embedded-Linux processes as well as workstation applications. Some wire
vocabulary is shared, but its allocating application representation is distinct
from the bounded core representation.

The existing feature name `desktop-codecs` is retained for compatibility. It
adds serialization through the workspace's serde/bitcode dependencies; it is
not the default allocator-free build and does not add a GUI or another protocol
implementation. The `desktop` Rust example name is also retained.

On an OS-less target, depend on the portable libraries and provide HAL/sample
transport, scheduling, entropy and other platform services outside them.
Using `no_std` libraries does not by itself supply a device driver.

## Rust components

| Component | Caller-driven boundary |
| --- | --- |
| `llc::LlcCore` | `new`/`init_in_place`, `reset`, `handle(now, event)`, `poll_action`, `status` |
| `mac::MsMac` | `init_in_place`/`reset`, `submit_sdu`, `tick`, `resource_event`, `aach`, `allocate`, `grant_fragment`, `reserved`, `traffic`, `snapshot` |
| `random_access::MsRandomAccess` | `initiate_request`, `entropy_needed`, `select_downlink_slot_for`, `physical_feedback`, `on_physical_resource`, `cancel`, `status`; legacy eager adapters remain available |
| `reassembly::MsReassembly` | `init_in_place`/`reset`, `first`, `next`, `age`, `completed`, `release`, `status` |
| `mle::MleCore` | Initialization, `handle(config, event)`, `pop_action`, typed state |
| `mm::MmCore` | Initialization, `handle(event)`, `poll_action`, registration/service state |
| `cmce::CmceCore` | Initialization, `push_event(now, event)`, `pop_action`, `status`, `receive_traffic`, `transmit_target` |
| `sds::SdsCore` | Initialization, `push_event`, `pop_action`, `status`, `cancel` |
| `tetra_phy_core` | Checked control/speech encode/decode and Viterbi operations with caller-owned workspaces |

### Events, actions and ownership

Call the component with typed input, drain its actions, and execute platform
work after the call returns. Input `BitView`s borrow bytes only for the call;
actions own bounded packed buffers. Views are MSB-first with checked fixed-width
offsets, not host-endian casts.

Supply recovered, ordered TDMA time. There is no implicit clock or sleep.
MM ticks carry elapsed slots and detach disposition. MM attachment actions
preserve acknowledged class/lifetime metadata in typed `GroupAttachments`
without enlarging the component. ABI v1 MM lists remain GSSI-only.
MAC entropy requests
describe the required draw; the adapter supplies `RaChoices`. No RNG callback
enters the core. MLE policy slices are borrowed only during `handle`;
scan/survey carrier lists are bounded snapshots.

LLC inputs include send, receive, transmission feedback and end-of-tick.
Actions include transmit, deliver and completed. Acknowledged commands retain
their key until the completed action is consumed. Every MAC attempt has a
distinct `Receipt { epoch, sequence }`: feed back the actual attempt, not an
old receipt or an enqueue event.

`Transmitted` or `Rejected` feedback starts T251 (16 slots); N252 allows three
retransmissions. `Deferred` keeps ownership without starting the timer: the
transport must later provide another disposition for that attempt. An early
network ACK can unblock stop-and-wait before local bookkeeping catches up;
it must not invent a local transmitted receipt.

MAC uses numeric `u32` receipt handles. Application atomic/heap reporters are
sidecars, not protocol payloads. Audio FIFOs also remain outside CMCE calls.
Reset cancels pending work, clears state in place and advances the receipt
epoch; the adapter must notify its callers and discard old transport work.
Do not initialize a live object again instead of resetting it.

#### Physical selection and recovery

RA `select_downlink_slot` returns `Selected { attempt, ul_time, subslot }`,
not an emission. `physical_feedback` accepts the exact epoch/sequence and
recovered completion time. `Deferred` retains the one outstanding attempt;
another selection returns `Busy`. `Refused` means no emission and consumes
neither Nu nor WT. `Complete`, `PartialUnknown` and `RestoreFailed` count a
potential transmission and start WT. Partial/unknown emission must never be
reported as a pre-emission refusal. Restoration/fault inhibition is caller-owned.
Cancellation invalidates old RA feedback without modifying a newer attempt.
Emission feedback time must not precede the selected uplink slot. Identifiers
are scoped to the live component; exhausted epochs cannot be revived by
repeated cancellation. Never reinitialize a live owner to reuse old identifiers.

Use `AccessRequest` to supply the PDU priority, optional subscription-class
bitmap and bounded valid group list. Restrictions require an invited/member
class intersection and membership of the restricted GSSI in the MS's valid
groups, not equality with the message destination. Unknown subscription
information has the standards-defined migration exemption. Only priority 7
on code A bypasses these restrictions; Nu=0 remains unavailable. The contextual
selection API rechecks changed ACCESS-DEFINE parameters. Timeslot-pointer
bitmaps refer to logical paired slots, not the physical `+2` scheduling label.

MAC `mac::ownership::Handoff` retains one immutable signalling/traffic payload.
Use its `select_reserved`, `select_fragment` or `select_traffic`, then report
the exact `AttemptId`. Missing feedback blocks selection across handoffs.
Reserved-plan advancement occurs only on complete emission. Terminal failure
revokes the tail and returns the selected payload and its original receipt;
it does not silently transmit the remainder in an ungranted slot. Cancellation
and reset revoke future authorization but the old handoff stays alive until
its old physical completion closes. Check `is_authorized` again before
platform work; check completion ownership before applying protocol effects.
Do not replace a retained handoff with a receipt-only record.
Protocol ownership authorization is not hardware authorization. After unknown
emission or failed restoration, inhibit platform work until recovery; no
library selection or generation feedback proves a restored radio.

Legacy RA polling assumes immediate emission. Legacy MAC `reserved`, `traffic`
and ABI-v1 transmission actions are eager handoffs, not physical receipts.
They remain compatibility interfaces; physical integrations must use the
ownership APIs rather than reinterpret existing ABI-v1 fields.

The default desktop adapter explicitly uses `CompletionPolicy::LegacyGeneration`.
It closes MAC ownership through `legacy_generation_complete`, returning a
distinct `LegacyCompletion` after the sample-generation frontier passes.
It never turns that frontier into a physical `Complete`, and does not mark a
reporter transmitted at queue time. This preserves host progression but is
**not emission/restoration evidence**. Strict MAC constructors use physical
feedback instead; unknown feedback retains payload/recovery under backpressure.
Desktop RA remains the explicitly legacy adapter, not a strict physical RA
integration. Callers requiring strict RA use the native selection/feedback APIs.
Rust consumers with exhaustive action/error matches must handle the new
selection and suppression variants. Existing default wire encodings and
ABI-v1 field layouts/meanings are unchanged.

#### Receive-only admission

`admission::AdmissionMode::ReceiveOnly` is explicit protocol policy, not
`Camp { register: false }`. Set it on **every participating** LLC, MAC, RA,
MLE, MM, CMCE and SDS component before delivering input. Mode changes with
live work are refused; explicitly cancel/reset and notify owners first.
Reset preserves admission. Initial construction defaults to active.

Receive-only rejects local uplink, registration, floor and SDS commands.
LLC still delivers acknowledged downlink payloads but creates no automatic
ACK. MLE keeps serving-cell/display information and emits
`RegistrationSuppressed` instead of network activation. CMCE preserves call
classification/receive routing without a transmit grant; automatic signalling
and SDS reports have visible suppression actions. This is a library contract,
not a complete hosted receiver or proof of passive firmware integration.

#### Decoded control metadata and block identity

RESOURCE exposes optional raw `power_control`. SYSINFO exposes CSCH count,
TX-max, access thresholds/parameter, downlink timeout and optional CCK ID.
Reserved codes are retained; these fields imply neither a qualified power
mapping nor permission to transmit.

##### Pure BSCH/SYNC candidate inspection

`mac::downlink::sync_metadata(BitView<'_>) -> Result<SyncMetadata, DecodeError>`
reads a complete synchronization candidate without consulting configuration,
home-network values or cached serving-cell data. The owned, `Copy` result contains
`header: SyncHeader` and `mle: mle::SyncMetadata`; it retains no borrowed input.
It does not modify MAC, MLE, MM, clock, scrambler or queued actions.

Input is at least **60 MSB-first information bits**, starting at the MAC system
code: 31 MAC-SYNC bits followed immediately by 29 D-MLE-SYNC bits. The caller
must already have performed **FEC decoding and RF CRC validation**; this parser
does neither. Do not pass coding, CRC or burst framing bits. Trailing bits are
ignored, and checked `BitView::window` offsets are relative to the supplied view.

| Record | Fields, in wire order (bit widths) |
| --- | --- |
| `header` | `system_code` (4), `colour_code` (6), `time.t` (2, wire value + 1), `time.f` (5), `time.m` (6), `sharing_mode` (2), `ts_reserved_frames` (3), `u_plane_dtx` (1), `frame_18_ext` (1), `reserved` (1) |
| `mle` | `mcc` (10), `mnc` (14), `neighbor_cell_broadcast` (2), `cell_load_ca` (2), `late_entry_supported` (1) |

`header.sdu_offset` is 31; `header.time.h` is zero because SYNC carries no
hyperframe number. Frame 1..=18 and multiframe 1..=60 are validated.
Every two-bit timeslot encoding maps to 1..=4; an out-of-width value is not
representable in the wire input. Short headers or payloads return
`DecodeError::Bits(BitError::Truncated)`, and invalid TDMA values return
`DecodeError::Bits(BitError::InvalidValue)`. Fixed-width reads bound the other
fields; raw codes (including reserved system/sharing/frame encodings, country
and network codes, and a nonzero reserved bit) are exposed rather than assigned
consumer policy.

`mle::SyncMetadata::parse(BitView<'_>) -> Result<Self, BitError>` also exposes
the pure 29-bit payload parser, starting at MCC. Normal `MleEvent::Sync` uses
that same parser before applying policy/state changes. The original
`downlink::Sync` shape, `downlink::sync` signature and intentional **31-bit
header-only** behavior remain unchanged.

Inspect first, then explicitly apply using existing APIs. This example's
network/colour comparison is caller policy, not automatic selection:

```rust
use tetra_ms_core::{
    mac::{downlink, MsMac},
    mle::{MleConfig, MleCore, MleEvent, Network},
    types::BitView,
};

// Information bits only; the caller has already checked FEC/RF CRC.
let bytes = [0xa9, 0x79, 0x79, 0xda, 0x77, 0x00, 0x0d, 0x30];
let bits = BitView::new(&bytes, 60).expect("complete input");
let serving_network = Network { mcc: 238, mnc: 6 };
let serving_colour = 37;
let config = MleConfig {
    home_network: serving_network,
    allowed_networks: &[],
    subscriber_class: None,
};
let mut mac = MsMac::default();
let mut mle = MleCore::new();

let candidate = downlink::sync_metadata(bits).expect("valid SYNC fields");
let network = Network { mcc: candidate.mle.mcc, mnc: candidate.mle.mnc };
if network == serving_network && candidate.header.colour_code == serving_colour {
    let offset = candidate.header.sdu_offset;
    let payload = bits.window(offset, bits.len() - offset).expect("checked boundary");
    mle.handle(config, MleEvent::Sync(payload)).expect("MLE application accepted");
    mac.adopt_sync(downlink::sync(bits).expect("already validated header"));
}
```

Production callers must handle application errors/backpressure and drain/route
MLE actions through their existing adapters. Probe success is not a state
commit, an RF-integrity result or registration authorization; clock/scrambler
and cross-component application ordering remain caller-owned. Rust metadata
records are not a new C ABI; ABI-v1 layouts and buffer ceilings are unchanged.

`mac::receive::BlockTracker` correlates receive epoch, cell epoch, recovered
slot, logical channel and full/first/second block. Advance the stack only on
an advanced/gap slot; a gap is not an access opportunity. Check eligibility
before delivery and commit only after successful canonical processing,
including downstream capacity checks. Failed early probes remain eligible.
SCH/F is one full block, never two independent half blocks.

Consult the validated RESOURCE's first-half STCH feedback before decoding
half two. Both LI62 and LI63 signal stealing, including a null or foreign
RESOURCE; LI63 also starts fragmentation (TS 100 392-2, clause 21.4.3.1).
Full SCH/F fragmentation is not half-slot stealing. MAC-U-SIGNAL remains a
typed `Unsupported::USignal`; delayed fragment grants return
`GrantError::Delay`. No independent delayed-grant/RF vectors or support for
those procedures is implied.

#### Registration advertisement

`mm::RegistrationConfig` is borrowed by `handle_with_registration`; it adds
no retained encoding-policy storage. `ClassOfMs` supports validated clear-mode
voice/version/CLCH claims, and initial optional class, SSI, MNI, groups,
LA-append request and stay-alive fields. Unsupported capability/security or
economy-mode combinations are errors. The caller owns the truth of these
claims; selecting a class does not implement or qualify voice.

Defaults preserve the original minimal initial/retry demands and command
response class `0x180060` bit-for-bit. For example,
`ClassOfMs::clear_mode(false, false, 0)` advertises a bounded clear-mode class
without claiming voice. Retries remain minimal.

### Bounds and errors

| Resource | Bound |
| --- | ---: |
| LLC acknowledged / unacknowledged uplinks | 8 / 8 |
| LLC scheduled ACKs / tracked SSI sequences | 8 / 8 |
| LLC actions | 24 |
| Encoded LLC PDU | 2688 bits / 336 bytes |
| MAC queued transfers / reserved slots | 16 / 6 |
| MAC audio frames / stolen blocks / filter groups | 4 / 16 / 256 |
| Downlink fragment chains | 4, each 4096 bits |
| MM groups / actions | 63 / 8 |
| MLE candidates / identities / actions | 256 / 64 / 8 |
| CMCE calls / originations / actions | 16 / 16 / 40 |
| SDS actions / tracked references | 4 / 256 |

LLC PDU capacity includes the header. Maximum SDUs are 2683 bits for BL-DATA,
2682 for piggybacked BL-ADATA and 2684 for BL-UDATA. Capacity and queue errors
are explicit; drain actions before retrying. MAC's drop-oldest queue policy
returns the displaced handle so the adapter can notify its owner.

Each reassembly chain expires strictly more than 40 slots after its last
fragment. An oversized first fragment is rejected; continuation overflow aborts
that chain. Completed data remains borrowed until `release`.

Invalid time/configuration, malformed/truncated bits, invalid FCS, unsupported
PDUs, capacity, queue exhaustion and stale receipts have distinct errors.
Check them at every boundary. Unmatched network ACKs are counted in status;
stale local transport receipts are errors.

LLC still delivers duplicate downlink data, and an outbound FCS flag does not
append an FCS. Empty FCS calculation returns the all-ones initial value;
truncated received FCS is an error. These are behavior details callers should
not replace with assumptions.

### Host and embedded Rust callers

The application LLC adapter is
[`llc/ms_adapter.rs`](../crates/tetra-entities/src/llc/ms_adapter.rs).
It preserves SAP metadata and bridges transport receipts without owning retry
or sequence decisions. A minimal host caller is:

```sh
cargo run -p tetra-ms-core --features std --example desktop
```

The [embedded example](../crates/tetra-ms-core/examples/embedded.rs) is a
`#![no_std]` library with initialization, input/feedback, ticks and action
polling. It does not impose a board runtime or panic handler:

```sh
rustup target add thumbv8m.main-none-eabihf
cargo build -p tetra-ms-core --no-default-features --example embedded --target thumbv8m.main-none-eabihf
```

Give `init_in_place` exclusive, aligned `MaybeUninit` storage in task-owned or
static memory. Avoid constructing a large temporary with `new()` on a small
task stack and moving it afterward. Serialize access externally. Input/output
objects, actions in flight and coding scratch also need memory budgets.

Cross-layer examples:
[acquisition/registration](../crates/tetra-ms-core/tests/portable_registration.rs),
[fragmented receive and ACK](../crates/tetra-ms-core/tests/portable_receive.rs),
and [MLE details](PORTABLE_MLE.md).

## Versioned C ABI

Every component uses ABI version 1. Headers document event/action integers,
bounds and errors; the caller routes actions between components.

| Component | Header | Export prefix | Operations after prefix |
| --- | --- | --- | --- |
| LLC | `tetra_ms.h` | `tetra_ms_` | `abi_version`, `core_size`, `core_align`, `init`, `reset`, `push_event`, `poll_action`, `get_status` |
| MAC/RA | `tetra_mac.h` | `tetra_ms_mac_` | `abi_version`, `storage_size`, `storage_align`, `init`, `reset`, `push_event`, `entropy_needed`, `poll_action`, `get_status` |
| MLE | `tetra_mle.h` | `tetra_mle_` | `abi_version`, `core_size`, `core_align`, `init`, `reset`, `configure`, `push_event`, `poll_action`, `get_status` |
| MM | `tetra_mm.h` | `tetra_ms_mm_` | `abi_version`, `storage_size`, `storage_align`, `init`, `reset`, `push_event`, `poll_action`, `get_status` |
| CMCE | `tetra_cmce.h` | `tetra_cmce_` | `abi_version`, `core_size`, `core_align`, `init`, `reset`, `push_event`, `poll_action`, `get_status` |
| SDS | `tetra_sds.h` | `tetra_sds_` | `abi_version`, `core_size`, `core_align`, `init`, `reset`, `push_event`, `poll_action`, `get_status` |
| Reassembly | `tetra_reassembly.h` | `tetra_ms_reassembly_` | `size`, `init`, `reset`, `push`, `poll`; shares the common ABI version |

Headers are in [`crates/tetra-ms-ffi/include`](../crates/tetra-ms-ffi/include).
Size/alignment queries describe required opaque storage, not Rust layout.
Lengths, enums and booleans are fixed-width integers. Structures carry
size/version headers; no Rust references, `usize`, callbacks or allocation
ownership cross the boundary.

Additive extensions keep all existing ABI-v1 layouts/field meanings:
`tetra_admission.h` supplies component admission setters,
`tetra_mac_metadata.h` supplies checked 44-byte raw metadata decoding, and
`tetra_mm.h` supplies caller-owned registration options. Set admission on all
participating components; a single setter is not a global switch.

```c
#include "tetra_ms.h"
static struct tetra_ms_storage llc_storage;

int32_t start_llc(uint32_t own_issi) {
    struct tetra_ms_config config = {
        sizeof(config), TETRA_MS_ABI_VERSION, own_issi
    };
    return tetra_ms_init(&llc_storage, sizeof(llc_storage), &config);
}
```

See the linked [C caller](../crates/tetra-ms-ffi/tests/smoke.c). Initialize
event/output headers, check each result, and poll until `TETRA_MS_EMPTY`.
An invalid output header does not consume an action; `EMPTY` leaves output
untouched. Reassembly polling consumes a completed chain only after validation.

Storage must stay live and aligned. Other pointers must reference correctly
sized live objects and not overlap storage or each other. Null/alignment/range
checks do not validate arbitrary dangling pointers. The private magic marker
does not make uninitialized storage valid.

`std` builds catch unwinding at the ABI boundary and report `PANIC`; do not
reuse a panicked instance. Embedded builds use the firmware's panic policy.
The optional `standalone` feature supplies a halting handler for a freestanding
archive; do not combine it with the firmware's own handler:

```sh
cargo rustc -p tetra-ms-ffi --lib --release --target thumbv8m.main-none-eabihf --features standalone --crate-type staticlib -- -C panic=abort
```

The protocol/types/PHY rlibs supply no panic handler. The final application
must have exactly one panic owner; a panic must not unwind into C or return
success. Fault/watchdog/cutoff handling and inhibition of a poisoned actor
remain application-owned. A standalone MS archive is not proof of linkage
with an external codec archive or a unified runtime.

### C ABI storage

Sizes in bytes:

| Component | Opaque storage / alignment | Config | Event | Action | Status |
| --- | ---: | ---: | ---: | ---: | ---: |
| LLC | 16384 / 4 | 12 | 388 | 392 | 24 |
| MAC/RA | 32768 / 4 | 1072 | 1712 | 1288 | 3444 |
| MLE | 8192 / 4 | 272 | 1584 | 880 | 112 |
| MM | 4608 / 4 | 272 | 884 | 880 | 324 |
| CMCE | 20480 / 8 | 16 | 392 | 444 | 1180 |
| SDS | 4096 / 8 | 8 | 372 | 372 | 1068 |
| Reassembly | 2304 / 4 | N/A | 548 | 548 | N/A |

Opaque storage totals **88832 bytes**, excluding caller event/output objects.
MAC includes random access/access parameters. The entropy-query result is
20 bytes. Overlap checks enforce the whole storage budget, not only the current
private Rust size.

## Native memory and coding scratch

The following compiler-IR measurements use `nightly-2026-11-22`
(`bdf712ee8`, LLVM 23.1.6), release opt-level 2, codegen-units 1 and panic abort.
CK803S uses abiv2/little-endian/soft-float/no-high-registers and the target JSON
SHA-256 `48cbb294b0721185f30569846a8b3027e8a81597bc64267a380e4e35578fc814`.
M33 uses `thumbv8m.main-none-eabihf`. Other compiler/target layouts are unknown
until measured. Rust private padding is not stable ABI.

| Object | CK803S bytes / alignment | M33 bytes / alignment |
| --- | ---: | ---: |
| LLC core | 14920 / 4 | 14920 / 4 |
| MAC core | 14316 / 4 | 14316 / 4 |
| Random access / access parameters | 24 / 4; 104 / 4 | 24 / 4; 104 / 4 |
| Four fragment chains | 2208 / 4 | 2208 / 4 |
| MLE core | 6416 / 4 | 6416 / 4 |
| MM core | 4524 / 4 | 4524 / 4 |
| CMCE core | 19548 / 4 | 19548 / 4 |
| SDS core | 3464 / 4 | 3472 / 8 |
| LLC event / action | 28 / 4; 368 / 4 | 28 / 4; 368 / 4 |
| Packed bits / fragment bits | 340 / 4; 516 / 4 | 340 / 4; 516 / 4 |
| Coding workspace / SB1 workspace | 2880 / 4; 1728 / 4 | 2880 / 4; 1728 / 4 |

`tetra_ms_core::DEFAULT_COMPONENT_STATE_BYTES` measures **65524 bytes** on
CK803S and **65532 bytes** on M33. The 64 KiB aggregate ceiling, LLC ceilings,
fixed buffer checks and fixed-width pointer-free C layout/storage budgets
remain enforced on every target. Private reference equalities are not
pointer-width portability requirements. Before these API changes the same
compiler measured M33's component sum as 65476; the untouched CK803S and Linux
i686 builds failed solely because their sum was 65472, not that M33 reference.
Windows i686's different alignment passed that old reference, illustrating why
pointer width alone is insufficient. This excludes
inter-object alignment, caller config/events/actions, coding workspace,
physical handoffs/block tracking, audio/DMA buffers and task stacks.
On both measured targets, a caller-owned `Handoff<u32>` is 120 bytes and a
`BlockTracker` is 20 bytes, each aligned to 4; neither is included in the sum.

Initialize `tetra_phy_core::errorcontrol::Workspace` and
`tetra_phy_core::viterbi::Sb1Workspace` in caller-owned storage with their
in-place `initialize` functions. Host adapters own boxed workspaces outside
the portable crate. Viterbi converts hard bits during metric accumulation
without a separate soft-bit array.

A **16 KiB stack** is a working full-protocol/C-boundary estimate, not a proven
worst case or hardware watermark. Include runtime helpers, callers and nested
interrupts, and remeasure for your compiler/settings. Large C storage/status
objects should not be automatic variables on a small task stack.

The all-component freestanding M33 smoke link with Clang/LLD has measured
141505 bytes text, zero data and 48540 bytes BSS with no undefined symbols.
It is a link fixture, not bootable firmware; some caller objects are automatic,
so BSS is not its whole RAM budget. This is not a CK803S C/codec/runtime link
or a current firmware flash/RAM/stack fit proof.

The packed-bit implementation has a bit-at-a-time reference and byte-chunk
implementation. Run its host microbenchmark with:

```sh
cargo run -p tetra-ms-types --features std --release --example bit_access --quiet
```

Host timings are not MCU cycle counts or end-to-end throughput.

## Build and test commands

Portable tests and checks:

```sh
cargo test -p tetra-ms-types -p tetra-ms-core --features std
cargo test -p tetra-phy-core
cargo test -p tetra-ms-ffi --features c-smoke
cargo test -p tetra-ms-ffi --features std,c-smoke
cargo clippy -p tetra-ms-types -p tetra-ms-core -p tetra-ms-ffi -p tetra-phy-core --all-targets --all-features -- -D warnings
cargo build -p tetra-ms-core -p tetra-ms-ffi -p tetra-phy-core --no-default-features --target thumbv8m.main-none-eabihf
cargo fmt --all -- --check
```

The inspect-then-apply Rust example above is checked as a Markdown doctest:

```sh
cargo build -p tetra-ms-core --locked
rustdoc --test docs/PORTABLE_MS.md --edition 2024 --extern tetra_ms_core=target/debug/libtetra_ms_core.rlib -L dependency=target/debug/deps
```

Application tests require native SoapySDR linkage, but the offline fixtures use no
device. Windows child-process tests also need its DLL directory on `PATH`:

```sh
cargo test --workspace --locked
cargo test -p magentastation --test offline_ms
cargo test -p magentastation --release --test offline_ms
cargo test -p tetra-entities --test test_offline_router
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

After building the standalone archive, a freestanding C link can be checked
with Clang, LLD and LLVM tools:

```sh
clang --target=arm-none-eabihf -mcpu=cortex-m33 -mthumb -mfloat-abi=hard -mfpu=fpv5-sp-d16 -Os -ffunction-sections -fdata-sections -ffreestanding -std=c11 -Icrates/tetra-ms-ffi/include -nostdlib -fuse-ld=lld -Wl,-e,main -Wl,--gc-sections crates/tetra-ms-ffi/tests/all_smoke_main.c crates/tetra-ms-ffi/tests/*smoke.c target/thumbv8m.main-none-eabihf/release/libtetra_ms_ffi.a -o portable-ms-smoke.elf
llvm-size portable-ms-smoke.elf
llvm-nm --undefined-only portable-ms-smoke.elf
```

The [portable workflow](../.github/workflows/portable-ms.yml) includes C11 and
C++11 header-layout checks for every component. On Windows, use native path
separators and explicitly expand the smoke-source glob. Additional targets,
such as `x86_64-pc-windows-msvc`, need their Rust target and linker installed.

Firmware must supply HAL/sample transport, scheduling, audio and panic policy.
The portable components consume logical-channel data; building/linking them
does not establish RF interoperability or target stack margins. See
[capabilities and limits](MS_MODE.md#capabilities-and-limits).

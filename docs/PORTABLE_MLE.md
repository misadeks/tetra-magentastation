# Portable MS MLE

`tetra-ms-core::mle` handles cell selection, scanning and the supported MLE
protocol. `tetra-entities::mle::mle_ms` connects it to the host application;
it does not implement a second copy of that logic.
The core depends only on `tetra-ms-types` and needs no OS or heap.

## Calling the component

Create `MleCore`, then call `handle(config, event)` with a borrowed `MleConfig`
snapshot. Supply the codeplug carriers, home/allowed networks and subscriber
class. The core checks whether a cell is suitable. The home network stays
allowed even if it is not repeated in the allowed list.
The core borrows those lists only during the call.

Drain `pop_action()` after successful events. Actions describe retunes, MAC
configuration, MM/CMCE service notifications, survey results, and uplink/downlink
data. The adapter turns them into SAP messages, keeps the associated transmission
and channel information, and logs errors.

The PHY/caller owns time and supplies `Dwell` expiry and `Monitor` heartbeat
events. The core starts no timer itself. A survey waits for SYSINFO for at most
four repeated SYNCs after the first SYNC, or eight monitoring
heartbeats since the last decodable SYNC. Survey carriers are visited once;
automatic selection wraps its cached candidate set.

## Owned behavior

- D-MLE-SYNC and complete 42-bit D-MLE-SYSINFO parsing, including tolerated
  reserved service-detail bits.
- Serving-cell identity and parameters, subscriber-class suitability,
  initial selection, automatic scanning, manual camp arming and receive-only
  surveys.
- One-shot activation and re-confirmation on location-area or system-wide-service
  changes; registration-flag/subscriber-bitmap changes alone retain the existing
  behavior.
- RSSI caching, BREAK/REOPEN idempotence and ordered MM/CMCE notifications.
- Three-bit protocol-discriminator validation, MM/CMCE/SNDCP dispatch, MM/CMCE
  uplink discriminator encoding, endpoint/link defaults, priority, emergency and
  stealing policy.
- Identity-filter and U-plane configuration routing.

`LinkParameters` and `DeliveryParameters` expose the existing protocol defaults
(including unused-field defaults) in fixed-width portable types. The adapter does
not choose these defaults. `MleState`, `pending_actions()` and the target-specific
`MEMORY_FOOTPRINT` constant support composition and memory budgeting.

Both acknowledged and unacknowledged downlinks retain identical routing.
SNDCP deliberately retains the existing CMCE destination until a separate SNDCP
entity exists. Application deliveries preserve the original BitBuffer window and
cursor representation, including the consumed discriminator.

## Bounds and errors

| Persistent resource | Bound |
| --- | --- |
| Automatic-scan carriers | 256 |
| Survey carriers | 256 |
| Groups per identity configuration | 64 |
| Queued actions | 8 |
| Downlink delivered payload | 4096 bits (`FragmentBits`) |
| Uplink PDU including discriminator | 2688 bits (`PackedBits`) |

Measured layouts use 6,412 bytes for `MleCore`, 536 per action, 24 or 40 per
event, and 68 for `MleState`. The action queue uses 4,292 bytes; each candidate
array uses 1,024 bytes. These sizes depend on the build ABI. Use
`MEMORY_FOOTPRINT` from the actual build, not these examples, for a memory budget.

The caller chooses candidate order. A scan/survey keeps the list it started
with; later edits do not replace it halfway through. Oversized input returns
`CapacityExceeded`, never a shortened list.
On `QueueFull`, drain actions and retry the same input. A failed operation
leaves state, queued actions and timer counts unchanged.
Space is reserved for the event's worst case: four actions for monitoring,
two for broadcast/dwell, one for other events that emit actions.

Malformed/truncated discriminators and broadcast PDUs return explicit errors.
Existing unsupported internal MLE PDUs and management traffic return
`UnsupportedMlePdu` / `UnsupportedManagement` without forwarding. Restoration,
handover, network-broadcast interpretation and those management protocols are
not implemented. TLMC/TLPD input primitives remain application-adapter stubs.
The application adapter logs rejected events and
marks rejected uplink reporters discarded.

### Application-adapter responsibilities

The adapter loads settings, handles application buffers/SAPs, connects device
work and logs results. Cell selection, surveys, service state and protocol
decisions stay in the core. Unsupported TLMC/TLPD inputs remain adapter stubs;
unsupported MLE/management PDUs are rejected rather than forwarded.

## Focused validation

Portable tests cover selection/survey/service behavior, bit-exact routing,
truncation, 4096-bit reassembly and atomic capacity failures. Adapter tests
cover SAP metadata/cursor shape, priority/reporter handling and channel-allocation
correlation.

```text
cargo test -p tetra-ms-core --test mle --no-default-features
cargo test -p tetra-entities mle::mle_ms::tests --lib
cargo clippy -p tetra-ms-core --no-default-features -- -D warnings
```

Also cross-check with the intended Rust target and matching toolchain.

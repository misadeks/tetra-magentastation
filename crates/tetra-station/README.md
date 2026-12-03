# Station authority

`tetra-station` is a **std-only, host-owned** library. It does not depend on
`tetra-entities`, run a service, operate hardware, or change the portable C ABI.
Keep its synchronous compilation, filesystem and SQLite calls in a bounded host
worker, never on a radio-processing thread.

## Programming

`StationDocument` is the version-2 programming aggregate. Stable IDs identify
networks, folders, talkgroups, acquisition lists, scanlists, gateways and
contacts; labels are not references. `compile(document, target)` validates the
complete graph and target limits before producing an internal **offline,
programming-only** TOML adapter and deterministic programming fingerprint. Explicit acquisition
order controls scanning. Empty startup memberships remain empty.

The programming fingerprint includes compiler/target semantics, subscriber settings,
home/allowed networks and their duplex policies, acquisition and group policy. Presentation and explicitly
stored-only legacy hints do not restart an otherwise matching initialized engine.
The generic target is not hardware qualification; trusted deployments should
provide their rate/frequency/gain restrictions.

`import_legacy` explicitly migrates validated 0.6/0.7 input with deterministic IDs,
preserving inverted legacy frequency names (`tx_freq` means downlink), authored
seeds, raw startup groups and registration policy. Warnings label unsupported
priority/dwell/carrier/class hints; `rx_only` does **not** inhibit transmission.
Host endpoints, hardware, logging and credentials are excluded and must be provisioned
separately. `ImportResult.host_device` preserves extracted legacy hardware for an
explicit offline converter; importing programming never installs it. Use
`host_device_toml` to emit a separate `[device]`/`[device.soapysdr]` host fragment.
`portable_codeplug()` excludes subscriber identity, PHY hardware,
host settings, credentials and shared history.

Each network has its own `duplex` map of index (`0..=7`) to spacing Hz. Unlisted
indices use the standardized band defaults. `EffectiveStation.network_duplex`
retains the exact MCC/MNC mapping; the engine adapter must choose the received
serving network's table, never flatten all networks to the home network.
Unknown network lookup fails explicitly. Legacy global overrides are copied into
every network during explicit migration, with a warning; native v2 has no editable
global duplex field. Legacy export rejects differing per-network tables.

`materialize_engine(document, target, host_device, remembered)` is cold-start
materialization. It validates host hardware and resolves `startup.choice`.
`programmed.home` selects a group explicitly, the first group in a folder by
`(order,id)`, or the first scanlist member. Folder plus scanlist uses their
intersection. Explicit group selection must match the specified scope.
The selected HOME group seeds TX selection **and desired manual affiliation**;
a HOME folder does not affiliate every member. A HOME scanlist enables its full
membership. The complete base/home/list union must fit the 63-group/target bound.
This expresses desired state, not observed network acceptance or a call/PTT.

`last_valid.fallback` uses the complete valid remembered operator intent when
available, otherwise its explicit programmed fallback with a warning. Remembered
TX selection does not invent an affiliation. Empty programmed HOME preserves
legacy empty startup. Deleted references, empty HOME scopes, scope mismatches and
capacity overflows are errors. No arbitrary replacement group is selected.

For Apply/fault restart in the same host lifetime, use
`materialize_with_intent(document, target, host_device, current_intent)` instead:
it preserves validated current intent rather than re-running cold-boot defaults.
Invalid carryover fails visibly. Both return `EffectiveStation` with actual host
hardware, resolved initial groups/operator projection, per-network duplex mapping
and an **effective immutable RF** fingerprint. Host device changes affect this
fingerprint without changing immutable programming. HOME/LAST choices and
resolved/current operator intent do not enter the RF restart classifier.
Legacy base raw/group attachment and explicit startup-enabled scanlist policy
remain part of immutable radio policy, separate from HOME resolution and current
operator selection. A separate `initialization_fingerprint` identifies the actual initialized
groups, scanlist/manual intent and selection mode against that RF fingerprint.
The host must fence both identities in Ready evidence, retain the engine-loaded
revision, and never describe a metadata-only publication as fresh initialization.
Live intent admission is a separate operation; changed intent must not be claimed
applied merely because immutable RF fingerprints match. Preferred TX/folder
metadata alone changes neither radio initialization nor RF identity.

## Host bootstrap

`HostConfig::load` reads authoritative host TOML and resolves every relative path
against that file's directory. It contains database and external binding paths,
management listener/editor/origins/served authorities, authoritative `device`
hardware configuration, protected token/TLS file
references, logging, recovery and supervisor policy. Radio programming never
duplicates these fields. `status()` omits credentials and credential locations.
Non-loopback listeners require explicit authentication and TLS references; the
host must still implement authority/origin validation, permission checks, TLS and
browser-supported trust/enrollment. References alone do not provide TLS.
An absent host `device` leaves management/recovery configuration valid but inhibits
engine materialization; no database hardware value or guessed offline target
substitutes for an explicit host choice.

## Provisioning and revisions

`Store::open` never creates or repairs an absent/corrupt/mismatched database.
Explicit `initialize` writes a pending protected external identity binding before
creating the database, then publishes the ready binding after commit. Interrupted
publication requires explicit `finalize_initialization`; existing unbound v1
stores require explicit migration before adoption. Never remove a pending binding and automatically
initialize a new radio identity.

`resume_initialization` completes an explicitly pending empty store without
allocating another identity; `resume_adoption` and `resume_restore` complete their
respective interrupted recovery operations. Adoption conservatively rotates the
recovery/submission epochs and quarantines pending sends: an unbound file could
be an old backup, not proof that its queued items were never transmitted.

Each store uses one connection/writer, verified foreign keys, rollback journal
`DELETE` and `synchronous=EXTRA`. Typed revision-scoped tables and composite
foreign keys keep references within an immutable revision. Leaf registration,
device and range values use typed serde encoding, not an old-TOML database blob.
Revisions retain bounded rollback history and selected/pinned heads.

The host calls `pin_engine_revision(Some(engine_loaded_revision))` when it has
actual live initialization evidence, preserving that immutable revision while
metadata-only Apply advances the logical revision. Clear/update the pin when the
engine is replaced. This retention-only pin lives in RAM and proves no readiness.
`compiled_revision` recompiles relational programming and verifies its cached
fingerprint/compiler before returning an adapter snapshot; changed compiler
semantics require explicit revalidation/save.

`commit(expected_saved, document, target, submission_key)` atomically records the
complete validated revision, CAS saved head and durable receipt. Save cannot
change boot-selected or last-good. Retry a lost response with the identical key
and payload; stale bases conflict. `select_apply(exact_revision, operation_id)`
pins and selects only that admitted immutable target; later saves do not retarget
it. `record_initialized` records historical last-good only. The host must verify
matching fresh engine generation/initialization evidence before calling it, and
keep live active readiness in RAM. Metadata-only Apply still requires that live
evidence. Restart reads **boot-selected**, not latest saved.
Historical initialization acknowledgement updates last-good for that exact known
selection/fingerprint without changing or requiring a matching future boot head.
Runtime hosts use `select_apply_effective(revision, operation_id, effective)` so
the persisted operation pins the materialized device/startup digest. The older
`select_apply` method is programming-only and is not sufficient Ready evidence.

## Explicit version-1 migration

`migrate_document_v1` accepts old native JSON explicitly and returns version-2
programming, extracted `host_device` and warnings without overwriting either
authority. Stable IDs, raw startup groups, seeds and all supported programming
are retained. A missing network/home graph cannot silently discard global duplex.

Normal `Store::open` refuses schema 1. Offline `Store::migrate_v1` first validates
the external binding and makes a protected SQLite backup, then transactionally
rebuilds the revision schema, adds same-revision network duplex/startup FKs,
recompiles cached snapshots with current semantics and advances `user_version`.
Revision IDs/parents, saved/boot/last-good heads and shared history/outbox/operator
data remain intact. Historical hardware is preserved in read-only
`legacy_host_devices` migration evidence and returned per revision in the receipt,
not consulted by compilation or engine startup. `legacy_devices()` can recover
that evidence after an interrupted receipt delivery. The host must explicitly
provision its TOML hardware and establish fresh effective-engine readiness;
cached version-1 programming/adapter semantics are not reusable.

## Backup and recovery

`backup` uses SQLite's online backup API to a new protected destination. Full
backups contain the shared station dataset, not host credentials. Close/quiesce
all store connections before `restore`; restoration uses SQLite's recovery API,
publishes a pending external binding, rotates the recovery/submission epochs and
quarantines uncertain pending sends. Old tokens/cursors cannot address the new
generation. IDs use UUIDs, not rolled-back counters. A pending restore remains a
visible recovery condition if either artifact cannot be completed.

An explicit restore of an unreadable/corrupt destination preserves that file and
its known journal/WAL sidecars under a unique `.pre-restore-<epoch>-<id>` basename
before restoring through SQLite into a fresh destination. The operator owns
retention of these protected recovery bundles; they may contain private data.
Normal open never performs this operation.

SQLite is not encryption or an authorization boundary. Protect the database,
binding, journals, backups and exports with service-account filesystem controls.
New files use owner-only Unix modes; Windows deployments must supply protected
directory ACLs. Directory durability depends on the platform/filesystem/VFS.
Ordinary host tests do not qualify physical power-cut behavior or flash latency.

## Shared messages, calls and operator intent

`shared` defines exact byte/bit SDS payloads, clock-quality-tagged observations,
stable message/attempt/call-history IDs and versioned shared read/delete state.
Creation sequences, not UTC or protocol IDs, order history. Call IDs and eight-bit
SDS references are correlation evidence only. Configuration rollback does not
touch these tables.

Message bodies carry a typed `kind` (`unspecified`, `unitdata`, `status`,
`sds_tl` or `unmatched_tlsds_report`) separately from payload bytes. Optional
`sds_reference` and `report_status` retain received transport evidence without
claiming a matched attempt or delivered/read outcome. Older bodies deserialize
as `unspecified` with no transport metadata. Unmatched reports cannot be submitted
to the outbox. Submission deduplication includes kind and transport semantics;
retrying an older unspecified receipt retains its original identity.

`submit_outgoing` commits a message, outbox receipt and journal delta before
returning queued acceptance. Its submission key is scoped to the advertised
submission epoch. Identical address/payload bytes return the original record,
even with a different retry observation timestamp; conflicting reuse fails.
`begin_dispatch` durably acquires custody before radio handoff. Only queued
custody can be cancelled atomically; later cancellation is too late, not radio
abort. Admission, handle-correlated local transfer results and peer delivery/read
reports are distinct evidence. The library never produces transmission success
from admission.

`record_admission_rejected` records a distinct `admission_rejected` outcome, not
a fictional local bearer failure. `record_dispatch_unknown` retains an uncertain
handoff without replay. Late reports update their original attempt but cannot
take custody away from a newer queued/dispatching retry.

`quarantine_inflight` must run on engine replacement/crash before dispatch resumes.
Unknown sends are not in `queued_outgoing`; `queue_retry` requires explicit
duplicate-delivery-risk acknowledgement. Restores also quarantine old queued
submissions because they may have been sent after the backup. A remote report
must match a durable attempt, engine generation, reference and destination; the
host must still establish protocol-context certainty. Reference reuse within an
engine generation is rejected for remote-report tracking rather than guessed.
No exactly-once over-the-air claim follows from durable local deduplication.
An exhausted per-message attempt budget rejects retry in the same transaction,
without advancing state/version/journal or inserting an undispatchable queued item.
The host can settle invalid legacy queued work with `reject_queued`: it atomically
persists `admission_rejected` plus a version/journal update without allocating an
RF attempt or inventing a bearer result/handle, even when the attempt budget is
already exhausted. Dispatch that acquired custody first returns `TooLate`.
The method validates the bounded diagnostic reason; the host must return/broadcast
that reason because this attempt-free rejection persists only terminal state/time.

`messages_page`/`calls_page` use a bounded keyset and store/epoch/dataset boundary.
Capture the boundary journal high-water mark, finish paging, then request
`changes` from that cursor. Bodies can be newer than that boundary; compare
per-record versions and apply tombstones idempotently. Journal pruning and
restores explicitly invalidate stale cursors with `ResyncRequired`.

Hard quotas are 10,000 message records, 64 MiB encoded message bodies, 10,000
call records, 16 attempts per message and 20,000 retained journal entries.
`retain` explicitly tombstones old **read/resolved** messages and ended calls;
unread, queued and uncertain outgoing bodies are protected. Current submission
receipts survive payload deletion. Explicit `close_submission_epoch` closes the
dedup retry horizon before obsolete receipts can be pruned; old keys then fail
closed. Exhaustion fails honestly instead of silently evicting protected data.
Deletion is not secure erasure of SQLite pages, storage hardware or backups.

Portable `OperatorState` is independently CAS-versioned and validated against a
specific document. Selections/remembered list intent are not startup programming,
actual affiliations or permission to resume after cold boot. There are no
persisted PTT/grant/call-control fields. `record_gap` distinguishes known drops
from unknown crash tails; it does not fabricate loss counts.
Gap evidence retains the latest 1,024 immutable records by creation sequence.
Each new gap atomically rotates any oldest excess bodies and appends their
version-2 `gap` deletion tombstones alongside the new version-1 journal entry.
Valid cursors observe those deletions; once their bounded journal horizon expires,
clients must resnapshot rather than assume missing evidence never existed.
This explicit diagnostic retention never purges unread messages or outbox data,
and filling the gap history cannot permanently prevent recording recovery gaps.

`interrupt_open_calls` closes unfinalized observations as interrupted/unknown
after engine loss; it does not synthesize clean release or successful audio.

The host owns bounded nonblocking semantic capture, fair writer scheduling,
finite batching/queue-age budgets, engine-generation fencing, real lower-layer
completion evidence and permission checks. These synchronous APIs do not
themselves qualify radio timing, flash latency, delivery correlation or trust.

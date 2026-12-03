# Station programming and shared data

`tetra-station` is a std-only host library. Run its synchronous SQLite, filesystem
and compilation calls in a bounded host worker, never on a radio-processing thread.
It does not operate hardware or change portable components or the C ABI.

## Programming

`StationDocument` version 2 contains subscriber identity, codeplug programming
and explicitly retained legacy radio seeds. Stable IDs identify networks,
folders, talkgroups, frequency lists, scanlists, gateways and contacts.
References and explicit ordering are validated in Rust before a revision is saved.
Contacts and other presentation edits do not change radio settings.

Each revision stores **one complete validated document as JSON**, plus its target
profile. There are no per-object programming tables or saved compiled/TOML
caches. Reads return that document directly; `compiled_revision` compiles it on
demand. Compilation checks the reference graph, protocol values, bounded range
expansion, 63-group affiliation limit and target carrier capacity (256 hosted,
16 handset). A target can further constrain frequency, sample rate and gains.
These constraints are not physical hardware qualification.

`compile` produces an offline adapter and normalized `engine_settings` value.
`materialize_engine` combines programming with explicit host hardware and
cold-start choices. `materialize_with_intent` preserves validated current intent
for an Apply/fault restart in the same host lifetime instead.
Both materializers return the actual engine adapter, network duplex tables,
initial groups and operator selection.

The host compares the returned `engine_settings` with its loaded settings in RAM
using ordinary equality. There are **no configuration hashes or extra identity
layers**. Hardware, network, acquisition, group membership and base affiliation
policy affect that comparison. Labels, HOME/LAST choices and resolved current
operator selections do not by themselves require restarting a running engine.
Changed live intent still needs its own admitted operation; comparing settings
does not apply it.

### Network duplex and startup

Every network has its own `duplex` map of index (`0..=7`) to spacing Hz.
Unlisted indices use standardized band defaults. The engine adapter must choose
the received serving network's exact MCC/MNC table from `network_duplex`, not
flatten all networks to the home network. Unknown network lookup fails explicitly.

`startup.choice` selects programmed HOME or LAST with an explicit HOME fallback.
HOME can name a talkgroup, folder or scanlist. Folder selection picks the first
talkgroup by `(order,id)`, not every folder member; scanlist selection picks its
first member and enables the whole list. Folder plus scanlist uses their
intersection. Explicit talkgroup selection must match the specified scope.
The selected HOME group seeds TX selection and desired manual affiliation.
The complete base/home/list union must fit the target group limit. None of this
proves network acceptance or initiates a call/PTT.
Materialized TOML retains only programmed base affiliations in `ms.attach_groups`;
HOME/current manual contributions stay in `startup_operator` and `initial_groups`
so the host can install and later remove them through the normal intent path.
Install that intent and the initial identity filter before starting radio timing.

LAST uses complete valid remembered operator intent, otherwise the declared
fallback with a warning. A remembered preferred TX target does not invent an
affiliation. Same-host carryover rejects invalid/deleted references rather than
substituting another group. Empty HOME preserves empty legacy startup.

### Host hardware and imports

`HostConfig::load` reads authoritative host TOML and resolves relative paths
against that file's directory. It owns database/binding paths, hardware `device`,
management listener/editor/origins/served authorities, protected token/TLS file
references, logging, recovery and supervisor policy. Missing hardware keeps
management configuration valid but inhibits engine startup; no DB value or
guessed target replaces it. `status()` omits credentials and credential locations.
Non-loopback listeners require explicit token/TLS references; the host must still
implement authority/origin validation, permissions, TLS and browser trust.

`import_legacy` migrates validated 0.6/0.7 input, preserving authored seeds,
registration, raw startup groups, deterministic IDs and frequency direction
(`tx_freq` means downlink). `ImportResult.host_device` is separate migration
output, never programming authority. An explicit offline converter can use
`host_device_toml` to emit a separate host fragment.

`migrate_document_v1` explicitly migrates old full native JSON. Portable
`migrate_codeplug_v1` needs no fabricated subscriber/device: replace only the
codeplug in the actual station document, then validate/save normally. Both copy
old global duplex into each network with a warning. A missing home/network graph
requires explicit resolution; no MNI or old override is silently invented/lost.
`portable_codeplug()` excludes subscriber, hardware, host settings and history.
Legacy export rejects settings it cannot represent without loss.
Priority/dwell/carrier/class hints remain explicitly stored-only; `rx_only` does
not inhibit transmission.

## Saving and applying

`commit(expected_saved, document, target, submission_key)` validates before
writing, then atomically saves the complete document, CAS head and retry receipt.
Identical retries resolve a lost response; stale bases/conflicting keys fail.
Save never selects boot configuration or changes current radio state.

`select_apply(exact_revision, operation_id)` pins an admitted target and selects
it for boot. Later saves cannot retarget it. `ApplySelection` contains only that
operation ID and revision. The host checks a fresh matching engine generation,
operation and revision before `record_initialized` records historical last-good.
Live readiness stays in RAM. Metadata publication must not pretend a new engine
was initialized; retain its actual engine-loaded revision/evidence.
Historical ACK updates last-good independently of a different future boot head.
Restart reads boot-selected, not latest saved.

Revision retention keeps bounded rollback history and selected/active targets.
The host pins the actual engine-loaded revision with `pin_engine_revision`;
this retention-only RAM pin proves no readiness.

## Initialization, migration and recovery

Normal `Store::open` never creates or repairs a missing/corrupt/mismatched store.
Explicit initialization first writes a pending protected external identity
binding, commits the DB, then publishes the ready binding. Pending provisioning
requires explicit resume/finalization, never automatic identity replacement.
Adoption rotates the recovery/submission epochs and quarantines pending sends
because an unbound file could be an old backup.

Schema 2 uses document snapshots. Explicit offline `Store::migrate_v1` also
accepts early relational schema-2 stores: it first creates a protected SQLite
backup, validates/reconstructs their documents, then transactionally replaces
only programming tables/caches. Revision IDs, parents, heads, receipts and
shared records survive. Legacy hardware is extracted into the migration receipt
and remains in the protected original backup, not in the runtime DB. A lost
receipt requires explicit backup inspection; there is no duplicate archive API.
The old relational reader exists only for this offline compatibility operation.
Startup HOME/LAST is the sole cold-boot policy. Migration maps the old schema-1
operator `resume_on_cold_boot=true` to LAST with the legacy programmed defaults
as fallback, preserving its old host behavior; false retains programmed startup.
For schema 2 an authored `startup.choice` is never overridden. The obsolete
operator flag is removed, with its prior value retained in the backup and
reported in migration warnings. Earlier snapshot stores containing that flag
or the redundant hardware archive need the same explicit cleanup.

The store has one exclusive writer, verified foreign keys, rollback journal
`DELETE` and `synchronous=EXTRA`. `backup` uses SQLite's online backup API.
Quiesce/close every connection before restore; interrupted binding publication
requires explicit resume. Restore rotates recovery identity, invalidates old
tokens/cursors and quarantines even restored queued sends. New IDs use UUIDs,
not rolled-back counters. Explicit corrupt-destination restore preserves the
damaged file and known recovery sidecars as a unique protected recovery bundle.

Protect database, binding, journals, backups and exports with service-account
filesystem controls. SQLite is not encryption or authorization. New Unix files
are owner-only; Windows deployments need protected directory ACLs. Directory
durability depends on platform/filesystem/VFS. Tests do not qualify physical
power-cut survival, flash latency, RF timing or hardware release/reopen.

## Shared messages, calls and operator state

Shared data remains indexed relational data independent of programming rollback.
Messages retain exact bytes/bit length, addressing and clock-quality evidence.
Typed message kinds distinguish user data/status/SDS-TL from unmatched received
reports without claiming delivered/read. Creation sequences order history;
protocol call IDs and eight-bit SDS references are correlation evidence only.

`submit_outgoing` commits a message, outbox receipt and journal delta before
queued acceptance. Submission epoch/key plus identical semantics/payload returns
the original record; conflicting reuse fails. `begin_dispatch` persists custody
before radio handoff. Cancellation succeeds only while queued. Admission,
local-transfer completion and peer reports are distinct evidence; rejection is
not a fabricated bearer failure. `quarantine_inflight` runs on engine loss.
Unknown sends never automatically requeue; explicit retry acknowledges duplicate
delivery risk and checks its attempt budget transactionally. `reject_queued`
settles invalid host-owned work without inventing an RF attempt/handle; its caller
reports the bounded reason. Exactly-once local acceptance is not exactly-once RF
delivery. Late reports cannot take custody from a newer retry.

History read/delete state and portable `OperatorState` are shared and versioned.
Pages use bounded keysets plus a store/epoch/dataset boundary; catch up from its
journal high-water mark, comparing versions and applying tombstones idempotently.
Expired/restored cursors explicitly require resnapshot.

Hard quotas are 10,000 messages, 64 MiB message bodies, 10,000 calls, 16 attempts
per message and 20,000 journal entries. Explicit retention protects unread and
uncertain/queued outgoing data. Receipts outlive payload deletion; closing a
submission epoch rejects old keys before obsolete receipts can be pruned.
Recording gaps retain the latest 1,024 bodies with transactional deletion
tombstones, distinguishing known drops from unknown crash tails. Interrupted
calls close as unknown/interrupted, never fabricated clean release.

The host owns bounded nonblocking semantic capture, fair writer scheduling,
finite queue/batching budgets, real completion evidence, generation fencing and
permission checks. No persisted state restores PTT, grants or active calls.

## Embedded deployment checks

The locked `rusqlite` dependency uses bundled SQLite: build it with the image's
target C toolchain, not runtime package installation. ARMv7 hard-float Lyra and
ARM64 Raspberry Pi images still require their own cross-build and media checks.
The planned read-only-root layout should configure writable persistent local
storage (for example `/data/magentastation/`) through host TOML. Image recipes
must create/protect that directory; the library neither mounts storage nor falls
back to `/tmp`. SQLite journal/WAL/SHM names are siblings of the configured DB.

Unit tests exercise real store calls in subprocesses exiting without destructors
immediately before and after Save/migration COMMIT. Save recovers exactly the old
or committed document/receipt while leaving boot selection alone. Migration
recovers the old schema or complete new schema and retains its pre-migration
SQLite backup. Software rollback must pair an old binary with a compatible
backup; current software refuses older/newer unsupported schemas, not downgrade
them in place. Shared records and external binding survive these checks.

Focused tests also force SQLite page-quota exhaustion (`SQLITE_FULL`), read-only
database errors, a deferred-constraint COMMIT failure, same-base editor conflicts and bounded competing
writer waits. These are software transaction/lock tests, **not** physical power
cuts, a full target filesystem, a Linux read-only mount, injected controller/VFS
I/O faults, measured flash latency or A/B bootloader qualification. Storage
hardware, filesystem barriers and image-level recovery remain target tests.

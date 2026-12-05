# Station programming and shared data

`tetra-station` saves radio programming, contacts, messages, call history and operator
choices. The host application uses this library; radio-processing code must not
call SQLite or wait for file access.

The library needs Rust's standard library. It does not open radio hardware or
change the portable radio components or C ABI.

## What goes where

| Place | Contents |
| --- | --- |
| Host TOML | Hardware settings, database location, management access, logging and restart settings |
| SQLite revisions | Subscriber identity, codeplug programming and old radio startup values kept during import |
| SQLite shared data | The address book, messages, send attempts, call history, read/delete state and saved operator choices |
| Host memory | The running radio's state, calls, PTT and current status |

`StationDocument` version 2 is the complete programming document. Networks,
folders, talkgroups, frequency lists, scanlists and gateways have IDs
that stay the same when their names change. Lists have an explicit order.

The API still reads and writes a complete `StationDocument`. SQLite stores its
values in named columns and related rows: networks, groups, lists, memberships,
startup choices and target limits. Foreign keys keep references within the same
saved version. `compiled_revision` reads those rows and builds engine settings
when requested. There is no second JSON or compiled copy in the database.
See `src/schema.sql` for the complete schema and the repository's
`docs/SQLITE_SCHEMA.md` for the table guide.

Before saving, the library checks values, references and size limits. It rejects
missing IDs, invalid radio values and frequency ranges that exceed the target's
capacity. The initial group limit is 63. The usual scan limit is 256 frequencies,
or 16 for the smaller target. A target can also limit frequencies, sample rates
and gains. Frequency limits apply to unused lists too. Only selected acquisition
lists count toward the combined active scan limit.
Passing these checks does not prove that the hardware supports them.

## Loading settings into the radio

`compile` checks programming without using hardware. `materialize_engine`
combines it with the host's hardware settings and startup choices.
For a radio restart within the same host process, `materialize_with_intent`
keeps the operator's current choices instead of choosing startup defaults again.
Both return engine TOML, network duplex settings, initial groups and operator
choices for the host to load.

The host compares `engine_settings` with the settings of the running engine.
A normal value comparison decides whether the radio needs a restart. There are
no configuration hashes. Hardware settings, networks, scan frequencies, group
membership and fixed startup group rules matter. Names and current menu
selections alone do not require a restart.

Changing the next HOME/LAST startup choice does not change the operator's
current selection. Likewise, comparing settings does not apply a live group
change. The host must send that request and handle its result separately.

### Duplex settings belong to each network

Each network has a `duplex` map. Its keys are indices `0..=7`; values are spacing
in Hz. An omitted index uses the standard default for the frequency band.

The engine must use the table for the network it has actually received,
identified by MCC/MNC. It gets these tables from `network_duplex`.
It must not use the home network's table for every network. An unknown network
returns an error.

### HOME and LAST startup choices

`startup.choice` selects HOME or LAST:

| Choice | What happens at startup |
| --- | --- |
| HOME talkgroup | Select that group and ask the network to join it |
| HOME folder | Select and join its first talkgroup, sorted by `(order,id)`, not every group in the folder |
| HOME scanlist | Select its first group and enable the whole scanlist |
| LAST | Restore valid saved operator choices, or use the chosen HOME fallback and report a warning |

A folder and scanlist used together must have a group in common.
An explicit talkgroup must belong to any folder or scanlist named with it.
Deleted IDs, empty choices and too many initial groups cause an error.
An empty HOME keeps the old empty startup behavior.

A saved preferred TX group is not, by itself, a request to join that group.
LAST keeps that distinction. None of these choices starts a call, presses PTT
or proves that the network accepted a group request.

The engine TOML field `ms.attach_groups` contains only the fixed programmed
groups. HOME and current manual groups stay separate in `startup_operator` and
`initial_groups`, so the operator can later remove them. The host must load those
choices and the initial identity filter before starting radio processing.

## Host settings and imports

`HostConfig::load` reads host TOML. Relative paths start at that file's directory,
not the process's working directory. Hardware comes only from its `device`
section. If hardware is missing, management can stay available, but the radio
must not start with guessed settings from the database.
The optional `[radio_limits]` section uses `TargetProfile` for deployment limits.
Loading the file does not decide whether those limits are safe. The host checks
them before real SDR saves or startup and keeps management available to report
missing or invalid limits. Explicit offline hardware can use software-only limits.

The host file also sets management addresses, allowed origins and server names,
credential file references, logging and recovery behavior. `status()` leaves out
credentials and their file locations. Non-loopback access requires a protected
token file and normally requires TLS. Host and Origin checks still apply.

An operator can explicitly allow plaintext HTTP on one concrete private or
link-local IP address. This is disabled by default; wildcard and public binds
cannot opt out of TLS. For an isolated, trusted private link, the settings are:

```toml
[management]
bind = "192.168.7.2"
port = 9100
editor_enabled = true
allow_insecure_http = true
served_authorities = ["192.168.7.2:9100"]
allowed_origins = ["http://192.168.7.2:9100"]
token_file = "management.token"
```

Omit `[management.tls]` only for this deliberate opt-in. It permits RFC1918 IPv4,
IPv4 link-local, IPv6 unique-local, or IPv6 link-local binds; it does not
configure a network interface or prove that a private network is trustworthy.
Existing loopback HTTP and TLS configurations are unchanged. Browsers select
`ws://` for HTTP and `wss://` for HTTPS.

**HTTP does not encrypt credentials, commands, or station data.** Anyone who
can observe or alter that link may steal the token or control the authenticated
session. Use TLS on shared or untrusted networks. This option does not waive
authentication, authorize hardware operations, or make network traffic private.

For an intentionally passwordless private deployment, additionally set
`allow_unauthenticated = true` in `[management]` and omit `token_file`.
Keep `allow_insecure_http = true` separately if using non-loopback HTTP.
The open-access option defaults false and rejects wildcard/public binds
even with TLS, as well as a simultaneously configured token file.
Anyone who can reach the listener can manage data or request radio control.
The browser connects without a token prompt; native hello accepts an omitted
or null token. Existing Host/Origin, role, lease and call guards remain.
Keep the old credential file privately for recovery if needed. No token is
embedded or made public, and no database or protocol migration is required.

| API | Purpose |
| --- | --- |
| `import_legacy` | Read checked 0.6/0.7 TOML and return programming, separate contacts and `ImportResult.host_device` settings |
| `host_device_toml` | Write those hardware settings as a separate host-file section during offline conversion |
| `migrate_document_v1` | Convert an old full JSON document without mixing its hardware into the new programming |
| `migrate_codeplug_v1` | Convert only a codeplug; the host then checks it with the station's real subscriber and target |
| `import_document` / `import_codeplug` | Read old or current JSON and return any embedded contacts separately, without saving them |
| `portable_codeplug()` | Export programming without subscriber identity, hardware, contacts, host settings or history |

Legacy import keeps startup values, registration settings, raw startup groups,
IDs and ordering. The old `tx_freq` field means downlink; import preserves that
meaning. Old global duplex settings are copied to each network with a warning.
If the home network is missing, import requires the operator to resolve it.
It does not invent network values or silently lose old overrides.

Legacy export rejects settings it cannot represent without losing information.
Priority, dwell, carrier and class hints are still stored-only where the engine
does not support them. In particular, `rx_only` does **not** prevent transmission.

## Save does not mean Apply

`commit(expected_saved, document, target, submission_key)` checks the document,
then saves it, updates the saved revision and records the result in one
transaction. It returns success only after commit succeeds. If another editor
saved first, the old revision is rejected. Retrying the same key and contents
returns the original result; different contents with that key cause a conflict.

Save changes neither the running radio nor the configuration used at boot.
`select_apply(exact_revision, operation_id)` chooses a specific revision for boot
and Apply. Later saves do not change that request.

`ApplySelection` contains only the operation ID and revision. Before calling
`record_initialized`, the host must match the engine's reply to the current
engine instance, operation and revision. This records last-good history; it does
not prove the engine is still running. A name-only Apply must not pretend that a
new engine started. Keep the revision the engine really loaded.

Saved, boot-selected and last-good revisions are separate. A historical startup
reply can update last-good without changing a different future boot selection.
A restart uses boot-selected, not the latest saved edit.
`pin_engine_revision` keeps the engine's loaded revision from being removed by
history cleanup. That in-memory pin is not a running-status flag.

## Opening, migrating and recovering a database

`Store::open` never replaces a missing, damaged or wrong database with defaults.
Explicit initialization writes an external station-ID file in a pending state,
commits the database, then marks that file ready. An interrupted setup needs an
explicit resume or finish operation.

Adopting a database also needs an explicit operation. It changes the recovery
and submission IDs and marks pending sends uncertain: the file could be an old
backup whose queued messages were already sent.

Database schema 3 uses typed SQL columns and relation tables. The public document
format stays at version 2. Offline `Store::migrate_v1` keeps its old method name,
but accepts both supported schema-1 and schema-2 stores. It first makes a protected
SQLite backup, reads the old values, then replaces the old tables in one
transaction. Version IDs, parent links, selected versions, save retry results,
send state, history, contacts and operator choices survive. A failed transaction
leaves the old store usable by its old software. An interrupted successful
transaction leaves the complete new schema.

Historical target profiles stay with their versions. The target argument is used
only where the old format had no target metadata. Migration checks data and
references, not whether every old program fits today's radio. Before loading an
old program, the host still checks it against its current hardware and limits.

Old hardware is returned in the migration result and remains in the original
backup. It is not kept in the runtime database. If the result is lost, inspect
the backup explicitly.

HOME/LAST is the only startup policy. For schema 1, the old operator flag
`resume_on_cold_boot=true` becomes LAST with the old programmed defaults as
fallback. False keeps programmed startup. Schema 2 keeps its chosen
`startup.choice` unchanged. The obsolete flag is removed; its old value is
reported in migration warnings and remains in the backup.

The store has one writer and a two-second lock wait. It enables foreign keys
and checks `journal_mode=DELETE` and `synchronous=EXTRA`.
`backup` uses SQLite's backup API. Close all connections before restoring.
A restore changes the recovery ID, makes old client sync positions invalid and
marks pending sends uncertain, including restored queued sends. Old counters
cannot create the same IDs again.

Interrupted restore setup needs an explicit resume. When explicitly restoring
over a damaged file, the library keeps that file and its known SQLite side files
as a separate recovery copy.

Protect the database, station-ID file, journals, backups and exports with
filesystem permissions. SQLite does not encrypt data or control user access.
Deployment must provide suitable directory permissions for the service.

No SQL column contains a JSON document, message body, clock object or result
object. SDS bytes use BLOBs. Most numbers use checked INTEGER columns. SQLite has
no unsigned 64-bit integer type, so full-range monotonic times, local handles and
known-drop counts use exactly eight big-endian bytes. Their column names say what
they mean; fixed byte order also preserves numeric sorting. Missing values stay
NULL, not made-up zeroes.

## Shared address book

Contacts live in one `address_book` table, not in programming revisions. Editing
a contact needs neither Save/Apply nor a radio restart. Rolling programming back
does not undo address book changes.

A `Contact` has `id`, `name`, optional `callsign` and a target: an ISSI or an
external number through a gateway. It has no display-order field.

| Store method | What it does |
| --- | --- |
| `contacts_page(scope, after, limit)` | List up to 200 rows in stable-ID order; return the next ID and store scope |
| `contact(id)` | Read one contact and its row version |
| `save_contact(scope, expected_version, contact, document)` | Create with version 0 or update the matching row version |
| `delete_contact(scope, id, expected_version)` | Delete the matching row and return its new version |
| `export_address_book()` | Return a version-1 `AddressBookDocument` with contacts only |

Clients create stable IDs. A stale row version fails with a conflict. Writes
also need the current store/recovery scope from `address_book_scope()` or a page.
After restore, old scopes fail even if their row version happens to match.
The book allows up to 4,096 live contacts. Deleting a contact removes its row and
writes a deletion entry to the bounded change journal. Creating that ID again
with version 0 gets a newer journal sequence as its version. An old open form
still conflicts; versions never restart at 1 for a reused ID. Clients must use
the returned version, not calculate it themselves.

External contacts refer to a codeplug gateway by ID. Saving or newly selecting
one checks that route against the host's current programming. Removing a gateway
can make an existing contact unavailable; it never silently chooses another
gateway. An unavailable contact route does not prevent radio startup or
programming rollback.

`validate_operator_state` checks that a selected contact still exists in the
shared book. The compiler does not query SQLite. Deleting the selected contact
clears only that choice in the same transaction, leaving groups and scanlists
alone. After reconnect, the host likewise clears a missing contact choice and
reports a short warning instead of throwing away otherwise valid choices.

Contact edits and deletions use the existing journal with entity `contact`.
Imports return `contacts` separately; the host must ask for those row changes
explicitly. They are never saved as a side effect of importing programming.
Database migration takes contacts only from the saved revision, keeps their IDs,
and leaves them out of every new programming version. It does not merge old revisions
that might bring deleted contacts back. Conflicting shared IDs stop migration
without overwriting either side. The protected backup keeps all old versions.
Full database backup/restore includes the shared book.

## Messages, calls and operator choices

Changing or rolling back programming does not roll back shared data.
Messages keep their exact bytes, bit length, addresses and known clock quality.
Received reports that cannot be matched to a send stay marked unmatched; they
are not shown as proof of delivery. History order uses stored creation order,
not wall-clock time or reused radio call/message references.

`submit_outgoing` saves the message, retry key and change record before returning
queued success. The same key and contents return the same message. A conflicting
retry fails.

`begin_dispatch` saves that sending is about to start, before handing work to
the radio. Cancellation is guaranteed only while the message is still queued.
Queue acceptance, local transfer completion and remote delivery/read reports
are different results. A rejected queue request must not be reported as a radio
transfer failure.

On engine loss, `quarantine_inflight` marks unfinished sends uncertain. They are
not sent again automatically. Explicit retry warns that the recipient could get
a duplicate and checks the attempt limit first. `reject_queued` lets the host
reject invalid queued work without creating a fake radio attempt. The caller
must report its reason. A late report cannot replace the state of a newer retry.
Saving a send once does not guarantee delivery exactly once.

Read/unread state, deletions and `OperatorState` are shared across clients.
Read pages by stored sequence and ID. Then fetch changes since the page's
journal position. Compare record versions and honor deletion records. An expired
position or a restored database requires a fresh download, not silent success
with missing changes.

| Data | Limit |
| --- | --- |
| Messages | 10,000 records and 64 MiB of message bodies |
| Calls | 10,000 records |
| Send attempts | 16 per message |
| Change journal | 20,000 entries |
| Recording gaps | Latest 1,024 records |

Cleanup protects unread messages and queued or uncertain sends. Retry records
can outlive deleted message bodies. Old submission keys are rejected before
their retry records are removed. Removing a recording gap also writes a deletion
record for clients. Known dropped records stay distinct from an unknown crash
tail. Interrupted calls are marked interrupted, not cleanly released.

The host must keep queues bounded, share writer time fairly and report delays,
drops and write failures. Saved operator choices never restore PTT, grants,
active calls or stale registration state.

## Deployment and software tests

The locked `rusqlite` dependency includes SQLite source. Build it with the target
toolchain; the running device does not need to install SQLite packages.
Use configured persistent local storage for the database and its directory.
The deployment setup must create and protect that directory. The library does
not mount storage or choose a temporary directory if it is unavailable.
SQLite journal, WAL and SHM files stay beside the configured database.

Tests stop subprocesses without running cleanup just before and after Save or
migration COMMIT. Save recovers the old document or the committed document and
result. Boot selection stays unchanged. Migration recovers the old schema or
the complete new schema and keeps its pre-migration backup.

Rolling software back requires a matching database backup. Current software
refuses unsupported older or newer schemas; it does not downgrade them in place.
Tests check that shared records and the external station-ID file survive.

Other tests cover SQLite page-limit exhaustion (`SQLITE_FULL`), read-only
databases, a COMMIT error, competing editors and bounded writer waits.
These are software tests. They do **not** test physical power loss, a full target
filesystem, read-only mounts, injected storage I/O faults, media latency or the
boot/update system. Filesystem and storage-hardware recovery still need tests
on the deployed system.

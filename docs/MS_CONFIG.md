# Settings

MagentaStation keeps host setup separate from the codeplug.

| Where | What it holds |
| --- | --- |
| Host `config.toml` | SDR setup and safety limits, file paths, listener, access rules, logging and restart limits |
| SQLite codeplug | Subscriber settings, networks, duplex tables, acquisition lists, folders, talkgroups, scanlists and startup choices |
| SQLite shared data | Contacts, messages, call history, read/delete state and the last operator choices |

Each setting has one owner. A codeplug import cannot change the listener,
credentials or physical device setup. The MMI and browser use the MS API;
they never open the database file.

SQLite stores settings and shared records in typed columns and related rows.
JSON is the API and import/export format, not a second stored codeplug.
The [full schema reference](SQLITE_SCHEMA.md) lists every table, column,
relationship, constraint and index, with migration instructions.

## Host TOML

Start with [`example_config/host.toml`](../example_config/host.toml).
Paths are relative to that file. Unknown settings are rejected.

| Section/key | Purpose |
| --- | --- |
| `schema_version` | Host format version; currently `1` |
| `device.backend` | Explicit `None` for offline work, or `SoapySdr` |
| `device.soapysdr` | Device selector, sample rate, channels, antennas, gains and calibration |
| `radio_limits` | Trusted frequency, sample-rate, gain and resource limits for a real SDR |
| `storage.database`, `storage.binding` | Database and its expected station identity file |
| `management.bind`, `port` | Listener address and port |
| `management.editor_enabled` | Whether the listener serves the browser editor |
| `management.served_authorities` | Exact allowed Host names/addresses, with ports where needed |
| `management.allowed_origins` | Allowed browser origins |
| `management.token_file` | Protected credential file |
| `management.allow_insecure_http` | Default false; explicit plaintext opt-in on a concrete private/link-local bind |
| `management.allow_unauthenticated` | Default false; explicit open management/control on a private/link-local or loopback bind; omit `token_file` |
| `management.tls` | Certificate and private-key file paths |
| `management.discovery` | mDNS enabled/name and optional advertised authority; loopback is not advertised |
| `logging.filter`, `directory` | Log level/filter and optional file directory |
| `recovery.backup_directory` | Backup directory |
| `recovery.allow_last_good_fallback` | Whether startup may try the last successful version |
| `supervisor.max_fault_restarts` | Maximum radio restarts after failure |
| `supervisor.restart_delay_ms`, `init_timeout_ms` | Restart delay and startup timeout |

Missing hardware settings do not mean "pick a device." Management stays
available, but the radio stays off. Use explicit `backend = "None"` for
offline work. Real SDR operation also needs valid host-owned radio limits.
Those are configured limits, not a claim that hardware has been measured.

The listener defaults to loopback. Non-loopback access requires TLS by default,
credentials, and matching authority/origin settings. Clients must verify the
certificate, not disable verification to make a connection work.

An isolated private deployment can explicitly set `allow_insecure_http = true`
and omit TLS only with a concrete private or link-local bind. Wildcard and public
plaintext binds remain rejected. Authentication is still required by default. HTTP exposes
credentials and traffic; a private address alone does not establish a trusted
link. See the [host API](../bins/magentastation/HOST_API.md) for the exact option.

For a deliberately passwordless private deployment, also set
`allow_unauthenticated = true` and omit `token_file`. The old credential file
can remain stored privately for recovery, but must not remain referenced in
this mode. Wildcard/public/multicast/mapped-address open binds are rejected,
even with TLS. **Anyone who can reach this listener can read/change station
data and request radio control.** Host/Origin checks, requested roles,
controller leases and call-disruption guards still apply; they are not
authentication. A private address does not prove an isolated link.

The browser reads `authentication_required` from `GET /health` and connects
without a credential only when it is explicitly false. Native clients can
omit `hello.token` or send null in this mode. Normal token login is unchanged
when the option is false. This does not change SSH authentication.

Radio authentication is configured separately in the optional
`[radio_authentication]` host section. Its private key-file reference is not
part of the codeplug or management login. Key commissioning requires
authenticated HTTPS by default. The separate
`radio_authentication.allow_insecure_provisioning` option defaults to false;
it is not enabled by ordinary `management.allow_insecure_http` or
`management.allow_unauthenticated`. See [radio authentication](MS_AUTHENTICATION.md).

The host can advertise `_magentastation._tcp.local.` for Android/PC discovery.
It publishes endpoint metadata only; existing TLS, token, authority and role
checks still apply. See [mDNS discovery](MS_DISCOVERY.md).

Credentials may grant management access, controller access, or both. See the
[API reference](../bins/magentastation/HOST_API.md#connect-and-sign-in).
Protect the database, identity file, backups, logs, exports and secrets with
filesystem permissions. SQLite does not encrypt them.

## Codeplug programming

[`StationDocument`](../crates/tetra-station/src/model.rs) defines the JSON
format. It is currently version `2`.
[`example_config/codeplug.json`](../example_config/codeplug.json) is a
validated example, not a profile to use unchanged on a real network.
This document version is separate from the SQLite storage format.

| Part | Purpose |
| --- | --- |
| `subscriber` | Own ISSI, subscriber class and registration settings |
| `codeplug.networks`, `home_network` | Allowed networks and the home network |
| Each network's `duplex` | That network's spacing overrides, by index |
| `folders`, `talkgroups` | Names, GSSIs, folder membership and order |
| `frequency_lists`, `acquisition` | Where to look for a cell, and in what order |
| `scanlists` | Named sets of talkgroups |
| `startup.choice` | Programmed HOME selection or LAST valid selection with fallback |
| `gateways` | Routes used by external-number contacts |
| `features` | Supported optional behavior |
| `legacy_seeds`, `legacy` | Values kept when importing older files |

Names can change without breaking references because objects have stable IDs.
Saving a talkgroup does not by itself attach it. Programmed startup choices,
current operator choices and groups accepted by the network are different.

A HOME choice can name a talkgroup, folder or scanlist. A folder selects its
first group; it does not attach every group in the folder. A selected home
group enters the desired receive set, and a selected scanlist enables its
members. LAST uses valid remembered choices or the stated fallback.
Neither option restores PTT or starts a call.

The server checks references, protocol ranges and configured limits. The
default software limits are 63 initial groups and 256 acquisition candidates;
host limits may be lower. A field kept for old imports is not automatically
a supported feature.

## Save and Apply

The editor reads the saved codeplug and keeps edits locally. Its Write action:

1. Checks the draft against the version it was read from.
2. Saves it in a database transaction.
3. Applies that exact saved version.

Save is successful only after commit. Another editor's newer save causes a
conflict, not an overwrite. A later save cannot change the target of an
already requested Apply.

Save alone does not change the radio or its next-start version. Apply makes
that choice. Name-only changes do not restart the radio. Changes that need a
restart use the radio's own call check; the default refuses to interrupt an
active or pending call.

If Save succeeds but Apply fails, the result is **saved, not active**.
The host/editor stays available while the radio restarts or fails.
`last_good` means a previous successful startup, not "running now."

Saved versions are bounded. Versions still selected or used by the running
radio are protected from cleanup.

## Shared records and operator state

Contacts have their own shared address book. Editing one contact does not
save a codeplug version or restart the radio.

Messages, call records and read/delete state also belong to the station.
Clients load pages and use the change feed to update their views.

Current group/folder/scanlist choices use the operator API, not codeplug Save.
Accepted choices survive an engine-only restart. A new host start follows
the codeplug's HOME/LAST policy. Live calls, PTT and radio frame queues do
not resume. Messages with uncertain send results are not blindly retried.

## Import, export and recovery

`--convert-legacy` converts an older radio TOML without opening a radio or
database. `--output` writes codeplug JSON, `--hardware-output` writes a
separate host TOML fragment, and `--contacts-output` writes an address book.
Existing files are never overwritten.

Codeplug, address-book and full database exports serve different purposes.
A database backup includes shared user data. Host TOML and secret files
must be backed up separately.

Use the management backup operation for a consistent SQLite backup. Do not
copy a live database as though it were a normal text file. Restore changes
the database's recovery ID, so clients reload their saved views. Pending
sends that might already have happened become unknown.

Version-1 and version-2 databases need explicit offline
`--migrate-store <host.toml>` before use with relational storage format `3`.
Migration keeps a protected original backup and a receipt. It never picks
hardware from old database values. Older software must not open a newer
schema; rollback needs compatible software and data. A backup may predate
newer messages, so restoring one must be a deliberate decision.

Missing or corrupt data never triggers an automatic reset. Management reports
the fault and the radio stays off. First setup, adoption and restore are
explicit operations.

## Carrier overrides

Imported carrier hints, including `rx_only`, are not a general TX lock.
An empty receive-group list is not receive-only either: registration can
transmit. Keep the actual TX checks and trusted hardware limits in place.

## Scheduling and logging

The radio uses received slots for its clock. Database work, health sampling,
logs and migrations do not run on the radio-processing path.

Diagnostic logs stay outside SQLite. Use the service's log collector or
protected rotating files. File rotation does not by itself set a total
storage limit; the deployment must set retention. Keep verbose packet/frame
logging temporary.

The library does not choose an image layout, mount storage or install
packages. Configure persistent local paths and protect them before starting
the service. Never fall back to a temporary directory after a storage fault.

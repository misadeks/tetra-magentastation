# Getting started

The MS host serves the editor and API, stores the codeplug and shared data,
and runs the radio as a child process. The editor stays available when the
radio stops or restarts.

Host setup belongs in TOML. Codeplug and user data belong in SQLite.
See [Settings](MS_CONFIG.md) for the split.
The database uses typed columns and related rows; JSON files are for the API
and import/export. See the [full schema reference](SQLITE_SCHEMA.md).

## Build

Install the supported Rust toolchain, a C/C++ toolchain, and the matching
SoapySDR development SDK on the build machine.

```text
cargo build --locked --release -p magentastation
```

The executable is in `target/release`. Use the correct linker, sysroot and
SDK when building for another target. SQLite is bundled and compiled as
part of the build; the running device does not install it.

Even offline mode needs the SDK runtime used by the executable. It does
not open an SDR. Node.js is only for editor development tests.

Commands below assume the executable is on your path. Otherwise, use its
full path.

## Prepare host setup

Copy [`example_config/host.toml`](../example_config/host.toml) to your own
`config.toml`. Choose persistent local paths for the database, identity file
and backups. Create and protect their directories before starting.

Do not assume the system root is writable. Storage placement, mounts and
directory ownership belong to the deployment setup. The MS does not fall
back to a temporary directory if storage is missing or read-only.

The sample uses explicit hardware backend `None`. Keep that for offline
tests. It means no RF and no simulated radio clock.

Provision a random management token in the configured token file. This
development-machine example creates one without replacing an existing file:

```text
python -c "import os,secrets; f=os.open('management.token',os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600); os.write(f,(secrets.token_urlsafe(32)+'\n').encode()); os.close(f)"
```

Put it at the path named by `management.token_file`. Protect that file and
its directory with the host's permissions. Do not commit credentials,
database files, backups or private exports.

Start the host:

```text
magentastation config.toml
```

Open the configured address and enter the token. The browser keeps it only
in page memory. It does not store it in the URL or browser storage.

The sample address is loopback-only. A different device needs a reachable
secured listener or a separately secured tunnel. Never expose an unprotected
plaintext listener just to make the address reachable. For an intentionally
trusted private USB/link deployment, the explicit `allow_insecure_http` option
permits HTTP on a concrete private/link-local bind while keeping token and
Host/Origin checks. It is unencrypted; see [Settings](MS_CONFIG.md).

On a configured USB/local-network listener, apps can find the host using
[mDNS/DNS-SD](MS_DISCOVERY.md). Loopback-only hosts are not advertised.
Discovery does not configure USB networking or replace TLS/token authentication.

## Create a new station

A missing database is not proof of first installation. It might be lost
data. The radio stays off until an authorized user explicitly initializes
or recovers the store.

For a genuinely new store, open **Maintenance / Database recovery / New
station setup**, choose the full station JSON file, and select **Create new
station store**. Confirm that this is a new store, not recovery of lost data.
This calls `store.initialize` and refuses to overwrite an existing store.
[`example_config/codeplug.json`](../example_config/codeplug.json) is a
validated offline example. Its identity and frequency are examples, not
values to deploy unchanged.

Initialization does not automatically start the radio. Contacts have their
own shared address book; they are not saved inside codeplug versions.

If data is missing from an existing station, use backup/restore or the
documented recovery operation. Do not create a replacement to hide the fault.

## Import older programming

The offline converter separates codeplug, hardware and contacts:

```text
magentastation --convert-legacy old-radio.toml --output codeplug.json --hardware-output device.toml --contacts-output contacts.json
```

It opens no database or radio and never overwrites an existing export.
The original file remains unchanged. If a later export fails, an earlier
completed export may remain; the error says so.

Review the hardware fragment before adding it to host TOML. It is not
installed automatically. Import the codeplug into the draft and the contacts
through the address-book operation. Neither import silently starts RF.

Keep all exports private. See the [old field reference](LEGACY_MS_CONFIG.md)
for the older frequency-direction names and compatibility values.

## Write and run

The editor opens the saved codeplug. Edits remain local until Write.
The MS checks them, saves them in a transaction, then applies that exact
saved version.

Another frontend's newer save causes a conflict. Keep the draft and reconcile
it; do not silently overwrite the other edit. If Save succeeds but Apply
fails, the UI says **saved, not active**.

Names and contacts do not restart the radio. A required radio restart keeps
the host/editor running and refuses to interrupt a call by default.
Accepted current group/list choices survive an engine-only restart.
HOME/LAST settings control a new host start. Calls and PTT never resume.

For real RF, configure the actual SDR and trusted radio limits in host TOML.
Use the correct subscriber identity, allowed networks and acquisition data.
Registration itself may transmit. An imported `rx_only` hint is not a TX lock.
Radio operation needs authorization for the network and spectrum.

## Native MMI

Native clients use the same [host API](../bins/magentastation/HOST_API.md).
They request the roles they need, use the saved version when editing, and
hold a current controller lease before sending radio commands or speech.
Audio devices and ACELP coding stay in the client.

Old MMI builds do not gain this protocol by changing their port. This
repository supplies the contract and reference tools; it does not change
the native app.

The [read-only reference client](../examples/ms-interface/README.md) runs on
a development machine. It can inspect status even before the store is ready.

## Backups, upgrades and recovery

Use the management backup operation for a consistent SQLite copy.
Do not copy the live database as though it were a plain file. Back up
host TOML and secret files separately.

Stop the host before an explicit older-store migration:

```text
magentastation --migrate-store config.toml
```

Storage formats `1` and `2` require this step before opening them with
relational format `3`. This is separate from codeplug JSON version `2`.
Migration makes a protected backup and keeps a receipt. It does not choose
hardware from old database values. Failed migration keeps recoverable data
and reports the error.

Software rollback must use a supported database format. Do not pair an old
reader with a newer database. Restoring an older backup can lose later
messages, so it must be deliberate. Unknown outgoing sends are not blindly
replayed after restore.

Factory recovery is an explicit administrator action, not normal startup.
Never delete a broken store or replace an identity just to make the radio run.

## When something fails

| Problem | Check |
| --- | --- |
| Build/link/load error | Toolchain, target SDK and runtime libraries |
| Cannot connect | Address, port, authority/origin rules and TLS trust |
| Login rejected | Provisioned credential and granted roles |
| Store unavailable | Expected files, permissions, free space, schema and recovery status |
| Write conflict | Keep the draft, load the latest save and reconcile |
| Saved but not active | Apply result and radio startup error |
| Apply refused | Active/pending call or another operation |
| No coverage | RX and registration state; a healthy engine can be out of coverage |
| Unknown message result | Check the attempt; acceptance is not transmission |
| History gap | Some observations were lost or may be missing; it is not an audio recording |

Use the [architecture and limits](MS_MODE.md) page for unsupported radio
features. Software tests do not qualify RF timing, storage media or physical
power-loss behavior.

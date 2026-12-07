# MagentaStation host interface

The MS host serves the browser editor and native-client API on one
configured listener. The WebSocket endpoint is `/ms`, with subprotocol
**`magentastation-host-v1`** and JSON text frames.

The operation, role, restart, speech and history contract is
[`HOST_API.md`](../../bins/magentastation/HOST_API.md). The radio programming
document is
[`tetra_station::model::StationDocument`](../../crates/tetra-station/src/model.rs).
Their format versions are separate from the ETSI primitive catalogue.

## Read-only reference client

Run this tool on a development machine, not as a device runtime dependency.
Start a host using the [setup guide](../../docs/MS_GETTING_STARTED.md), then:

```powershell
python -m pip install "websockets>=15"
$env:MS_INTERFACE_TOKEN = (Get-Content -Raw station-data\management.token).Trim()
python examples\ms-interface\reference-client.py --once
```

The client requests management access only. It receives the initial snapshot,
reads status, health and saved programming, and prints the actual responses.
It never acquires the RF lease, submits SDS, changes settings or generates
speech. Omit `--once` to watch events and reconnect with a fresh snapshot.
Use `--status-only` while the database is uninitialized or unavailable.

`--url` changes the listener URL. Use `wss://` for a TLS listener and
`--ca-cert` when an explicitly trusted deployment CA is required. There is no
certificate-verification bypass. The environment credential is not placed in
the URL, output, or browser storage. Printed programming/history can still
contain private operator data; protect captured output.

Run its focused protocol checks with
`python -m unittest discover -s examples\ms-interface -p test_reference_client.py`.

## Sessions and ownership

A client authenticates with `hello`, requests roles, and uses only the roles
granted in `welcome`. Management readers/editors can coexist with the single
RF controller. Opening or closing a browser editor does not take or release
that controller's lease.

Editors read the **saved** version, keep a local draft, then save against that
version. An outdated base causes a conflict. Apply uses the exact saved
version, not a later edit. The host compares actual radio settings to decide
whether a restart is needed. A name-only change leaves the radio running.

Reconnection restores state, not permission to replay PTT or uncertain writes.
Controller commands and speech carry fresh engine/lease identities. A native
client must stop capture on lease/generation loss and require fresh transmit
intent and an actual floor grant.

## History and SDS

The station owns contacts, messages, call history, read/delete state and
operator choices. Clients keep views or caches, not separate authoritative
copies. Contact edits use their own API; they do not save or apply a codeplug.
History's cursor is separate from the WebSocket event counter. After restore
or cursor expiry, reload the data.

A saved outgoing job is not proof of transmission. This backend cannot match
every local or remote report to a send, especially across restarts. It does
not turn acceptance into "sent" or "delivered." Unknown results and restored
pending sends are never blindly retried.

The [SAP inventory](../../docs/MS_USER_SAP.md) and
[supplementary-service catalog](../../docs/MS_TNSS_CATALOG.md) distinguish
standard names, implemented procedures, old aliases and custom messages.
Management, storage, health, sessions and speech framing are MagentaStation
features, not standardized TETRA PEI.

## Native MMI integration

The native MMI is a separate consumer; this repository does not modify it.
Implement the host contract, including granted roles, revision conflicts,
engine-generation changes, RF leases, durable history cursors and explicit
unknown outcomes. The browser's
[`api.js`](../../bins/magentastation/web/api.js) is a working management
consumer; the Python client is a minimal read-only example.

Old MMI builds do not implement this contract. The
[legacy interfaces](LEGACY_PROTOCOL.md) remain available only through the
legacy radio-TOML runtime. They do not gain SQLite transactions, shared durable
history, management roles or persistent-host lifecycle by changing a URL.

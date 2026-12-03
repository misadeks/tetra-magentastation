# MagentaStation host interface

The persistent host serves the browser editor and native-client API on one
configured listener. The WebSocket endpoint is `/ms`, with subprotocol
**`magentastation-host-v1`** and JSON text frames.

The complete operation, role, lifecycle, speech and history contract is
[`HOST_API.md`](../../bins/magentastation/HOST_API.md). The radio programming
document is
[`tetra_station::model::StationDocument`](../../crates/tetra-station/src/model.rs).
Both are versioned independently of the ETSI primitive catalog.

## Read-only reference client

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

Programming clients edit the **saved** revision, not an old active document.
Validation/staging and compare-and-swap Save precede explicit activation of an
exact revision. A different engine fingerprint restarts only the radio child;
the host, editor, history and health stay available. A metadata-only Apply
requires live matching engine evidence and does not detach the radio.

Reconnection restores state, not permission to replay PTT or uncertain writes.
Controller commands and speech carry fresh engine/lease identities. A native
client must stop capture on lease/generation loss and require fresh transmit
intent and an actual floor grant.

## History and SDS

The station owns messages, call history, shared read/delete state and portable
operator preferences. Clients are views/caches, not independent authorities.
History uses store/recovery identity and a durable cursor; the WebSocket event
counter is not that cursor. Expired/restored cursors require resynchronization.

Durable submission acceptance, stack admission, local transfer evidence and
remote delivery/read reports are different facts. This backend does not expose
a handle-correlated local TNSDS-REPORT or safe cross-epoch remote-report match.
It does not turn an acknowledgement into a "sent" or "delivered" claim.
Unknown outcomes and restored pending submissions are never blindly retried.

The [SAP inventory](../../docs/MS_USER_SAP.md) and
[supplementary-service catalog](../../docs/MS_TNSS_CATALOG.md) distinguish
standardized primitives, implemented subsets, legacy aliases and custom
application messages. Management, storage, health, sessions and speech
framing are implementation-defined, not standardized TETRA PEI.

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

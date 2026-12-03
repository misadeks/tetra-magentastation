# Setting up MagentaStation

The persistent host owns the browser editor, API, station database, history and
health. A supervised child owns the radio. Saving or restarting radio
programming does not terminate the host or require a connected native MMI.

Host settings live in `config.toml`. Radio programming and shared records live
in SQLite. The [configuration reference](MS_CONFIG.md) explains the boundary.
The [host contract](../bins/magentastation/HOST_API.md) is the native-client
integration specification; native MMI source is maintained separately.

## Build

Install current stable Rust and the SoapySDR development SDK. On Debian/Ubuntu:

```sh
sudo apt update
sudo apt install git build-essential pkg-config libsoapysdr-dev soapysdr-tools clang libclang-dev
git clone https://github.com/misadeks/tetra-magentastation.git
cd tetra-magentastation
cargo build --locked --release -p magentastation
```

Windows needs a matching C/C++ toolchain and SoapySDR SDK. Set
`SOAPY_SDR_ROOT` and include the SDK DLL directory on `PATH`. The executable is
`target\release\magentastation.exe`; Linux uses `target/release/magentastation`.
SQLite is bundled during the build. Node.js is needed only for browser
development tests, not on the device.

Offline management still needs the build/runtime SDK, but opens no SDR.
SoapySDR device modules, vocoder tables and microphone/speaker devices are not
required to inspect the host or configure an offline station.

## Local host and credential

The following quick start uses PowerShell. Choose a private station directory
and restrict its OS permissions to the intended service/operator account.

```powershell
Copy-Item example_config\host.toml config.toml
New-Item -ItemType Directory -Force station-data
python -c "import os,secrets; f=os.open(r'station-data\management.token',os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600); os.write(f,(secrets.token_urlsafe(32)+'\n').encode()); os.close(f)"
.\target\release\magentastation.exe config.toml
```

The credential generator refuses to replace an existing token. Do not commit
the token, station database/binding or private exports. On Windows, also
restrict the directory ACL; POSIX creation modes are not a Windows ACL policy.

The sample listens on `http://127.0.0.1:9100/`. Enter the provisioned token in
the browser. It remains in page memory, not URLs or browser storage. A
missing store is a recovery/uninitialized state, not permission to fabricate
radio settings. Management stays available; RF remains inhibited.

This loopback URL is local to the host machine. Access from a phone/another
computer requires an explicitly configured secured listener or authenticated
encrypted tunnel. Do not solve reachability by exposing plaintext on a
wildcard address.

## Import initial programming without opening a radio

Convert the supplied offline example to the typed station document:

```powershell
.\target\release\magentastation.exe --convert-legacy example_config\config-offline.toml --output station.json
```

The converter is offline, writes UTF-8, and never opens a database or SDR.
It refuses to overwrite an existing export. Protect the file: it includes
subscriber/device programming, not just portable contacts.

Use the browser's explicit initialization/recovery controls to initialize a
new store from this station JSON. Do not initialize a replacement over a
lost or mismatched store; restore/adopt through the documented recovery
operation instead. Initialization does not start the engine in that request.

The offline document has backend `None`. Starting or applying it creates
no PHY and no synthetic TDMA clock. Status and configuration work; real
registration, calls and speech do not progress. Offline management is not a
radio simulator.

For an existing deployment, convert its own 0.6/0.7 radio TOML instead.
Review import warnings and the [legacy field reference](LEGACY_MS_CONFIG.md),
including old RX/TX frequency naming. Do not substitute example identity,
gains or frequencies for the deployed configuration.

## Inspect the interface

After initialization:

```powershell
python -m pip install "websockets>=15"
$env:MS_INTERFACE_TOKEN = (Get-Content -Raw station-data\management.token).Trim()
python examples\ms-interface\reference-client.py --once
```

Use `--status-only` to inspect an unavailable/uninitialized store.
The reference client is read-only and requests no RF lease. The
[interface guide](../examples/ms-interface/README.md) documents TLS and watch
mode. Do not post its programming/history output publicly.

## Editing and activation

Clients read saved programming and edit a local draft while the engine runs.
Validation and durable compare-and-swap Save do not alter boot-selected or
active radio programming. Explicit Apply selects the exact revision.
The UI may combine these steps behind one write action, but must show their
real outcomes and never silently overwrite another editor's changes.

A metadata-only Apply can publish the host projection without restarting a
live matching engine. An effective radio change uses an owner-thread safety
check and controlled child restart. The default does not interrupt an active
or pending call; explicit disruption is a separate authorized operation.
The host/editor remains online even if the child cannot initialize.

The station owns messages, call history and portable operator choices.
Frontend caches are disposable. Programmed startup groups, current desired
lists, confirmed network affiliation and preferred TX destination are not
synonyms. Empty boot defaults do not mean receive-only, and remembered PTT or
unfinished calls are never restored.

## RF and voice

Install and qualify the SoapySDR module for the intended SDR. Program the
actual subscriber identity, home/allowed networks, downlink acquisition,
device selector/rate/antenna/gains and duplex policy. RF operation requires
authorization for the network and spectrum.

The [RF legacy example](../example_config/config-ms.toml) is an import
reference, not a universal device profile. Registration itself may transmit.
Legacy `rx_only` carrier hints are not a general enforced TX inhibit.
Driver timing, RF interoperability, memory margins and storage power-loss
behavior require separate target qualification.

Vocoding and audio-device selection belong to the native client. Implement
the [current contract](../bins/magentastation/HOST_API.md), including fresh
engine/lease identities and actual floor grants. Old MMI builds do not gain
support for it by changing the port. No native MMI code is changed here.
Its build/codec/audio instructions remain in its own repository.

## Backups and recovery

Create on-device backups through the management operation. Copy only a
completed backup over a protected administrator channel, not the live
database while it is being written. Protect the host TOML and secret material
separately. A portable codeplug export intentionally excludes station
identity/device settings and message/call records.

Configuration rollback preserves shared records. Full DB restore rolls data
back to the backup point, creates a new recovery epoch and quarantines
pending sends that might already have been transmitted after the backup.
It requires explicit engine start afterward. A response timeout is not
evidence that a write did not happen; query the authoritative revision or
submission record before retrying.

## Run as a service

The [systemd example](../example_config/magentastation.service) supervises the
host. The host supervises the radio child; normal radio Apply is not an
exit-75 whole-service restart.

Create a dedicated `magentastation` user/group, install the binary, and give
that account its protected configuration/credential files and state directory.
Use absolute state paths such as `/var/lib/magentastation/station.sqlite` and
`/var/lib/magentastation/station.binding.json` in the deployed host TOML;
do not expect a service account to write underneath `/etc`.

Adjust SDR access through the deployment's driver/udev/group policy. The
example intentionally does not impose FIFO priority or CPU affinity on all
HTTP/SQLite/helper threads. Measure the target before adding scheduling policy.

The old [shell supervisor](../example_config/magentastation-supervisor.sh)
is for the explicit radio-TOML compatibility runtime, not the persistent
product host.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| SDK/linker/DLL failure | Matching SoapySDR SDK, toolchain, architecture, `SOAPY_SDR_ROOT` and DLL path |
| Browser cannot connect | Host address/port, TLS trust, exact authority/origin settings and whether loopback is reachable from that client |
| Authentication rejected | Provisioned token, granted management/controller roles; never put credentials in the URL |
| Store unavailable | Expected binding, path/permissions, free space, schema and explicit interrupted-init/restore recovery |
| Save conflict | Preserve the draft, reload the latest saved revision, and reapply changes deliberately |
| Saved but not active | Inspect boot-selected/applying/active state; Save is not Apply |
| Apply refused | Actual active/pending call or another lifecycle operation; do not force disruption implicitly |
| Engine failed, editor works | Inspect device/configuration/startup error; correct/restore programming without replacing the store |
| No coverage | A healthy engine can be out of coverage; inspect RX/registration observations separately from host health |
| Message outcome unknown | Admission is not transmission; inspect attempts/capabilities and do not blindly retry |
| History gap | Storage/queue pressure or uncertain crash tail; later state cannot reconstruct an unrecorded RF event |

See [architecture and limits](MS_MODE.md) for radio features not implemented.

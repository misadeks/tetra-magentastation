# TETRA MagentaStation

<img src="contrib/logo/magentastation.svg" alt="MagentaStation emblem" width="160" />

<sub>* MagentaStation is not affiliated with BlueStation or Midnight Blue.</sub>

MagentaStation is a TETRA mobile-station (MS) stack. It uses an SDR to receive a
cell's downlink, register, attach to talkgroups, and handle calls and short data
messages. The separate [Slint MMI](https://github.com/misadeks/tetra-bluestation-mmi)
provides the operator interface and microphone/speaker audio, using
[libtetra-acelp](https://github.com/misadeks/libtetra-acelp), a Rust implementation
of the ETSI TETRA full-rate speech codec (EN 300 395-2). The radio transports
speech bits; vocoding runs in the MMI.

MagentaStation is derived from
[BlueStation](https://github.com/MidnightBlueLabs/tetra-bluestation), the
base-station (BS) implementation and counterpart, by Wouter Bokslag / Midnight
Blue and contributors.

## Build and run

Use current stable Rust and the SoapySDR development libraries. On Debian/Ubuntu:

```sh
sudo apt update
sudo apt install git build-essential pkg-config libsoapysdr-dev soapysdr-tools clang libclang-dev
git clone https://github.com/misadeks/tetra-magentastation.git
cd tetra-magentastation
cargo build --locked --release -p magentastation
```

For the persistent host and browser editor, provision a private credential and
host TOML using the [setup guide](docs/MS_GETTING_STARTED.md). Start from
[`host.toml`](example_config/host.toml):

```sh
./target/release/magentastation config.toml
```

The same listener serves the browser and the versioned **`magentastation-host-v1`**
WebSocket at `/ms`. The host remains available while its radio child restarts.
Host listener/security/database settings live in TOML; typed codeplug/radio
revisions, messages, call history and portable operator state live in SQLite.
Management editors do not seize the single RF controller lease.

An explicit offline converter migrates existing radio TOML without opening a
radio or store:

```sh
./target/release/magentastation --convert-legacy example_config/config-offline.toml --output station.json
```

Initialize the store explicitly from validated programming. The offline backend
uses no SDR or simulated TDMA clock. For RF, install the matching driver and
program the actual identity, acquisition and device settings; do not substitute
example values for a deployed radio. RF operation requires authorization.

The native MMI is a separate consumer. This repository provides its
[integration contract](bins/magentastation/HOST_API.md) and a
[read-only reference client](examples/ms-interface/README.md), not native-app
changes. Old radio TOML/interfaces remain an explicit
[compatibility runtime](examples/ms-interface/LEGACY_PROTOCOL.md), not the
SQLite-backed product host.

## Capabilities

The radio stack implements cell acquisition, random/reserved access, registration
and detach, group affiliation, group/individual/duplex call control, floor
control, TCH/S speech transport, DTMF, SDS/status and SDS-TL reports.

It is a partial TETRA implementation. Authentication, OTAR, air-interface
encryption, DMO, SNDCP packet data, full mobility/reselection and full
supplementary services are not implemented. There is no BS or monitor runtime.
The offline backend handles management only, not calls or simulated RF.
See [architecture and limitations](docs/MS_MODE.md) for details.

Configuration Save, boot selection and live activation are distinct. Metadata-only
Apply avoids unnecessary radio restarts; effective engine changes use a controlled
restart with actual call-state admission. Shared history uses durable cursors,
outbox custody and explicit unknown outcomes, not a promise of exactly-once RF
delivery. The current backend cannot provide correlated lower-layer SDS transfer
success or safe cross-epoch remote-report matching.

## Libraries and documentation

The radio uses allocator-free `no_std` protocol and type libraries, pure
channel-coding algorithms, and `std`-based application support and platform
adapters for SDR, network and filesystem I/O. These also run in headless and
embedded-Linux applications; they do not require a graphical desktop.
An optional C ABI exposes seven independently owned protocol components.
[`tetra-station`](crates/tetra-station/README.md) provides the host-only typed
programming/compiler and SQLite authority; it is not a dependency of the
portable cores.

- [Setup: radio, MMI and audio](docs/MS_GETTING_STARTED.md)
- [Radio configuration reference](docs/MS_CONFIG.md)
- [MS architecture and limitations](docs/MS_MODE.md)
- [Control, telemetry, provisioning and speech interface](examples/ms-interface/README.md)
- [Persistent host API and native-client contract](bins/magentastation/HOST_API.md)
- [ETSI user-SAP catalog and implementation coverage](docs/MS_USER_SAP.md)
- [Portable Rust/C integration and memory budgets](docs/PORTABLE_MS.md)
- [Portable MLE component](docs/PORTABLE_MLE.md)

## License

Licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for
provenance and attribution details.

## Acknowledgments

Thanks to [tetra-bluestation](https://github.com/MidnightBlueLabs/tetra-bluestation)
and [all its contributors](https://github.com/MidnightBlueLabs/tetra-bluestation/graphs/contributors)
for the foundation of MagentaStation.

Thanks also to Harald Welte and the Osmocom community for their foundational
TETRA work, Tatu Peltola for SoapySDR timestamp support and Viterbi work, and
Stichting NLnet / RETETRA3 for supporting upstream development.

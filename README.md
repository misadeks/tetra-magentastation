# TETRA MagentaStation

<img src="contrib/logo/magentastation.svg" alt="MagentaStation emblem" width="160" />

<sub>* MagentaStation is not affiliated with BlueStation or Midnight Blue.</sub>

MagentaStation is a TETRA mobile-station (MS) stack. It uses an SDR to receive a
cell's downlink, register, attach to talkgroups, and handle calls and short data
messages. The browser editor and native clients use the MS API.
Native clients handle microphone/speaker audio, using a codec such as
[libtetra-acelp](https://github.com/misadeks/libtetra-acelp), a Rust implementation
of the ETSI TETRA full-rate speech codec (EN 300 395-2). The radio transports
speech bits; it does not run the audio codec.

MagentaStation is derived from
[BlueStation](https://github.com/MidnightBlueLabs/tetra-bluestation), the
base-station (BS) implementation and counterpart, by Wouter Bokslag / Midnight
Blue and contributors.

## Build and run

Use current stable Rust, a C/C++ toolchain and the matching SoapySDR SDK.
SQLite is bundled with the build. A running device does not install packages.

```text
git clone https://github.com/misadeks/tetra-magentastation.git
cd tetra-magentastation
cargo build --locked --release -p magentastation
```

Set up the credential, private storage and host TOML using the
[setup guide](docs/MS_GETTING_STARTED.md). Start from
[`host.toml`](example_config/host.toml):

```sh
./target/release/magentastation config.toml
```

The same listener serves the browser and **`magentastation-host-v1`**
WebSocket at `/ms`. The host stays available when its radio child restarts.
Host/device setup lives in TOML. Codeplug versions, shared contacts, messages,
call history and operator choices live in SQLite. An editor does not take
control away from the native radio client.
SQLite stores these records in typed columns and related rows, not JSON
document bodies. See the [complete database schema](docs/SQLITE_SCHEMA.md).

The offline converter separates old radio TOML into codeplug, hardware and
address-book files. It opens no radio or database:

```text
magentastation --convert-legacy old-radio.toml --output codeplug.json --hardware-output device.toml --contacts-output contacts.json
```

New stores need explicit setup with valid programming. Backend `None` uses
no SDR and does not simulate radio time. For RF, use the actual identity,
acquisition data, device setup and trusted limits. Do not copy example
identity/frequency values into a real deployment. RF needs authorization.

The native MMI is a separate consumer. This repository provides its
[complete MMI contract](docs/MMI_PROTOCOL.md) and a
[read-only reference client](examples/ms-interface/README.md), not native-app
changes. Old radio TOML/interfaces remain an explicit
[compatibility runtime](examples/ms-interface/LEGACY_PROTOCOL.md), not the
SQLite-backed product host.

## Capabilities

The radio stack implements cell acquisition, random/reserved access, registration
and detach, group affiliation, group/individual/duplex call control, floor
control, TCH/S speech transport, DTMF, SDS/status and SDS-TL reports.

Optional [class-1 TAA1 radio authentication](docs/MS_AUTHENTICATION.md) supports
MS/SwMI and mutual exchanges with a privately provisioned host key. The MS portal
supports write-only key import and one-time random generation, with secure
commissioning and separate activation.

It is a partial TETRA implementation. TAA2 authentication, OTAR, air-interface
encryption, DMO, SNDCP packet data, full mobility/reselection and full
supplementary services are not implemented. There is no BS or monitor runtime.
The offline backend handles management only, not calls or simulated RF.
See [architecture and limitations](docs/MS_MODE.md) for details.

Save, next-start selection and running settings are separate. A name/contact
edit does not restart the radio. Other changes use the radio's call check
before restart. History shows what is known; accepting a message is not
proof that it was sent or delivered. The current backend cannot reliably
match all lower-layer or remote reports to a particular send.

## Libraries and documentation

The portable protocol/type libraries can run without `std` or an allocator.
Host adapters add SDR, network and file I/O. They do not require a graphical
desktop. An optional C ABI exposes seven separate protocol components.
[`tetra-station`](crates/tetra-station/README.md) provides the host-only typed
codeplug validation and SQLite storage. Portable cores do not depend on it.

- [Setup: radio, MMI and audio](docs/MS_GETTING_STARTED.md)
- [Radio configuration reference](docs/MS_CONFIG.md)
- [Full SQLite schema, relationships and migrations](docs/SQLITE_SCHEMA.md)
- [SQLite relationship graphs](docs/SQLITE_SCHEMA_GRAPH.md)
- [MS architecture and limitations](docs/MS_MODE.md)
- [Control, telemetry, provisioning and speech interface](examples/ms-interface/README.md)
- [Persistent host API and native-client contract](bins/magentastation/HOST_API.md)
- [Complete Android MMI wire contract and TNxx message definitions](docs/MMI_PROTOCOL.md)
- [mDNS discovery for Android and PC clients](docs/MS_DISCOVERY.md)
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

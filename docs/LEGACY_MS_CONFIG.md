# Legacy radio TOML reference

This describes the 0.6/0.7 import and compatibility format, not the persistent
host configuration. Use the [current configuration reference](MS_CONFIG.md)
for host TOML and SQLite programming. Import this format explicitly; normal
product operation does not rewrite it.

Pass the radio's TOML file as its only positional argument:

```sh
magentastation config.toml
```

Start from [config-ms.toml](../example_config/config-ms.toml) for SDR operation
or [config-offline.toml](../example_config/config-offline.toml) for management
without a radio. The Slint MMI has a **different** `config.toml`; its audio,
display and storage settings do not belong in this file.

The parser lives in
[`tetra-config/src/magentastation`](../crates/tetra-config/src/magentastation/mod.rs).
Settings below describe the current implementation, including stored codeplug
hints that are not consumed by the radio.

## Global settings

| Key | Required | Meaning |
| --- | --- | --- |
| `config_version` | yes | `"0.7"` for current files. Legacy `"0.6"` is also accepted. |
| `stack_mode` | yes | `"Ms"`. Other roles are rejected. |
| `debug_log` | no | Path for a separate verbose trace log. Leave unset for normal operation. |

## PHY and SDR

### `[phy_io]`

`backend = "SoapySdr"` opens an SDR. `backend = "None"` opens no PHY and serves
offline management only: no recovered time, registration, calls or speech.
Omit `[phy_io.soapysdr]` for the offline backend. Native SoapySDR linkage is
still needed by the `magentastation` executable, including headless deployments.

### `[phy_io.soapysdr]`

Program downlink carriers in `[[frequency_list]]`. The first candidate seeds
RX; MLE retunes while scanning. The MS learns the serving cell's uplink and
duplex spacing from SYSINFO. Fixed initial frequencies are optional.

| Key | Default | Meaning |
| --- | --- | --- |
| `device` | first supported device | SoapySDR selector, e.g. `"driver=sx"` |
| `sample_rate` | device-specific | RX/TX sample rate in Hz; SXceiver defaults to `600000` |
| `ppm_err` | `0` | Frequency-error correction |
| `rx_channel`, `tx_channel` | device-specific | Channel indices |
| `rx_antenna`, `tx_antenna` | device-specific | Antenna port names |
| `rx_gain_<element>` | device-specific | RX gain in dB, with a gain element supported by the selected driver |
| `tx_gain_<element>` | device-specific | TX gain in dB |
| `tx_freq` | first scan candidate | Legacy field name for the **downlink/RX** carrier in Hz |
| `rx_freq` | unset | Legacy field name for the **uplink/TX** carrier in Hz; runtime SYSINFO retunes TX |

The example's `rx_gain_lna`, `rx_gain_pga`, `tx_gain_dac` and `tx_gain_mixer`
are SX-specific. Use `SoapySDRUtil --probe` to inspect your device's names and
ranges. The low example TX gains are starting values, not a radio-independent
power setting. File-replay/debug keys such as `dl_input_file` are not supported.

## Network and MS identity

### `[net_info]`

| Key | Meaning |
| --- | --- |
| `mcc` | Home Mobile Country Code, 10 bits |
| `mnc` | Home Mobile Network Code, 14 bits |

The home network is always eligible. `[[network]]` adds other eligible
MCC/MNC pairs.

### `[ms]`

| Key | Default | Meaning |
| --- | --- | --- |
| `issi` | required | Own 24-bit ISSI, `1..=16777215` |
| `subscriber_class` | `1` | Class `1..=16`, checked against the cell's advertised bitmap |
| `attach_groups` | `[]` | Initial GSSIs to attach after registration |

An empty affiliation list does not disable registration or other uplink
signaling. Scanlist activation can add groups to the desired affiliation set.

### `[ms.registration]`

Optional, device-agnostic MM encoding policy, separate from subscriber class
and PHY power class. Omit it to preserve exact existing wire defaults:
10-bit initial/retry demands and command responses with class `0x180060`.

| Key | Default | Meaning |
| --- | --- | --- |
| `class_of_ms` | `0x180060` | Bounded 24-bit clear-mode class advertisement; `0x080000` advertises registration without voice/security, AI version 0 |
| `initial_class_of_ms` | `false` | Include the configured class in non-retry registration demands |
| `initial_ssi`, `initial_mni` | `false` | Include the existing own ISSI/home MCC-MNC |
| `initial_groups` | `false` | Include the desired groups using the existing bounded nested group element |
| `request_to_append_la` | `false` | Set the request-to-append-LA bit on non-retry demands |
| `energy_saving_mode` | absent | Optional StayAlive (`0`); economy modes are not implemented |

Command responses always include the configured class and retain existing
identity/group/report behavior. Retries remain minimal, even after a configured
initial demand. An empty desired group set omits the group element. Affiliation
after acceptance is unchanged. These switches change encoding, not admission,
service implementation or transport/security policy.

Clear-mode class profiles may vary voice (bit 4), CLCH-needed on carrier change
(bit 10), and AI version (bits 17–19). TS 100 392-2 V2.1.1 clause 16.10.5,
table 167 assigns versions `0..2`; `0` denotes edition 1 without security
functions. Version `3` remains accepted for exact legacy-default compatibility,
not because that historical table assigns it. Versions `4..7`, overflow and
reserved class bit 21 are invalid. The reversed end-to-end-encryption-not-supported
bit stays set; other capability claims return explicit unsupported errors,
including security flags combined with version `0`. The caller must truthfully
choose the advertised version, voice support and CLCH requirement; these fields
do not enable protocol implementations. Rust callers may use
`ClassOfMs::clear_mode(voice, clch_needed, air_interface_version)` or checked raw
values. Energy modes `1..7` remain unsupported; above `7` is invalid.
LA information is deliberately not exposed: the existing PDU
codec marks its layout unverified. Ciphering, authentication, extended and
proprietary elements remain unsupported.

The portable authority is `mm::RegistrationConfig`; Rust callers supply it to
`MmCore::handle_with_registration(event, &config)`. It is borrowed per call, so
no MM component storage grows. `handle(event)` uses `RegistrationConfig::DEFAULT`.
The desktop adapter reads the validated policy for each event.

C callers use the additive `tetra_ms_mm_push_event_with_registration` extension
in `tetra_mm.h`. Its separate 20-byte size/version-tagged input carries the
class and initial-field flags; set the class explicitly, zero reserved bytes,
and supply it on each call. Existing v1 config/event/action/status fields and
4608-byte opaque storage are unchanged; legacy `push_event` retains defaults.
Invalid extension inputs preserve protocol state and queued actions.

Portable callers may also set MM `AdmissionMode::ReceiveOnly` while idle with
no queued actions. It rejects local registration/group/detach operations and
registration-triggering activation/commands with `Error::ReceiveOnly`; passive
accepts cannot mark MM registered. Reset cancels work but preserves admission.
The additive C setter is `tetra_ms_mm_set_admission` in `tetra_admission.h`;
suppression returns `TETRA_MS_RECEIVE_ONLY` (`-17`) through both event APIs.

### `[duplex_table]`

Optional `overrides` maps a 3-bit duplex index to spacing in Hz. Unlisted entries
use the standard table for the band. Index 7 has no standard spacing:

```toml
[duplex_table]
overrides = [[7, 9400000]]
```

Only add an override that matches the network. The radio uses this table when
deriving the uplink from the serving cell's SYSINFO.

### Legacy `[cell_info]`

Normal MS files omit this section; the cell supplies identity and RF data.
`location_area` and `colour_code` can seed pre-registration/state fields.
Legacy `main_carrier`, `freq_band`, `freq_offset`, `duplex_spacing`,
`custom_duplex_spacing` and `reverse_operation` are accepted but do not
replace received SYSINFO. If the section is present, include `location_area`.
Canonical MS write-back omits default seeds, but preserves nondefault legacy
values so a read/edit/write cycle cannot discard them.

BS broadcast/service, subscriber-routing and timezone fields, and `[brew]`,
are not supported configuration sections here.

## Codeplug

The codeplug is the radio's persistent programming data: names, groups,
networks, frequencies, contacts and related hints. It is an application
structure, not a standardized TETRA provisioning protocol.

### Folders and talkgroups

| Table | Fields |
| --- | --- |
| `[[folder]]` | Unique `id`, display `name`, optional `order` |
| `[[talkgroup]]` | 24-bit `gssi`, `name`, optional folder `id` in `folder`, optional `class_of_usage` (`0..=7`) and `order` |

```toml
[[folder]]
id = "work"
name = "Work"
order = 1

[[talkgroup]]
gssi = 101
name = "Dispatch"
folder = "work"
class_of_usage = 0
order = 1
```

Display names/grouping are for the MMI. Group affiliation uses the identities,
not the labels.

### Additional networks

`[[network]]` contains `mcc`, `mnc`, optional `name` and `priority` (default `0`).
The MLE uses the home network plus this list as an eligibility set. `priority`
is stored for application ordering; current cell selection does not rank
networks by it.

### Frequency lists

`[[frequency_list]]` defines named downlink scan candidates:

| Key | Meaning |
| --- | --- |
| `name` | Unique label |
| `mode` | `"List"` or `"Range"` |
| `frequencies` | Frequencies in Hz for `"List"` |
| `dwell_ms` | Positive stored dwell hint; default `1000` |

```toml
[[frequency_list]]
name = "primary"
mode = "List"
frequencies = [439825000, 439850000]
dwell_ms = 800
```

All lists combine into a deduplicated candidate sequence, preserving programmed
order. Automatic acquisition camps on a suitable cell; it does not measure all
candidates and select the strongest. The SoapySDR PHY adapter advances empty-carrier
scanning through its fixed scan-dwell heartbeat, not a per-list `dwell_ms` timer.
Treat `dwell_ms` as a stored hint, not an exact timing control.

For `"Range"`, use one **single-bracket** subtable:

```toml
[[frequency_list]]
name = "band4"
mode = "Range"
dwell_ms = 800

[frequency_list.range]
band = 4
start_carrier = 1500
stop_carrier = 1600
step = 1
offsets = [0, 6250]
```

The carrier bounds are inclusive; `step` is at least 1 in 25 kHz carrier units.
Offsets may be `0`, `6250`, `-6250` or `12500` Hz; absent/empty uses `[0]`.
Portable MLE lists hold at most 256 candidate carriers.

Manual surveys use the same candidates and report results through
`MsScanResult` / `MsScanComplete`. A nonempty programmed candidate set limits
`CampOnCell` choices to that set.

### Carrier overrides

`[[carrier_override]]` stores per-carrier hints for applications. Current
radio selection **does not consume these overrides**: `rx_only` is
not a TX inhibit, `colour_code` is not a camp lock, and the per-carrier duplex
hints do not override received SYSINFO. Use `[duplex_table]` for the implemented
spacing override.

| Key | Meaning |
| --- | --- |
| `name` | Unique label |
| `band`, `carrier`, `freq_offset` | Band/carrier form; offset in Hz |
| `dl_freq` | Absolute downlink frequency alternative |
| `colour_code` | Stored 6-bit colour hint |
| `duplex_index` | Stored 3-bit duplex hint |
| `custom_duplex_spacing` | Stored spacing hint in Hz |
| `rx_only` | Stored receive-only preference; **not enforced by the radio** |

If both absolute and band/carrier forms are supplied, they must agree:

```toml
[[carrier_override]]
name = "site-one"
dl_freq = 439825000
colour_code = 1
rx_only = true
```

### Scanlists

`[[scanlist]]` groups programmed talkgroups for affiliation, not carrier scanning.
Fields are `name`, `talkgroups` (GSSI array), `active` (default `false`) and
`order`. Every GSSI must refer to a `[[talkgroup]]`.

The desired affiliation set is `[ms].attach_groups` plus groups in all active
scanlists. The MMI can toggle a list live with `ActivateScanlist`; removing one
list does not detach a group still needed by another.

```toml
[[scanlist]]
name = "Dispatch"
talkgroups = [101]
active = true
order = 1
```

### Gateways and contacts

`[[gateway]]` defines `id`, `name`, a 24-bit `gateway_issi` and optional
access-code `prefix`. A phone call is an individual call to that ISSI with
external-number digits in U-SETUP; network-side routing belongs to the gateway.

`[[contact]]` has `name`, optional `callsign` and `order`, and exactly one
destination form: `issi` **or** `number` plus `gateway`. The prefix and number
together must fit 24 digits from `0-9 * # +`.

```toml
[[gateway]]
id = "office"
name = "Office PABX"
gateway_issi = 8000002
prefix = "9"

[[contact]]
name = "Dispatch lead"
issi = 2000123
order = 1

[[contact]]
name = "Front desk"
number = "1234"
gateway = "office"
order = 2
```

### Codeplug settings

`[codeplug.home_display]` stores `enabled` (default `false`) and SDS protocol
identifier `pid` (default `130`, range `0..=255`). Applications can use this
when composing home-display messages. The setting does not itself send an SDS.

## Unified MS interface

The MS owns one WebSocket server; the application connects to it. Omitting
`[interface]` uses these defaults:

```toml
[interface]
mode = "Server"
bind = "127.0.0.1"
port = 9100
allowed_origins = []
```

The fixed route is `/ms`; negotiate `magentastation-ms-v1`, then authenticate
and negotiate the schema in the JSON `hello` before any commands. The server
accepts one controller only. `bind` must be a loopback IP and `port` nonzero.
An optional `token` must be at least 32 bytes; set `MS_INTERFACE_TOKEN` in the
reference client's environment to match it. Treat `"********"` as a reserved
redaction sentinel, not a usable token.

Native clients omit `Origin`. Browser clients must supply an origin exactly
matching an entry in `allowed_origins` (including scheme and port); the default
rejects all browser origins. Never add a wildcard. Loopback without a token
trusts other local processes. For remote use configure a token and a secure,
access-controlled tunnel or TLS reverse proxy to loopback; **native WSS and
non-loopback binds are not implemented**. Do not forward the plaintext socket
directly onto a network or expose secrets in URLs.

See the [session protocol](../examples/ms-interface/README.md) for bootstrap,
snapshot ordering, queue limits, deadlines, reconnect and controller-loss policy.

### Explicit legacy compatibility

Both sections describe **servers the radio connects to**, usually the MMI.
They are accepted only in explicit legacy mode, never mixed with server mode:

```toml
[interface]
mode = "Legacy"

[command]
host = "127.0.0.1"
port = 9102
use_tls = false

[telemetry]
host = "127.0.0.1"
port = 9101
use_tls = false
```

| Key | Meaning |
| --- | --- |
| `host`, `port` | Server address; required when the section is present |
| `use_tls` | `false` by default; `true` uses `wss://` |
| `ca_cert` | Optional DER certificate; requires TLS |
| `username`, `password` | Optional HTTP Basic credentials; supply both or neither |

The legacy control section is `[command]`, not `[control]`. Legacy mode alone
uses the old two subprotocols and UTF-8 JSON in binary frames, without unified
session fencing/snapshots. Radio acquisition does not depend on either UI mode.
Old TOML files must migrate their endpoint sections or explicitly opt into Legacy.

## Saving and applying changes

`GetConfig` returns the **active** config with interface tokens and endpoint passwords redacted as
`"********"`. `SetConfig` parses and normalizes a complete TOML document, writes
the startup config path, and classifies the change:

| Change | Effect |
| --- | --- |
| Codeplug only: folders, groups, networks, frequency lists, carrier hints, scanlists, gateways, contacts or display settings | Saved and applied live; no restart needed for that edit |
| Structural: SDR/backend, network identity, ISSI, duplex table, endpoints, legacy cell seeds or logging | Saved to disk, active configuration retained until restart; `restart_required = true` |

An unchanged redaction sentinel preserves the corresponding active secret.
Removing a credential section removes that setting. Files store real passwords,
and write-back replaces comments/formatting, so set appropriate file permissions.
Write failures return a negative acknowledgement; the radio account must be
able to write the file it loaded.

`SetConfig` logs omit the submitted TOML. Rejected TOML reports syntax/field-value
errors with line and column, without source excerpts; other validation failures
use a generic diagnostic so supplied values cannot reach logs or replies.

`ApplyConfig` starts a best-effort detach drain and exits **75** only when a
structural change is pending. A supervisor must start the process again.
With nothing pending it acknowledges without restarting. Offline management
serves `GetInterfaceVersion`, `GetState`, `GetConfig`, `SetConfig` and `ApplyConfig`
before downlink synchronization. MM radio requests wait for protocol ticks within
the current session only; offline CMCE call/SDS commands are explicitly rejected.

The MMI's display/audio configuration and local history are separate files;
see the [current setup and migration guide](MS_GETTING_STARTED.md).

## Scheduling and logging

The MS is receive-timed: missing SDR samples can break synchronization. On a
shared host, watch for `Lost ... samples`, repeated downlink-failure messages,
CPU load and power/thermal throttling. On a Pi, `vcgencmd get_throttled` can help
identify the latter. These symptoms can also have RF/driver causes.

The [sample systemd unit](../example_config/magentastation.service) uses FIFO
priority `73` and CPUs `2 3`; adjust these to the machine. Keep UI/audio work
off the radio's assigned CPUs where possible. Do not copy kernel isolation or
IRQ masks without measuring the relevant hardware. The separate
[MMI Pi guide](https://github.com/misadeks/tetra-bluestation-mmi/blob/master/PI_SETUP.md)
has display/audio deployment details.

Logging uses `tracing`; set `RUST_LOG=info` for normal runs or
`RUST_LOG=info,tetra_entities::mm=debug` for targeted diagnostics. `debug_log`
writes a separate verbose file even when console logging is quiet.

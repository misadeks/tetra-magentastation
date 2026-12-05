# Finding the MS with mDNS

The host advertises its existing API with DNS-SD. This works over an ordinary
USB network interface or local network; it does not configure USB networking,
DHCP or a raw USB/serial transport.

Discovery does not change authentication settings. TLS and token authentication
remain the defaults; explicit private-link HTTP/open-access options are in
[Settings](MS_CONFIG.md). Discovery does not pair clients,
grant roles, start the radio or take the controller lease.

## Service and TXT records

Browse `_magentastation._tcp.local.`. Android NSD uses the service type
`_magentastation._tcp.`. Resolve the service's SRV, TXT and A/AAAA records.

The SRV port is the actual API listener port. TXT values are UTF-8 strings:

| Key | Value |
| --- | --- |
| `api` | `1` |
| `protocol` | `magentastation-host-v1` |
| `path` | `/ms` |
| `tls` | `1` for HTTPS/WSS, `0` for HTTP/WS |
| `authority` | One exact configured HTTP authority, including the port when required |

No token, certificate key, subscriber identity, contact or radio programming
is advertised. There is no persistent station ID in this discovery version.
Existing non-loopback validation requires TLS by default. A host explicitly
configured with `allow_insecure_http` on a concrete private/link-local bind can
advertise `tls=0`. Discovery itself never enables that option.
The instance name is a display hint and may change to resolve a name conflict.
An authenticated snapshot supplies the store identity when storage is ready.

## Host configuration

Discovery defaults to enabled with display name `MagentaStation`. A
loopback-only listener is never advertised. The example host therefore remains
local-only until its ordinary listener, access and TLS settings are configured
for remote use.

Optional host settings:

```toml
[management.discovery]
enabled = true
name = "MagentaStation"
# authority = "station.local:9100"
```

`name` must contain 1 through 63 UTF-8 bytes and no control characters.
An explicit `authority` must already be in `management.served_authorities`.
Otherwise the host chooses the first eligible served authority whose port
and address family match the listener. It skips loopback, wildcard and
unreachable bind-address choices. The host does not add a new allowed
authority or origin merely because mDNS is enabled.

For a TLS deployment, use an authority covered by the server certificate.
A `.local` DNS name is convenient: its name can also be the mDNS hostname.
An address-based deployment needs the matching IP certificate identity.
Discovery never disables normal TLS verification.

A concrete bind/address authority advertises only that address and interface.
A wildcard listener with a DNS authority discovers addresses on the listener's
IP family and updates them when interfaces change. Loopback is excluded.
USB interface changes are checked every two seconds; no radio restart is needed.
SRV/TXT/address records use a 120-second TTL, and normal shutdown withdraws
the advertisement.

## Android and PC connection procedure

1. Browse and resolve the service using the platform's DNS-SD support.
2. Check `api`, `protocol`, `path`, `tls` and the SRV port before presenting
   it as a compatible candidate.
3. Keep the resolved network interface and IPv6 scope IDs. On Android,
   connect on `NsdServiceInfo`'s network using network-bound sockets, even
   when Wi-Fi or mobile data remains the default Internet connection.
4. Use resolved addresses for the connection and the advertised authority
   for HTTP `Host` and the expected TLS server name. A hostname may require
   a network-scoped DNS override using the resolved addresses. For a numeric
   authority, use that matching address.
5. Apply the existing server-trust and credential configuration. Then send
   the normal authenticated hello and wait for welcome plus snapshot.

Discovery data is unauthenticated. Do not send a saved token just because a
service claims a familiar name, address or ID. Do not automatically transfer
credentials to a new authority or bypass certificate/hostname checks.
The SRV resolver hostname alone is not a trusted TLS identity.
Do not downgrade to HTTP because a TXT record says `tls=0`; only an explicitly
configured trusted private-link client profile may use that mode. It is not
encrypted and does not authenticate the server.

Android applications must handle the applicable local-network permissions.
They must not require Internet validation for the local USB connection.
See the platform's [NSD guide](https://developer.android.com/develop/connectivity/wifi/use-nsd)
and [NsdManager reference](https://developer.android.com/reference/android/net/nsd/NsdManager).

Keep a remembered/manual endpoint option. Multicast may be blocked by a
firewall or network; mDNS is link-local, not an Internet rendezvous service.
This implementation does not add a custom UDP discovery protocol.
Reconnection still uses a fresh host session and must not restore PTT,
pending commands or controller ownership from an old session.

## Status and failure behaviour

`host.status`, snapshots and `host.health` include `discovery`:

- `state`: `disabled`, `starting`, `running` or `error`.
- `reason`: null or a readable reason.
- `service_type`: the full DNS-SD type.
- A selected endpoint also includes `name`, `authority`, `port` and `tls`.

`running` means the daemon and service registration are active. It does not
prove that every interface currently has a usable address or that a
particular client can receive multicast. `name` is the configured display
name; DNS conflict resolution may rename the actual instance.

Invalid host discovery settings are rejected during configuration validation.
A runtime mDNS failure is logged and reported in discovery status without
stopping the configured API or radio. Disabling discovery does not disable
manual API connections.

The responder is part of the host, not the radio child. Applying programming
or restarting the child does not restart discovery.

## Checks

Unit tests cover authority selection, address-family/bind restrictions,
metadata, defaults, disabled/loopback behaviour and explicit failure status.
A separate test resolves and withdraws a real advertisement using isolated
loopback multicast and a temporary UDP port:

```text
cargo test -p magentastation --bin magentastation real_responder_can_be_resolved_and_withdrawn -- --ignored
```

This software check does not qualify every target's USB driver, firewall,
multicast support or Android permission behaviour.

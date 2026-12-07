# Radio authentication

Radio authentication proves knowledge of the subscriber's secret key to the
TETRA infrastructure. It can also verify the infrastructure before the MS
accepts registration. It is separate from the browser/native client's login.
It does not enable encryption or grant network service by itself.

## Implemented scope

The MS implements **TAA1 authentication in security class 1**:

- SwMI-initiated authentication of the MS, including mutual authentication.
- MS-initiated authentication of the SwMI, including the mutual exchange.
- D/U-AUTHENTICATION demand, response, result and reject PDUs.
- Clear-mode authentication results combined with D-LOCATION UPDATE ACCEPT.
- T354, failed-proof rejection, stale-response handling and bounded cell
  reselection through the existing MLE.

TAA2, security classes 2/3, air-interface encryption, OTAR, TSIM hardware/PIN
access and equipment-information requests are not implemented by this feature.
Unsupported cipher-key/equipment fields are rejected, not treated as proof
of authentication. No encryption capability is advertised.

The implementation follows:

| Document | Used for |
| --- | --- |
| [TS 100 392-7 V4.2.1](https://www.etsi.org/deliver/etsi_ts/100300_100399/10039207/04.02.01_60/ts_10039207v040201p.pdf) | Authentication sequences, registration interaction, annex A PDUs/elements and annex C timers |
| [TS 104 053-3 V1.1.1](https://www.etsi.org/deliver/etsi_ts/104000_104099/10405303/01.01.01_60/ts_10405303v010101p.pdf) | Public HURDLE-II and TAA1 primitive specification |
| [TS 100 392-2 V3.10.1](https://www.etsi.org/deliver/etsi_ts/100300_100399/10039202/03.10.01_60/ts_10039202v031001p.pdf) | MM registration, rejection counts and MLE cell selection |

The HURDLE-II code was adapted from the Apache-2.0
[`tetra-security`](https://github.com/DavidHarcs/tetra-security/tree/5000f1303daefc54f80f9801bdb1a255f94aa131)
implementation. Only the needed portable primitives are used; its higher Rust
toolchain requirement, key store and encryption runtime are not dependencies.
S-box selection scans the fixed table rather than using secret-dependent
indices. Secret key and scheduled-key buffers are erased when released.
These measures do not establish physical side-channel resistance.

## Provisioning

Keep the subscriber key in a protected persistent **host-owned file**, separate
from programming, contacts, the SQLite database and management credentials.
Existing files with exactly 16 binary key bytes remain supported. New portal
writes use the private record format below. There is no built-in key,
automatic key generation or fallback when the file is missing or invalid.
Do not put real keys in Git, logs, URLs, exports or support bundles.

Add this optional section to host TOML, using the actual provisioned ITSI:

```toml
[radio_authentication]
key_file = "station-data/authentication.key"
issi = 1000001
mcc = 901
mnc = 9999
authenticate_network = true
allow_insecure_provisioning = false
```

The identity values above are examples, not a deployment profile. The key must
belong to the MS identity and home network in the selected programming.
Relative key paths are resolved from the host TOML directory. Protect the file
with the host filesystem's access controls.

`authenticate_network` defaults to true. The MS challenges the SwMI during
registration and requests a counterchallenge response when the SwMI initiates
authentication. It does not accept registration before that proof is verified.
Setting it explicitly false permits one-way authentication of the MS without
requiring a proof from the SwMI. It does not make a failed proof successful.

The radio child reads the key before building the stack and holds it only in
private runtime memory. Missing, short, long or wrongly bound key configuration
keeps the radio off while management remains available. Portal key changes
require a stopped engine, not merely a fault with pending automatic retries.
The next explicit engine start loads the saved key; a name or contact edit
does not reload it.
Existing configurations without this section retain clear-mode registration
and reply to an authentication demand with Authentication not supported.
The authentication capability bit is added to the initial class-of-MS
advertisement only when the key provider is configured.

### Portal commissioning

Configure the host section and explicitly prepare its persistent key file while
the host is stopped:

```text
magentastation --initialize-radio-key-store HOST_TOML
```

This command validates the existing database and boot-selected ITSI, refuses
an existing key file, and creates a disabled record with **no key**. It never
creates a station database or generates a credential. A supported database
migration must finish before preparation. Missing or corrupt key files require
explicit local recovery, not automatic initialization.

Maintenance > Radio authentication provides write-only import of exactly
32 hexadecimal characters and explicit MS-side generation using OS randomness.
A successful generation returns the 128-bit key once. The browser clears its
display on dismissal and does not put it in draft storage. Import never returns
the supplied key. Neither workflow enables authentication or starts the engine.
Enable it separately after confirming that the matching key is installed in the
SwMI. Disabling retains the private key and takes effect at the next start.

Key mutations require authenticated HTTPS by default. The ordinary
passwordless/private-HTTP portal remains usable, but its key controls are
unavailable. An administrator can explicitly set
`allow_insecure_provisioning=true` on a concrete private/link-local or loopback
listener. Every mutation then also requires a client acknowledgement of the
unprotected connection. A private address is not proof of an isolated link;
this exception can expose keys and permit unauthorized replacement.

The API does not read back stored keys. This is **not hardware
non-exportability**: a privileged host user, a compromised browser or captured
unprotected traffic can obtain software-held/displayed keys. Stronger protection
needs a TSIM or secure-element implementation, which is outside this feature.

Writes check host lifetime, expected key generation and a non-nil operation UUID,
then lock the key store without waiting. Repeating the latest import with the
same key or enabled-state update confirms the committed result. Repeating a
generation returns only metadata, never the stored key. If its first response
was lost, the key cannot be recovered through the API. Keep authentication
disabled unless you already have the matching key; a replacement must be an
explicit, coordinated operation. The browser never automatically retries.

### Private key-file formats and recovery

Format 0 is the legacy 16-byte binary key, configured and enabled, generation 0.
An explicit portal write upgrades it to format 1. Format 1 is 80 bytes:

| Bytes | Meaning |
| --- | --- |
| 0-3 | ASCII `MSAK` |
| 4 | Format version 1 |
| 5 | Bit 0: configured; bit 1: enabled; other bits zero |
| 6 | Latest operation: 0 initialize, 1 import, 2 generate, 3 enabled-state update |
| 7 | Reserved zero |
| 8-15 | Big-endian nonzero u64 generation |
| 16-31 | Non-nil latest operation UUID |
| 32-47 | 16-byte key; zero only as unused storage when not configured |
| 48-79 | SHA-256 of bytes 0-47 |

The digest detects damaged records; it is private and is not a public key
fingerprint or protection against privileged tampering. Disabled records do
not install an authentication provider. An initialized record contains no
credential, not a default all-zero credential.

Writes create owner-only files on Unix, sync the replacement and one
`.previous` record, rename atomically, and sync the parent directory where
supported. Windows uses the directory's inherited ACL; protect that directory.
The backup is the previous **record**, not permanent key history. Keep a separate
protected recovery copy when needed. Settings exports and SQLite backups do
not contain any radio keys.

A failed commit is never reported as Save success. A failure after publication
has an unknown outcome until an explicit retry confirms durability. Fixed
`.pending` and `.previous.pending` files bound staging storage. If an interrupted
write leaves either file, further writes refuse until local recovery; they do not
discard the staged material. Stop the host, preserve the primary, previous and
pending records, verify their format/identity and restore the intended complete
record using protected local maintenance. Do not blindly promote a generated
key whose result was never received.

Before returning to a binary that only reads format 0, stop the host and restore
its compatible paired configuration/key backup. Never pass format 1 to that
loader or restore older keys through a live radio. Key-file format 1 is separate
from database format 4, host TOML 1, programming JSON 2 and WebSocket version 1.

## Failure and recovery

Successful local cryptography is not an authentication result. The peer's
confirmation is checked, and registration acceptance remains a separate step.
An incorrect SwMI response produces a negative U-AUTHENTICATION RESULT and an
LA-rejection request. Reselection waits for that result's transmission receipt,
or a bounded failed-handoff timeout, before leaving the cell. Manual selection
does not silently turn into an automatic survey.

T354 is 30 seconds, rounded up to 2,118 recovered downlink slots. It replaces
T351 during authentication and remains active until a combined registration
finishes. Failure or timeout restores the prior authentication state; no late
response can complete an abandoned exchange. A new exchange uses fresh
OS-supplied random challenge bytes. A repeated demand reuses its pending
counterchallenge rather than extending the deadline or starting another one.

Authentication failures count as system rejections where required by MM.
Secrets, challenges, authentication status and live registration grants are
not restored from the station database after restart.

## Interfaces and validation

Host TOML remains version 1, codeplug JSON 2, database format 4 and the public
WebSocket protocol version and radio primitive catalogue remain unchanged.
The existing [management API](MMI_MANAGEMENT.md#radio-key-commissioning) adds
status, write-only import, one-time generation and enabled-state operations.
There is no stored-key read operation. Management access and controller leases
are otherwise unaffected by radio authentication.

The portable authentication state is caller-owned and bounded to 128 bytes;
the existing clear-mode MM/C ABI storage and aggregate memory limits remain
unchanged. Software tests cover independent reference vectors, both exchange
directions, mutual confirmation, bad proofs, combined-registration rejection,
timeouts, receive-only behavior, handoff ordering and failed key provisioning.
They do not qualify RF timing, physical power loss, hardware key protection,
real TSIM interoperability or a live network. Use only approved identities and
keys, and obtain explicit authorization before any real-radio test.

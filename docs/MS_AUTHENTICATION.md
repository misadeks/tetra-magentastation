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
The file must contain exactly 16 binary key bytes. There is no built-in key,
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
keeps the radio off while management remains available. Key changes require an
explicit radio/host restart; a name or contact edit does not reload a key.
Existing configurations without this section retain clear-mode registration
and reply to an authentication demand with Authentication not supported.
The authentication capability bit is added to the initial class-of-MS
advertisement only when the key provider is configured.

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
WebSocket protocol/catalogue remain unchanged. There is no MMI operation for
reading or setting a subscriber key. Management access and controller leases
are unaffected by radio authentication.

The portable authentication state is caller-owned and bounded to 128 bytes;
the existing clear-mode MM/C ABI storage and aggregate memory limits remain
unchanged. Software tests cover independent reference vectors, both exchange
directions, mutual confirmation, bad proofs, combined-registration rejection,
timeouts, receive-only behavior, handoff ordering and failed key provisioning.
They do not qualify RF timing, physical power loss, hardware key protection,
real TSIM interoperability or a live network. Use only approved identities and
keys, and obtain explicit authorization before any real-radio test.

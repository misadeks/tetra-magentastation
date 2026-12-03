# Station configuration reference

MagentaStation has two authorities:

| Authority | Contents |
| --- | --- |
| Host `config.toml` | Database/binding locations, listener and browser editor, credentials/TLS references, logging, recovery and supervisor policy |
| SQLite station store | Radio/subscriber programming, codeplug, immutable revisions, messages/outbox, call history and portable operator state |

No setting is independently editable in both stores. Host changes use a
service-level restart; activating radio programming restarts only the engine
when its effective settings change. Runtime actions and user-data writes are
not configuration restarts.

## Host TOML

Start with [`example_config/host.toml`](../example_config/host.toml), copy it to
your own `config.toml`, and provision its credential file before starting.
Paths are resolved relative to the TOML file, not the current directory.
The host parser rejects unknown fields.

| Section/key | Meaning |
| --- | --- |
| `schema_version` | Host schema; currently `1` |
| `storage.database` | Local SQLite file; not a network-shared file |
| `storage.binding` | Separate expected-store/recovery identity binding |
| `management.bind`, `port` | Explicit listener IP and nonzero port |
| `management.editor_enabled` | Serve embedded editor assets on that listener |
| `management.served_authorities` | Exact permitted HTTP Host authorities, including port where used |
| `management.allowed_origins` | Exact browser scheme/authority origins |
| `management.token_file` | Protected authentication file; never a token in the URL or assets |
| `management.tls.certificate_file`, `private_key_file` | Actual TLS PEM inputs for secured access |
| `logging.filter`, `directory` | Host logging policy and optional directory |
| `recovery.backup_directory` | Restricted station-backup location |
| `recovery.allow_last_good_fallback` | Explicit recovery policy; not permission to reset a missing database |
| `supervisor.max_fault_restarts` | Bounded engine retry budget, default `3` |
| `supervisor.restart_delay_ms` | Nonzero retry delay, default `1000` |
| `supervisor.init_timeout_ms` | Engine initialization deadline, default `30000`, maximum `300000` |

Loopback is the safe default. Non-loopback binding requires real TLS and an
authentication reference. Browser trust must be established through the OS/
browser; JavaScript cannot bypass an untrusted certificate. Configure exact
served authorities and origins for the actual USB/LAN hostname or address.
DHCP/addressing is deployment configuration, not authorization or discovery.

The token file contains a single random token of at least 24 bytes, or a
role-scoped JSON credential set as documented in the
[host contract](../bins/magentastation/HOST_API.md#trust-and-sessions).
Protect credentials, keys, database/binding, journals, backups and logs with
OS permissions. SQLite is not encryption or secure erasure.

## Radio programming

The versioned typed document is
[`StationDocument`](../crates/tetra-station/src/model.rs), exchanged as JSON
through the host API and compiled to a bounded engine snapshot.

| Domain | Programming |
| --- | --- |
| `subscriber` | Own ISSI, subscriber class and supported MM registration policy |
| `device` | `None`/SoapySDR backend, selector, rate, antennas, gains and calibration |
| `legacy_seeds` | Explicitly retained radio acquisition compatibility values |
| `codeplug.networks`, `home_network` | Codeplug-wide allowed networks and stable home-network reference |
| `codeplug.folders`, `talkgroups` | Stable object IDs, aliases, GSSIs, ordering and folder relationships |
| `codeplug.frequency_lists`, `acquisition` | Programmed downlink lists/ranges and their acquisition order |
| `codeplug.scanlists`, `startup` | Named membership and explicit next-boot affiliation defaults |
| `codeplug.contacts`, `gateways` | Individual/external-number targets and gateway ISSIs/prefixes |
| `codeplug.duplex`, `features`, `legacy` | Supported RF programming, feature policy and explicitly retained hints |

Names are labels, not keys. References stay within one complete configuration
revision. Deletion must explicitly resolve dependants; no hidden cascade.
Programming a talkgroup does not attach it. Startup lists, current desired
affiliations, confirmed network groups and the preferred transmit destination
are separate state.

The compiler checks protocol bounds and effective target limits before a
revision is committed or activated. The default profile allows at most 63
initial groups and 256 unique acquisition candidates; constrained profiles can
reduce those limits. Range expansion, references and duplicate identities are
validated. Storing a field is not evidence that the underlying radio feature
exists.

## Saved, selected and active

1. Read the **saved** revision and edit a local draft.
2. Validate/stage against that exact base revision.
3. Commit with compare-and-swap; acknowledge Save only after durable commit.
4. Explicitly Apply the selected immutable revision.

Save does not change boot selection or active radio state. A later Save cannot
retarget an in-flight Apply. Cold/fault startup does not blindly choose the
latest un-applied saved document.

The host reports active only from a live, matching engine initialization
acknowledgement. When the engine is down, active is unavailable; last-active
and last-good are historical. Network registration is not engine readiness.
An equal engine fingerprint permits host-only metadata activation without
detaching the radio. An effective engine change uses controlled restart,
with actual owner-thread call admission rather than a stale UI snapshot.

Management remains available through engine failures/restarts. A failed
activation is explicit; it does not fabricate success or silently reset
identity. Recovery and startup-target changes are privileged operations.

## Shared records and operator state

The station owns SDS inbox/outbox, call records, read/delete state and portable
operator choices. Clients use bounded pages and durable change cursors.
The current RF controller lease is not ownership of those stored records.

PTT, grants, pending call requests and uncertain sends never resume from saved
preferences. Same-host engine restart revalidates current intent; cold startup
uses programmed defaults or an explicitly enabled resume policy.

Outbox admission, local stack acceptance, local transfer result and remote
report are distinct. See the [interface contract](../bins/magentastation/HOST_API.md)
for currently unavailable evidence, cancellation boundaries and explicit retries.

## Import, export and recovery

Use `--convert-legacy` to convert a 0.6/0.7 file without opening a radio or store.
It writes UTF-8 JSON with `--output` and refuses to overwrite an existing file.
The [legacy reference](LEGACY_MS_CONFIG.md) documents the old fields and their
historical frequency-direction naming.

Portable codeplug export excludes subscriber/device programming, host secrets
and history. Full station programming export is still not a database backup.
Use the SQLite backup API through management for a consistent backup. Restoring
one rolls user data back, changes recovery identity, invalidates old cursors,
and quarantines uncertain pending sends. Configuration-revision rollback does
not roll messages and call history back.

Normal startup never creates an empty replacement store. Explicit
initialization/import/adoption and interrupted-provisioning/restore recovery
are separate operations. A lost, corrupt, unbound or incompatible store leaves
management available with RF inhibited.

## Carrier overrides

Legacy carrier hints, including colour, duplex and `rx_only`, are not general
enforced capabilities. An empty affiliation list is not receive-only:
registration itself may transmit. Do not rely on an imported hint as a TX
inhibit. Unsupported operational claims must be rejected or shown as hints.

## Scheduling and logging

Radio protocol time comes from recovered RX slots. Neither health collection,
database work nor the host supervisor creates artificial TDMA ticks. Storage,
parsing and health sampling stay outside the RF scheduler.

The sample service does not impose a universal real-time CPU/priority policy
on the entire host. Qualify driver timing, CPU affinity, memory and storage
latency on the target before adding deployment-specific scheduling.
Keep verbose packet/frame logging temporary and protect diagnostic exports.

# Device-hosted programming and status

These are embedded static assets for the MagentaStation host, not a standalone
frontend service. The device needs no Node.js, CDN, framework, or build step.
The host serves `/`, `/styles.css`, `/app.js`, `/api.js`, `/model.js`, and the
existing project emblem at `/magentastation.svg`. Application requests use the
same-origin `/ms` WebSocket with subprotocol `magentastation-host-v1`.

Open the configured device address and enter the locally provisioned management
credential. It is sent only in the authenticated session handshake, retained
only in page memory, and never written to URLs, browser storage, or downloads.
Reloading requires authentication again. This browser requests management only;
it does not acquire or release the native frontend's radio-control lease.
Certificate trust must be established through the operating system/browser.
JavaScript cannot override an untrusted device certificate.

## Programming

The editor opens **saved**, not active, programming. Structured forms edit a
local draft with immutable object IDs, explicit ordering, and reference checks.
Programming is the default workspace: a codeplug tree, searchable alias/identity
table, and a selected object's property pane. Use the list's Up/Down keys to
select records. Duplicate assigns a new internal stable ID but does not invent
a new GSSI/ISSI; resolve identity uniqueness before saving.
Startup affiliation defaults are separate from remembered operator intent and
actual radio affiliations.

The compact toolbar separates **Read radio** (read latest saved programming),
**Open file** (local draft), **Save file** (export only), **Validate & review**,
**Save revision** (durable CAS), and **Apply saved** (explicit activation).

Use **Validate & review**, inspect field diagnostics, changed paths, and restart
impact, then **Save validated revision**. Save uses the original complete
`RevisionToken` as a compare-and-swap precondition. It changes neither
boot-selected nor active programming. **Apply saved revision** separately
selects the exact immutable revision. It refuses to force disruption of an active
call. Only the server's live initialization evidence establishes active state;
network registration is separate.

Conflicts never overwrite another frontend's changes. Export the local draft,
reload the latest saved document, and reapply changes deliberately. Drafts
survive transient disconnects in page memory, but do not survive page reload.
No save, message submission, or radio action is automatically replayed.
After a timeout or lost response, inspect authoritative station state before
retrying a write.

## History and maintenance

Messages and call records come from the station database, with bounded keyset
pages and durable-cursor checks. Read state and deletion affect all frontends.
Reset an expired/restored-store history view explicitly. Unknown outgoing
outcomes remain unknown; local admission, a local transfer result, and a remote
report are not interchangeable with delivered/read. Raw SDS bytes and valid
bit length are preserved without guessing a text encoding.

Portable codeplug export omits subscriber identity, hardware, host settings, and
history. Full station JSON and legacy TOML exports are radio-configuration
snapshots, not database backups. Full device backups include shared user data.
Restoring one rolls that data back, invalidates old cursors, and requires
separate engine start. Protect exported files and backups appropriately.
Deletion is not secure erasure of flash or old backups.

Host listener/authentication/logging/database-location settings remain
administrator-managed TOML, outside radio revisions. The recovery controls use
actual host operations; no empty replacement store is created automatically.
Never use first-install initialization to hide loss of an existing database.

## Development checks

Node.js is needed only for development tests. From this directory:

```powershell
npm ci
npx playwright install chromium
npm test
npm run test:browser
```

`tests/station-fixture.js` and the intercepted WebSocket in `tests/browser.mjs`
are explicitly synthetic test fixtures. Production code never imports them.
The browser check covers desktop/mobile, authentication, typed forms, local
validation, no autosave, staged CAS Save, explicit Apply, conflicts, shared
history read/delete/paging/cursor reset, backup controls, and keyboard navigation.

Set `MS_SCREENSHOT_DIR` to an **outside-repository** directory to capture the
rendered desktop/mobile pages. Screenshots are not checked into Git.

For a real host check, use a separately initialized disposable station database
with radio backend **None**, then set `MS_INTEGRATION_URL` and `MS_TEST_TOKEN`.
The browser runner does not intercept its WebSocket in this mode:

```powershell
$env:MS_INTEGRATION_URL = 'http://127.0.0.1:19100/'
$env:MS_TEST_TOKEN = '<disposable-host-test-credential>'
npm run test:browser
```

This mode reads the actual host's forms, health, saved document, and history.
Do not point test runs at hardware or a production operator dataset.

`npm run test:host` exercises real typed stage/CAS Save, stale-base rejection,
saved/boot/active separation, and metadata Apply, then restores the original
document through a new saved/applied revision. It refuses non-loopback hosts
and non-`None` backends. It changes only an isolated disposable test database.
Set `MS_ALLOW_DISPOSABLE_INIT=1` only when intentionally initializing a new
disposable test store from the explicit synthetic fixture.

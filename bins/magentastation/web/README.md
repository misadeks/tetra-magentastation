# Device-hosted codeplug and status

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

## Codeplug editing

The editor opens **saved**, not active, programming. Structured forms edit a
local draft with immutable object IDs, explicit ordering, and reference checks.
The logical document is version **2**, independently of WebSocket version 1.
SDR backend, selector, rates, channels, antennas, gains and correction belong to
host TOML and cannot be changed through this document or its migration APIs.
Hardware observations are read-only; selectors are reported only as configured
or not configured, never as selector strings.
Talkgroups is the default section. Its independently scrollable, searchable
folder navigator supports large codeplugs without expanding a tree. Folder
search and talkgroup search are separate; filtering never changes membership
or silently changes the open folder. Enter opens a folder search result,
Up/Down navigates results, Escape clears the filter, and Ctrl/Cmd+K focuses
folder search. Browse all provides a larger folder picker.

Edit talkgroup names and GSSIs in place. Add existing moves canonical groups
into the current folder without copying identities or breaking references.
Selection actions, drag-and-drop, and Up/Down reorder controls support moves;
removing to Unfiled keeps the group. Deleting a folder explicitly keeps its
members in Unfiled. Deleting a canonical talkgroup refuses dangling
scanlist/startup references. Undo restores local edits. Properties and the
other codeplug/radio sections remain available on demand.
The single Codeplug section hierarchy is in the left sidebar, with an
accessible side drawer on smaller screens. Folder results and talkgroup rows
have independently bounded scrolling; a long codeplug does not expand either
pane beyond its work area.
Startup affiliation defaults are separate from remembered operator intent and
actual radio affiliations.

Each network has its own duplex override map (indices 0–7, spacing in Hz).
Unlisted indices retain the standard band defaults. Editing a network does not
change another network's table; there is no editable global duplex table.

Startup policy chooses a programmed HOME or the last valid desired setting
with an explicit fallback. Folder-only HOME chooses the first matching group
by radio order; scanlist-only HOME chooses its first member. An explicit group
must match selected scopes. HOME seeds a desired group and a selected home
scanlist enables its members; this is not confirmed network attachment.
LAST restores valid remembered desired intent, not calls, PTT or queued
transmissions. Actual fallback warnings come from host initialization, not
from guessing what a future boot will do. Future cold-start policy does not
replace the current same-host selection merely because it was written.

**Write to station** is one explicit operator command. It validates/stages the
complete draft, commits with the original full `RevisionToken` as a CAS
precondition, and applies the exact acknowledged saved revision. Ordinary
metadata edits need no confirmation wizard. A required engine start/restart
gets one warning before commit; the browser never forces active-call
disruption. Save and Apply remain separate backend operations and outcomes.
Only the server's live initialization evidence establishes active state;
network registration is separate.

If Save succeeds but Apply is refused, the UI reports **saved, not active**.
A retry with no local edits applies that pinned acknowledged revision, even if
another frontend has since saved something newer; it does not create another
revision or silently retarget. A timeout is uncertain, not failure-shaped
rollback: refresh authoritative state before retrying. No write is replayed
automatically. Saved, editing, boot-selected, active, and applying revisions
remain available in the state disclosure and Status workspace.

The File menu provides explicit read/open/export and an advanced
**Save revision only (no Apply)** operation. File export never activates radio
settings. Import replaces only the local draft until Write.
Native JSON is v2. Old full v1 JSON and old portable v1 JSON use explicit
server migration formats (`station_v1_json` and `codeplug_v1_json`), never
silent client conversion. Portable imports preserve local subscriber edits.
Migration warnings are displayed; extracted old hardware is not installed.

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
snapshots, not database backups. Database backups include shared user data.
Restoring one rolls that data back, invalidates old cursors, and requires
separate engine start. Protect exported files and backups appropriately.
Deletion is not secure erasure of flash or old backups.
Host TOML, hardware setup, credentials and certificates need separate
administrator-protected backups; restoring the database does not restore them.

Host listener/authentication/logging/database-location settings remain
administrator-managed TOML, outside radio revisions. The recovery controls use
actual host operations; no empty replacement store is created automatically.
An unavailable database cannot prove a first installation. The browser does not
offer initialization, factory reset, guessed defaults or writable-directory
creation for that state. Preserve the DB, journals, backups and external binding;
use verified local provisioning/recovery coordinated with the deployed image.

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
validation, no autosave, one revision-safe Write, pinned Apply retries, conflicts,
network-scoped duplex, HOME/LAST policy, explicit v1 migration, shared
history read/delete/paging/cursor reset, backup/recovery safety and keyboard
navigation. It also checks real independent pane wheel scrolling at 1014×985
with an actual 200-folder fixture and that contacts expose no raw order field.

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
`MS_OVERLAY_ASSETS=1` substitutes only the candidate's same-origin static
assets while keeping the real WebSocket/backend untouched.
`MS_TEST_WRITES=1` additionally exercises a network-label write and restoration,
only after verifying the host reports backend None. Never use these flags on
the user's interactive sandbox; it may contain unsaved work.

`npm run test:host` exercises real typed stage/CAS Save, stale-base rejection,
saved/boot/active separation, and metadata Apply, then restores the original
document through a new saved/applied revision. It refuses non-loopback hosts
and non-`None` backends. It changes only an isolated disposable test database.
Set `MS_ALLOW_DISPOSABLE_INIT=1` only when intentionally initializing a new
disposable test store from the explicit synthetic fixture.

# Browser codeplug editor and station status

Open the station's configured web address and enter its management credential.
The browser can edit programming and contacts, read messages and calls, and
manage backups. It does not take radio control from the native app, or provide
voice, PTT, or message transmission.

The credential stays in page memory, never in URLs, browser storage, or
downloads. Reloading requires sign-in again. Set up certificate trust in the
browser or operating system; this page cannot bypass certificate errors.

## Radio programming

The editor opens **saved programming**, which may differ from the running
radio. Edits stay in a local draft until you choose **Write to station**.
Station pages and codeplug sections share the sidebar. Programming **Undo**
and **Write to station** stay in the header; Contacts keeps its separate Save.
The station checks the draft, saves a new version, then applies that exact
version. Changes that need a radio restart get a warning first. An active call
can prevent Apply; the browser never forces a call to end.

**Saved, not active** means the save worked but Apply did not. With no further
edits, Write retries that saved version, not another app's newer version.
Status shows saved, boot-selected, active, and applying versions separately.
Radio readiness does not mean the network has accepted registration.

Talkgroups opens first. Choose a folder, then edit names and GSSIs in place.
**Add existing** moves a group without copying it. Moving or renaming keeps
scanlist references intact. Removing a group from a folder puts it in Unfiled;
deleting a folder keeps its groups. **Undo** restores local edits.
Drag the grip to another folder or Unfiled, onto a row to insert before it,
or into the list's remaining space to move to the end. On touch screens use
the selection Move and Move up/down actions instead.
Folder search and group search are separate. Enter opens a folder result,
Up/Down moves through results, Escape clears the search, and Ctrl/Cmd+K focuses
folder search. Smaller screens use **Sections** instead of the sidebar.

Other sections cover networks, frequency searches, scanlists, gateways,
subscriber identity, and startup choices. Duplex overrides belong to each
network; missing indices use the standard band defaults.
Startup can use programmed HOME or the last valid remembered choice with a
fallback. HOME chooses a group from its folder or scanlist and requests group
attachment. A home scanlist requests all its members. Network acceptance is
separate. LAST never restores calls, PTT, queued transmissions, or registration.

Hardware and safety limits belong to host TOML, not the codeplug. Hardware
details are read-only; the device selector itself is never shown.

The File menu can open a settings file, export the draft, reload saved
programming, or **Save revision only (no Apply)**. Imports change the draft
only. Portable files keep local subscriber edits; full station files replace
them. Native JSON uses schema version 2. Old version 1 files use server
migration, with warnings; old hardware settings are never installed.

Another app's changes cannot silently overwrite your draft, or vice versa.
After a conflict, export your draft before reloading saved programming.
Disconnects keep drafts in page memory, but reloading the page loses them.
An unconfirmed write is not automatically repeated; refresh to check what
was actually saved.

## Contacts, history, and maintenance

**Contacts** is one shared address book, separate from codeplug versions.
**Save contact** and **Delete contact** change it immediately, without radio
Write or Apply. Each edit checks the contact's original version. Conflicts and
reconnects keep unsaved edits; restored station data cannot accept an old edit
without an explicit reload.

Contact search covers loaded pages only; **Load more contacts** extends it.
External numbers use a gateway from the active radio setup, or the boot-selected
setup while the radio is off. Removing a gateway leaves its contacts visible
as unavailable; it does not delete or redirect them, or block radio programming.
Contacts extracted from an old file wait under **Contacts from files**.
**Add new contacts** creates rows only; it never overwrites an existing contact.
Failures are shown per row. An uncertain result can be checked without repeating
the save.

Messages and call history come from the station. Read flags and deletion are
shared with other apps. Load further pages as needed; explicitly reset the view
if its saved position expires or the database is restored. Unknown outgoing
delivery stays unknown. Raw SDS bytes are not guessed to be text.

Settings exports do not include the address book or history and are not
database backups. Database backups include settings, contacts, messages, calls,
and preferences. Restore rolls that data back and leaves the radio stopped.
Back up host TOML, hardware setup, credentials, and certificates separately.
Keep exports and backups private. Deletion does not erase old backups.

Under **Maintenance → Database recovery**, keep existing files before trying
recovery. An unavailable database does not prove a new installation.
For a verified new station, open **New station setup**, choose full station
version 2 JSON in **New station JSON**, then select **Create new station store**
and confirm **Create new store**. The host must already have hardware and
safety limits configured. This action cannot replace existing files and does
not start the radio. Contacts are added separately after setup. It is not a
factory reset or a repair for lost data. This browser never creates host
directories or changes filesystem settings.

## Development

These are static assets embedded by the host. The device needs no Node.js,
CDN, frontend framework, or build step. Assets include `/contacts.js` alongside
`/app.js`, `/api.js`, `/model.js`, `/styles.css`, and `/magentastation.svg`.
Requests use the same-origin `/ms` WebSocket with subprotocol
`magentastation-host-v1`. The logical document version is separate from the
WebSocket version.

Node.js and Playwright are needed only for development checks:

```powershell
npm ci
npx playwright install chromium
npm test
npm run test:browser
```

`tests/station-fixture.js` is synthetic; production code never imports it.
Checks cover desktop/mobile editing, revision conflicts, Apply retries, restart
cancellation, network duplex, HOME/LAST, shared contacts, imports, history,
backups, setup guards, and independent scrolling with 200 folders.
Set `MS_SCREENSHOT_DIR` to a directory outside the repository for screenshots.

For real-host checks, use a separate disposable database with backend **None**.
Never use an operator's interactive session or dataset:

```powershell
$env:MS_INTEGRATION_URL = 'http://127.0.0.1:19100/'
$env:MS_TEST_TOKEN = '<disposable-host-test-credential>'
npm run test:browser
npm run test:host
```

The browser check uses the real WebSocket in this mode. `MS_OVERLAY_ASSETS=1`
serves candidate static assets over the same origin. `MS_TEST_WRITES=1` also
changes and restores a network label after checking backend None.
The host check saves/applies settings in the disposable database, tests stale
edits, then restores the original settings as a new version.
Use `MS_ALLOW_DISPOSABLE_INIT=1` only to deliberately create a new test store
from the synthetic fixture.

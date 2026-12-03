import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, mkdir } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { fixtureDocument, fixtureHealth, fixtureStatus, fixtureOperator, fixtureMessages, fixtureCalls, token } from "./station-fixture.js";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const screenshots = process.env.MS_SCREENSHOT_DIR;
const realUrl = process.env.MS_INTEGRATION_URL;
const realCredential = process.env.MS_TEST_TOKEN;
const assets = new Map([
  ["/", ["index.html", "text/html"]], ["/styles.css", ["styles.css", "text/css"]],
  ["/app.js", ["app.js", "text/javascript"]], ["/api.js", ["api.js", "text/javascript"]],
  ["/model.js", ["model.js", "text/javascript"]],
  ["/magentastation.svg", [join("..", "..", "..", "contrib", "logo", "magentastation.svg"), "image/svg+xml"]],
]);
const server = createServer(async (request, response) => {
  const asset = assets.get(request.url);
  if (!asset) { response.writeHead(404).end(); return; }
  try {
    response.writeHead(200, { "Content-Type": asset[1] });
    response.end(await readFile(join(root, asset[0])));
  } catch {
    response.writeHead(500).end("Test fixture asset could not be read");
  }
});
let browser;
try {
  if (!realUrl) await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const baseUrl = realUrl || `http://127.0.0.1:${server.address().port}/`;
  if (realUrl && !realCredential) throw new Error("MS_TEST_TOKEN is required for real offline-host integration.");
  if (screenshots) await mkdir(screenshots, { recursive: true });
  browser = await chromium.launch({ headless: true });
  const summaries = [];
  for (const [name, viewport] of [["desktop", { width: 1440, height: 1000 }], ["mobile", { width: 390, height: 844 }]]) {
    const context = await browser.newContext({ viewport, reducedMotion: "reduce" });
    const page = await context.newPage();
    const pageErrors = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    const fixture = {
      requests: [], saved: fixtureDocument(), revision: token(1), staged: null, active: null, conflict: false, socket: null,
      messages: fixtureMessages(), calls: fixtureCalls(), expiredCursor: false, backups: [],
    };
    fixture.active = { revision: token(1), engine_loaded_revision: token(1), engine_fingerprint: "test-fingerprint", engine_generation: 1, initialized_ms: 10 };
    if (!realUrl) await page.routeWebSocket("**/ms", (socket) => {
      fixture.socket = socket;
      socket.onMessage((raw) => {
        const request = JSON.parse(raw);
        fixture.requests.push(request);
        const send = (value) => socket.send(JSON.stringify(value));
        if (request.type === "hello") {
          if (request.token !== "fixture-only-credential") { send({ type: "error", code: "unauthorized", message: "Synthetic rejected credential" }); return; }
          send({ type: "welcome", version: 1, session: `fixture-${name}`, host_lifetime: "TEST_FIXTURE_NOT_RADIO", roles: ["management"], capabilities: {}, max_message_bytes: 1048576, heartbeat_seconds: 5, timeout_seconds: 15 });
          const status = fixtureStatus(); status.engine.active = fixture.active;
          send({ type: "snapshot", sequence: 0, status, health: fixtureHealth() }); return;
        }
        let result;
        const error = (code, message, details) => send({ type: "response", id: request.id, error: { code, message, details } });
        switch (request.op) {
          case "host.status": result = fixtureStatus(); result.engine.active = fixture.active; break;
          case "host.health": result = fixtureHealth(); break;
          case "operator.read": result = fixtureOperator(); break;
          case "config.read": result = { revision: fixture.revision, document: fixture.saved, boot_selected: token(1), active: fixture.active, applying: null, last_good: token(1) }; break;
          case "config.validate": result = { valid: true, errors: [], warnings: [], engine_fingerprint: "test-fingerprint", restart_required: false }; break;
          case "config.stage":
            if (fixture.conflict) { error("conflict", "Another test editor saved."); return; }
            fixture.staged = structuredClone(request.args.document);
            result = { stage_id: "fixture-stage", base_revision: request.args.base_revision, validation: { valid: true, errors: [], warnings: [], engine_fingerprint: "test-fingerprint", restart_required: false }, diff: { changed_paths: ["codeplug.networks[0].name"] }, restart_required: false }; break;
          case "config.commit":
            fixture.saved = structuredClone(fixture.staged); fixture.revision = token(2);
            result = { revision: fixture.revision, document: fixture.saved }; break;
          case "config.apply":
            fixture.active = { ...fixture.active, revision: request.args.revision };
            result = { revision: request.args.revision, operation_id: "test-apply", state: "active" }; break;
          case "history.page": {
            const rows = request.args.entity === "message" ? fixture.messages : fixture.calls;
            const start = request.args.after ? rows.findIndex((row) => row.id === request.args.after.id) + 1 : 0;
            const records = rows.slice(start, start + 1);
            result = {
              records,
              boundary: { store_id: "test-store", recovery_epoch: "test-epoch", entity: request.args.entity, max_sequence: 3, journal_high_water: 3 },
              next: start + 1 < rows.length ? { sequence: records[0].sequence, id: records[0].id } : null,
            }; break;
          }
          case "history.changes":
            if (fixture.expiredCursor) { error("resync_required", "Synthetic expired cursor"); return; }
            result = { entries: [], next: request.args.cursor, has_more: false, lower_cursor: request.args.cursor, head_cursor: request.args.cursor }; break;
          case "history.read": {
            const row = fixture.messages.find((row) => row.id === request.args.id);
            if (request.args.expected_version !== row.version) { error("conflict", "Version changed"); return; }
            row.is_read = request.args.is_read; row.version++; result = row; break;
          }
          case "history.delete": {
            const rows = request.args.entity === "message" ? fixture.messages : fixture.calls;
            const row = rows.find((row) => row.id === request.args.id);
            if (request.args.expected_version !== row.version) { error("conflict", "Version changed"); return; }
            row.deleted = true; row.body = null; row.version++; result = row; break;
          }
          case "maintenance.export": result = { format: request.args.format, document: fixture.saved, revision: fixture.revision }; break;
          case "maintenance.backup":
            fixture.backups.push({ id: "test-backup", bytes: 102400 }); result = fixture.backups[0]; break;
          case "maintenance.list_backups": result = { backups: fixture.backups }; break;
          default: error("unsupported", `No synthetic test handler for ${request.op}`); return;
        }
        send({ type: "response", id: request.id, result });
      });
    });
    await page.goto(baseUrl);
    await page.getByRole("heading", { name: "Connect to this station" }).waitFor();
    assert.equal(await page.getByRole("textbox").count(), 1);
    assert.equal(await page.locator("#credential").getAttribute("type"), "password");
    if (!realUrl && name === "desktop") {
      await page.getByLabel("Management credential", { exact: true }).fill("wrong-fixture-credential");
      await page.getByRole("button", { name: "Unlock station", exact: true }).click();
      await page.locator("#auth-error").waitFor({ state: "visible" });
      assert.match(await page.locator("#auth-error").textContent(), /Authentication failed/);
    }
    await page.getByLabel("Management credential", { exact: true }).fill(realCredential || "fixture-only-credential");
    await page.getByRole("button", { name: "Unlock station", exact: true }).click();
    await page.getByRole("heading", { name: "Programming", exact: true }).waitFor();
    await page.locator('#content[aria-busy="false"]').waitFor();
    assert.equal(await page.locator("#credential").inputValue(), "");
    assert.deepEqual(await page.evaluate(() => ({ local: Object.keys(localStorage), session: Object.keys(sessionStorage) })), { local: [], session: [] });
    await page.getByLabel("Network name", { exact: true }).waitFor();
    const selectDomain = async (label) => {
      if (name === "mobile") await page.getByLabel("Programming section", { exact: true }).selectOption({ label });
      else await page.getByRole("button", { name: label, exact: true }).click();
    };
    if (!realUrl && name === "desktop") {
      const before = fixture.requests.length;
      await page.getByLabel("Network name", { exact: true }).fill("Renamed test network");
      assert.equal(fixture.requests.length, before, "typing must not autosave or stage");
      assert.equal(fixture.saved.codeplug.networks[0].name, "Test network");
      await page.getByLabel("MCC", { exact: true }).fill("1024");
      assert.equal(await page.getByRole("button", { name: "Validate & review", exact: true }).first().isEnabled(), false);
      await selectDomain("Talkgroups");
      await selectDomain("Networks & home");
      assert.equal(await page.getByLabel("MCC", { exact: true }).inputValue(), "1024", "invalid draft input must survive navigation");
      await page.getByLabel("MCC", { exact: true }).fill("901");
      await page.getByRole("button", { name: "Validate & review", exact: true }).first().click();
      await page.getByRole("heading", { name: "Review before saving", exact: true }).waitFor();
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, 0);
      await page.getByRole("button", { name: "Save validated revision", exact: true }).click();
      await page.getByText("Saved durably.", { exact: false }).waitFor();
      assert.equal(fixture.saved.codeplug.networks[0].name, "Renamed test network");
      assert.deepEqual(fixture.saved.subscriber, fixtureDocument().subscriber, "codeplug editing must preserve local subscriber programming");
      assert.deepEqual(fixture.requests.find((r) => r.op === "config.commit").args.expected_revision, token(1));
      assert.equal(fixture.requests.filter((r) => r.op === "config.apply").length, 0, "save must not apply");
      await page.getByRole("button", { name: "Apply saved revision", exact: true }).click();
      await page.getByRole("button", { name: "Apply saved revision", exact: true }).last().click();
      await page.getByText("The station reports this revision active.", { exact: false }).waitFor();
      assert.deepEqual(fixture.requests.find((r) => r.op === "config.apply").args, { revision: token(2), allow_disruption: false });
      await selectDomain("Folders");
      await page.getByRole("button", { name: "Remove Test folder", exact: true }).click();
      await page.getByText("Cannot remove Test folder", { exact: false }).waitFor();
      await page.getByRole("button", { name: "Add folder", exact: true }).click();
      await page.getByLabel("Name", { exact: true }).fill("Spare");
      await page.getByRole("button", { name: "Duplicate", exact: true }).click();
      assert.equal(await page.getByLabel("Name", { exact: true }).inputValue(), "Spare copy");
      await page.getByLabel("Name", { exact: true }).fill("");
      await page.getByRole("button", { name: "Spare", exact: true }).click();
      await page.getByRole("button", { name: "Remove Spare", exact: true }).click();
      await page.getByRole("button", { name: "Remove from draft", exact: true }).click();
      await page.getByRole("button", { name: "Spare copy", exact: true }).click();
      assert.equal(await page.getByLabel("Name", { exact: true }).inputValue(), "", "invalid raw fields must follow stable ID after another row is removed");
      await page.getByLabel("Name", { exact: true }).fill("Spare copy");
      await page.getByLabel("Find folder", { exact: true }).fill("copy");
      assert.equal(await page.locator(".records-table tbody tr").count(), 1);
      await page.getByLabel("Find folder", { exact: true }).fill("");
      await page.getByRole("button", { name: "Test folder", exact: true }).focus();
      await page.keyboard.press("ArrowDown");
      assert.equal(await page.getByLabel("Name", { exact: true }).inputValue(), "Spare copy");
      await selectDomain("Networks & home");
      await page.getByLabel("Network name", { exact: true }).fill("Preserved after conflict");
      fixture.conflict = true;
      await page.getByRole("button", { name: "Validate & review", exact: true }).first().click();
      await page.getByText("Conflict: another editor saved a new revision.", { exact: false }).waitFor();
      assert.equal(await page.getByLabel("Network name", { exact: true }).inputValue(), "Preserved after conflict");
      assert.equal(await page.getByRole("button", { name: "Validate & review", exact: true }).first().isEnabled(), false);
      fixture.conflict = false;
    }
    const domainButtons = ["Frequencies", "Folders", "Talkgroups", "Scanlists", "Contacts", "Gateways", "Startup policy", "Subscriber", "Radio hardware", "Advanced", "Networks & home"];
    for (const domain of domainButtons) {
      await selectDomain(domain);
      await page.getByRole("heading", { name: domain, exact: true }).waitFor();
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, `${name}/${domain} page-wide overflow`);
    }
    if (screenshots) await page.screenshot({ path: join(screenshots, `${realUrl ? "offline-host" : "fixture"}-${name}-programming.png`), fullPage: true });
    await page.getByRole("link", { name: "Status & health", exact: true }).click();
    if (screenshots) await page.screenshot({ path: join(screenshots, `${realUrl ? "offline-host" : "fixture"}-${name}-overview.png`), fullPage: true });
    await page.getByRole("link", { name: "Messages & calls", exact: true }).click();
    await page.getByRole("heading", { name: "Messages & calls", exact: true }).waitFor();
    await page.getByRole("button", { name: "Refresh history", exact: true }).click();
    if (!realUrl) {
      await page.getByRole("heading", { name: "Incoming SDS", exact: true }).waitFor();
      await page.getByRole("button", { name: "Mark read", exact: true }).click();
      await page.getByRole("button", { name: "Mark unread", exact: true }).waitFor();
      assert.equal(fixture.messages[0].is_read, true);
      assert.equal(fixture.requests.find((r) => r.op === "history.read").args.expected_version, 1);
      await page.getByRole("button", { name: "Load next page", exact: true }).click();
      await page.getByText("Unknown outcome · no automatic resend", { exact: true }).waitFor();
      assert.equal(await page.getByText("Wall time unknown", { exact: false }).count(), 2);
      const lastPage = fixture.requests.filter((r) => r.op === "history.page").at(-1);
      assert.ok(lastPage.args.boundary);
      assert.deepEqual(lastPage.args.after, { sequence: 1, id: "fixture-incoming" });
      fixture.expiredCursor = true;
      await page.getByRole("button", { name: "Check durable updates", exact: true }).click();
      await page.getByRole("button", { name: "Reset history view", exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: "Mark unread", exact: true }).first().isEnabled(), false);
      await page.getByRole("button", { name: "Reset history view", exact: true }).click();
      await page.getByRole("button", { name: "Mark unread", exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: "Mark unread", exact: true }).isEnabled(), true);
      fixture.expiredCursor = false;
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await page.getByRole("button", { name: "Delete shared record", exact: true }).click();
      await page.getByText("Deleted from shared station history.", { exact: true }).waitFor();
      assert.equal(fixture.messages[0].deleted, true);
      await page.getByRole("button", { name: "Calls", exact: true }).click();
      await page.getByText("Interrupted · end uncertain", { exact: true }).waitFor();
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, `${name}/history page-wide overflow`);
    }
    await page.getByRole("link", { name: "Maintenance", exact: true }).click();
    await page.getByRole("heading", { name: "Maintenance", exact: true }).waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth), false, `${name}/Maintenance page-wide overflow`);
    if (!realUrl) {
      await page.getByRole("button", { name: "Create device backup", exact: true }).click();
      await page.getByRole("button", { name: "Restore this backup", exact: true }).waitFor();
      assert.equal(fixture.backups.length, 1);
    }
    if (screenshots) await page.screenshot({ path: join(screenshots, `${realUrl ? "offline-host" : "fixture"}-${name}-maintenance.png`), fullPage: true });
    await page.keyboard.press("Tab");
    assert.ok(await page.evaluate(() => document.activeElement !== document.body), "keyboard focus must reach a control");
    if (!realUrl) assert.equal(fixture.requests.some((r) => r.roles?.includes("controller")), false);
    assert.deepEqual(pageErrors, [], `${name} browser runtime errors`);
    summaries.push(`${name}: authentication, typed domains, responsive layout, navigation, keyboard, ${realUrl ? "real offline reads" : "fixture lifecycle"}`);
    await context.close();
  }
  console.log(summaries.join("\n"));
  if (screenshots) console.log(`Screenshots saved outside source: ${screenshots}`);
} finally {
  if (browser) await browser.close();
  if (server.listening) await new Promise((resolve) => server.close(resolve));
}

import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, mkdir } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { fixtureDocument, token, installStationFixture } from "./station-fixture.js";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const screenshots = process.env.MS_SCREENSHOT_DIR;
const realUrl = process.env.MS_INTEGRATION_URL;
const realCredential = process.env.MS_TEST_TOKEN;
const insecureOrigin = !realUrl && process.env.MS_TEST_INSECURE_HTTP === "1";
const assets = new Map([
  ["/", ["index.html", "text/html"]], ["/styles.css", ["styles.css", "text/css"]],
  ["/app.js", ["app.js", "text/javascript"]], ["/api.js", ["api.js", "text/javascript"]],
  ["/model.js", ["model.js", "text/javascript"]],
  ["/contacts.js", ["contacts.js", "text/javascript"]],
  ["/magentastation.svg", [join("..", "..", "..", "contrib", "logo", "magentastation.svg"), "image/svg+xml"]],
]);
const server = createServer(async (request, response) => {
  const asset = assets.get(request.url);
  if (!asset) { response.writeHead(404).end(); return; }
  try { response.writeHead(200, { "Content-Type": asset[1] }); response.end(await readFile(join(root, asset[0]))); }
  catch { response.writeHead(500).end("Test fixture asset could not be read"); }
});
let browser;
try {
  if (!realUrl) await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  if (realUrl && !realCredential) throw new Error("MS_TEST_TOKEN is required for a real isolated offline host.");
  if (realUrl && !["127.0.0.1", "localhost", "[::1]"].includes(new URL(realUrl).hostname)) throw new Error("Offline browser integration only permits loopback.");
  if (screenshots) await mkdir(screenshots, { recursive: true });
  browser = await chromium.launch({
    headless: true,
    ...(insecureOrigin ? { args: ["--host-resolver-rules=MAP station-http.test 127.0.0.1", "--no-proxy-server"] } : {}),
  });
  const baseUrl = realUrl || `http://${insecureOrigin ? "station-http.test" : "127.0.0.1"}:${server.address().port}/`;
  for (const [name, viewport] of [["desktop", { width: 1440, height: 1000 }], ["mobile", { width: 390, height: 844 }]]) {
    const context = await browser.newContext({ viewport, reducedMotion: "reduce" });
    const page = await context.newPage();
    const errors = [];
    const received = [];
    const sentOps = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("websocket", (socket) => {
      socket.on("framereceived", ({ payload }) => {
        if (typeof payload === "string" && payload.startsWith("{")) received.push(JSON.parse(payload));
      });
      socket.on("framesent", ({ payload }) => {
        if (typeof payload === "string" && payload.startsWith("{")) {
          const op = JSON.parse(payload).op;
          if (op) sentOps.push(op);
        }
      });
    });
    const fixture = realUrl ? null : await installStationFixture(page, name);
    if (realUrl && process.env.MS_OVERLAY_ASSETS === "1") {
      await page.route("**/*", async (route) => {
        const url = new URL(route.request().url());
        const asset = url.origin === new URL(realUrl).origin ? assets.get(url.pathname) : null;
        if (!asset) { await route.continue(); return; }
        await route.fulfill({ status: 200, contentType: asset[1], body: await readFile(join(root, asset[0])) });
      });
    }
    const capture = async (label) => {
      if (name === "desktop" && await page.locator(".organize-shell").isVisible()) {
        const height = await page.evaluate(() => ({
          document: document.documentElement.scrollHeight,
          content: Math.ceil(document.querySelector("main").getBoundingClientRect().bottom + scrollY),
          viewport: innerHeight,
        }));
        assert.ok(height.document <= Math.max(height.content, height.viewport) + 2, `Folder rows escaped their scroll pane: ${JSON.stringify(height)}`);
      }
      if (screenshots) {
        await page.evaluate(() => window.scrollTo(0, 0));
        const drawer = await page.locator("#section-drawer").evaluate((dialog) => dialog.open);
        await page.screenshot({ path: join(screenshots, `${realUrl ? "offline-host" : "fixture"}-${name}-${label}.png`), fullPage: !drawer });
      }
    };
    const login = async (credential = realCredential || "fixture-only-credential") => {
      await page.getByLabel("Management credential", { exact: true }).fill(credential);
      await page.getByRole("button", { name: "Unlock station", exact: true }).click();
    };
    const navigate = async (label) => {
      if (await page.locator("#section-toggle").isVisible() && !await page.locator("#section-drawer").evaluate((drawer) => drawer.open)) {
        await page.getByRole("button", { name: "Sections", exact: true }).click();
      }
      await page.locator("#section-menu").getByRole("link", { name: label, exact: true }).click();
    };
    const domain = async (label) => {
      await navigate(label);
      await page.getByRole("heading", { name: label, exact: true, level: 1 }).waitFor();
    };
    const write = () => page.getByRole("button", { name: "Write to station", exact: true });
    const firstName = () => page.locator(".talkgroup-row input[data-path$='.name']").first();
    const chooseWork = async () => {
      await page.getByLabel("Find folders", { exact: true }).fill("Test folder");
      await page.getByLabel("Find folders", { exact: true }).press("Enter");
      await page.getByRole("heading", { name: "Test folder", exact: true }).waitFor();
      await page.getByLabel("Find folders", { exact: true }).press("Escape");
    };
    await page.goto(baseUrl);
    if (insecureOrigin) {
      assert.deepEqual(await page.evaluate(() => [isSecureContext, typeof crypto.randomUUID, typeof crypto.getRandomValues]),
        [false, "undefined", "function"]);
    }
    await page.getByRole("heading", { name: "Unlock station", exact: true }).waitFor();
    assert.equal(await page.locator(".topbar").isVisible(), false, "locked screens must not show editor chrome");
    assert.equal(await page.getByRole("navigation").count(), 0);
    assert.equal(await page.locator("#auth-address").textContent(), new URL(baseUrl).host);
    assert.equal(await page.locator("#auth-transport").isVisible(), new URL(baseUrl).protocol === "http:");
    assert.equal(await page.locator("#auth-tls-help").isVisible(), false);
    assert.equal(await page.locator(".setup-help").evaluate((help) => help.open), false);
    const loginBounds = await page.locator("#auth").boundingBox();
    assert.ok(loginBounds.width <= 448 && loginBounds.x >= 0 && loginBounds.y >= 0, JSON.stringify(loginBounds));
    assert.ok(loginBounds.y + loginBounds.height <= viewport.height, `Login should fit the viewport: ${JSON.stringify(loginBounds)}`);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
    await page.getByText("Connection help", { exact: true }).click();
    assert.equal(await page.locator("#auth-tls-help").isVisible(), new URL(baseUrl).protocol === "https:",
      "certificate help belongs only to HTTPS connections");
    await page.getByText("Connection help", { exact: true }).click();
    await capture("authentication");
    if (name === "desktop") {
      await page.setViewportSize({ width: 320, height: 500 });
      await page.getByText("Connection help", { exact: true }).click();
      await page.locator("#connect").scrollIntoViewIfNeeded();
      assert.equal(await page.locator("#connect").evaluate((button) => {
        const bounds = button.getBoundingClientRect();
        return bounds.top >= 0 && bounds.bottom <= innerHeight;
      }), true);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
      await page.getByText("Connection help", { exact: true }).click();
      await page.setViewportSize(viewport);
    }
    if (fixture && name === "desktop") {
      await login("wrong-fixture-credential");
      await page.locator("#auth-error").waitFor({ state: "visible" });
      assert.match(await page.locator("#auth-error").textContent(), /Authentication failed/);
      assert.equal(await page.locator("#credential").getAttribute("aria-invalid"), "true");
      assert.equal(await page.evaluate(() => document.activeElement.id), "credential");
      assert.equal(await page.locator("#credential").inputValue(), "");
      assert.equal(await page.locator("#auth-form").getAttribute("aria-busy"), "false");
      await capture("authentication-error");
    }
    if (fixture) fixture.pauseHello = true;
    await login();
    if (fixture) {
      await page.getByRole("button", { name: "Connecting...", exact: true }).waitFor();
      assert.equal(await page.locator("#connect").isEnabled(), false);
      assert.equal(await page.locator("#credential").isEnabled(), false);
      assert.equal(await page.locator("#credential").inputValue(), "");
      assert.equal(await page.locator("#auth-form").getAttribute("aria-busy"), "true");
      assert.equal(await page.locator("#auth-error").isVisible(), false);
      assert.equal(await page.locator(".topbar").isVisible(), false);
      fixture.pauseHello = false;
      fixture.resumeHello();
    }
    await page.getByRole("heading", { name: "Talkgroups", exact: true }).waitFor();
    await page.locator('#content[aria-busy="false"]').waitFor();
    await page.locator(".organize-shell").waitFor();
    if (fixture) await firstName().waitFor();
    assert.equal(await page.locator("#credential").inputValue(), "");
    assert.deepEqual(await page.evaluate(() => [Object.keys(localStorage), Object.keys(sessionStorage)]), [[], []]);
    if (name === "mobile") {
      await page.getByRole("button", { name: "Sections", exact: true }).click();
      await page.getByRole("dialog", { name: "Navigation", exact: true }).waitFor();
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => document.querySelector("#section-toggle").getAttribute("aria-expanded") === "false" && document.activeElement.id === "section-toggle");
      assert.equal(await page.locator("#section-drawer").evaluate((drawer) => drawer.open), false);
      assert.equal(await page.locator("#section-toggle").getAttribute("aria-expanded"), "false");
      assert.equal(await page.evaluate(() => document.activeElement.id), "section-toggle");
    }
    await capture("talkgroups-initial");
    if (screenshots) {
      if (await page.locator("#section-toggle").isVisible()) await page.getByRole("button", { name: "Sections", exact: true }).click();
      await capture("sections");
      if (await page.locator("#section-drawer").evaluate((drawer) => drawer.open)) await page.getByRole("button", { name: "Close", exact: true }).click();
    }

    if (fixture) {
      assert.equal(await page.locator(".folder-result").count(), 200);
      assert.equal(await page.locator(".module-menu").count(), 0, "section navigation must not be a top dropdown");
      assert.equal(await page.locator(".topbar #main-nav").count(), 0);
      assert.equal(await page.locator(".topbar [data-write]").isVisible(), true);
      assert.equal(await page.locator(".topbar [data-undo]").isVisible(), true);
      assert.equal(await page.locator("#content [data-write], #content [data-undo]").count(), 0);
      if (name === "mobile") {
        assert.equal(await page.locator("[data-draft-state]").isVisible(), true);
        const row = await firstName().boundingBox();
        assert.ok(row.y < viewport.height - 180, `First editable row starts too low: ${row.y}`);
        const hit = await page.locator(".talkgroup-select").first().boundingBox();
        assert.ok(hit.width >= 44 && hit.height >= 44);
        const folders = await page.locator(".folder-list").evaluate((list) => ({ height: list.clientHeight, scroll: list.scrollHeight }));
        assert.ok(folders.height >= 70 && folders.scroll > folders.height, JSON.stringify(folders));
      }
      if (name === "desktop") {
        const fullEditor = await page.evaluate(() => ({
          shell: document.querySelector(".organize-shell").getBoundingClientRect().toJSON(),
          main: document.querySelector("main").getBoundingClientRect().toJSON(),
          viewport: { width: innerWidth, height: innerHeight },
        }));
        assert.ok(fullEditor.shell.height > 700, `Editor retained a fixed-height ceiling: ${JSON.stringify(fullEditor)}`);
        assert.ok(fullEditor.main.right >= viewport.width - 1, JSON.stringify(fullEditor));
        assert.ok(fullEditor.shell.bottom >= viewport.height - 90, JSON.stringify(fullEditor));
        await page.setViewportSize({ width: 1920, height: 1200 });
        const wide = await page.locator(".organize-shell").boundingBox();
        assert.ok(wide.width > 1600 && wide.height > 1000, JSON.stringify(wide));
        await capture("wide-editor");
        await page.setViewportSize({ width: 720, height: 500 });
        const short = await page.locator("main").evaluate((main) => ({ height: main.clientHeight, scroll: main.scrollHeight }));
        assert.ok(short.scroll > short.height, JSON.stringify(short));
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
        await page.setViewportSize(viewport);
        await page.setViewportSize({ width: 1014, height: 985 });
        const bounds = await page.evaluate(() => {
          const shell = document.querySelector(".organize-shell").getBoundingClientRect();
          const folder = document.querySelector(".folder-nav").getBoundingClientRect();
          const group = document.querySelector(".folder-content").getBoundingClientRect();
          const list = document.querySelector(".folder-list");
          return { shellHeight: shell.height, folderHeight: folder.height, groupHeight: group.height, folderClient: list.clientHeight, folderScroll: list.scrollHeight };
        });
        assert.ok(bounds.folderHeight <= bounds.shellHeight + 1, JSON.stringify(bounds));
        assert.ok(bounds.groupHeight <= bounds.shellHeight + 1, JSON.stringify(bounds));
        assert.ok(bounds.folderClient > 0 && bounds.folderScroll > bounds.folderClient + 100);
        await page.locator(".folder-list").hover();
        const beforeFolderWheel = await page.evaluate(() => scrollY);
        await page.mouse.wheel(0, 620);
        await page.waitForFunction(() => document.querySelector(".folder-list").scrollTop > 0);
        assert.equal(await page.evaluate(() => scrollY), beforeFolderWheel, "folder wheel must scroll the pane, not escape into the page");
        await page.getByRole("button", { name: /^All talkgroups \(/ }).click();
        await page.locator(".members").hover();
        const beforeGroupWheel = await page.evaluate(() => scrollY);
        await page.mouse.wheel(0, 620);
        await page.waitForFunction(() => document.querySelector(".members").scrollTop > 0);
        assert.equal(await page.evaluate(() => scrollY), beforeGroupWheel, "talkgroup wheel must scroll its bounded pane");
        const members = await page.locator(".members").evaluate((list) => ({ client: list.clientHeight, scroll: list.scrollHeight }));
        assert.ok(members.client > 0 && members.scroll > members.client + 100);
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
        console.log(`1014x985 bounded wheel evidence: ${JSON.stringify({ ...bounds, members })}`);
        await capture("intermediate-panes");
        await page.setViewportSize(viewport);
        await chooseWork();
        const beforeDrag = await page.locator(".talkgroup-row").evaluateAll((rows) => rows.map((row) => row.dataset.groupId));
        assert.equal(await page.locator(".drag-handle").last().evaluate((node) => node.draggable), true);
        await page.locator(".drag-handle").last().dragTo(page.locator(".talkgroup-row").first());
        assert.deepEqual(await page.locator(".talkgroup-row").evaluateAll((rows) => rows.map((row) => row.dataset.groupId)),
          [beforeDrag.at(-1), ...beforeDrag.slice(0, -1)]);
        await page.getByRole("button", { name: "Undo", exact: true }).click();
        assert.deepEqual(await page.locator(".talkgroup-row").evaluateAll((rows) => rows.map((row) => row.dataset.groupId)), beforeDrag);
        await page.locator(".drag-handle").first().dragTo(page.getByRole("button", { name: /^Unfiled \(/ }));
        assert.equal(await page.locator(`[data-group-id='${beforeDrag[0]}']`).count(), 0);
        await page.getByRole("button", { name: "Undo", exact: true }).click();
        assert.deepEqual(await page.locator(".talkgroup-row").evaluateAll((rows) => rows.map((row) => row.dataset.groupId)), beforeDrag);
      }
      const savedBeforeSearch = JSON.stringify(fixture.saved);
      await page.getByLabel("Find folders", { exact: true }).fill("District 019");
      assert.equal(await page.locator(".folder-result").count(), 1);
      assert.equal(await page.locator("#folder-title").textContent(), "Test folder");
      await page.getByRole("button", { name: "Clear filter", exact: true }).click();
      await page.getByLabel("Find folders", { exact: true }).fill("District 019");
      await page.getByLabel("Find folders", { exact: true }).press("Enter");
      assert.match(await page.locator("#folder-title").textContent(), /^District 019/);
      await page.getByLabel("Find folders", { exact: true }).press("Escape");
      assert.equal(await page.locator(".folder-result").count(), 200);
      assert.match(await page.locator("#folder-title").textContent(), /^District 019/);
      assert.equal(JSON.stringify(fixture.saved), savedBeforeSearch, "folder search/navigation must not alter saved programming");
      await chooseWork();
      assert.equal(await page.locator(".talkgroup-row").count(), 3);
      await page.getByLabel("Find talkgroups", { exact: true }).fill("101");
      assert.equal(await page.locator(".talkgroup-row").count(), 1);
      await page.getByLabel("Find talkgroups", { exact: true }).fill("");
      const row = () => page.locator("[data-group-id='group']");
      const alias = () => row().locator("input[data-path$='.name']");
      const gssi = () => row().locator("input[data-path$='.gssi']");
      const requestsBeforeEdit = fixture.requests.length;
      await alias().fill("Dispatch edited");
      assert.equal(fixture.requests.length, requestsBeforeEdit, "inline typing must not autosave or stage");
      await gssi().fill("16777216");
      assert.equal(await write().isEnabled(), false);
      await page.locator(".small-menu summary").filter({ hasText: "File" }).click();
      await page.getByRole("button", { name: "Export local draft", exact: true }).click();
      await page.getByText("Correct invalid fields before exporting", { exact: false }).waitFor();
      await domain("Networks & home");
      assert.equal(await page.getByText("Object identity", { exact: true }).count(), 0);
      await page.getByText("1 field needs attention before Write.", { exact: true }).waitFor();
      await domain("Talkgroups");
      assert.equal(await gssi().inputValue(), "16777216", "invalid draft input must follow stable ID across navigation");
      await gssi().fill("101");

      await page.getByRole("button", { name: "Add talkgroups", exact: true }).click();
      await page.getByLabel("Find existing talkgroups", { exact: true }).fill("District 002 dispatch");
      await page.locator("#editor-dialog").getByRole("checkbox").check();
      await page.getByRole("button", { name: "Move 1 into Test folder", exact: true }).click();
      assert.equal(await page.locator(".talkgroup-row").count(), 4);
      await page.getByRole("checkbox", { name: "Select Dispatch edited", exact: true }).check();
      await page.getByRole("button", { name: "Remove to Unfiled", exact: true }).click();
      assert.equal(await page.locator("#confirmation").evaluate((dialog) => dialog.open), false);
      await page.getByRole("button", { name: /^Unfiled \(/ }).click();
      assert.equal(await alias().inputValue(), "Dispatch edited");
      await page.getByRole("checkbox", { name: "Select Dispatch edited", exact: true }).check();
      await page.getByRole("button", { name: "Move…", exact: true }).click();
      await page.getByLabel("Find destination folder", { exact: true }).fill("Test folder");
      await page.locator("#editor-dialog").getByRole("button", { name: "Test folder", exact: true }).click();
      await chooseWork();
      await page.getByRole("checkbox", { name: "Select Dispatch edited", exact: true }).check();
      await page.getByRole("button", { name: "Move up", exact: true }).click();
      assert.equal(await row().count(), 1);
      if (name === "desktop") await row().locator(".drag-handle")
        .dragTo(page.locator(".folder-result[title='District 003 operations and coordination']"));
      else {
        await page.getByRole("checkbox", { name: "Select Dispatch edited", exact: true }).check();
        await page.getByRole("button", { name: "Move…", exact: true }).click();
        await page.getByLabel("Find destination folder", { exact: true }).fill("District 003");
        await page.locator("#editor-dialog").getByRole("button", { name: "District 003 operations and coordination", exact: true }).click();
      }
      assert.equal(await row().count(), 0);

      await page.getByRole("button", { name: "New folder", exact: true }).click();
      await page.getByLabel("Folder name", { exact: true }).fill("Spare");
      await page.getByRole("button", { name: "Create folder", exact: true }).click();
      await page.getByRole("button", { name: "New talkgroup in this folder", exact: true }).click();
      await page.getByLabel("Talkgroup name", { exact: true }).fill("Spare group");
      await page.getByLabel("GSSI", { exact: true }).fill("500001");
      await page.getByRole("button", { name: "Create talkgroup", exact: true }).click();
      const createdId = await page.locator(".talkgroup-row").getAttribute("data-group-id");
      await page.getByLabel("Folder actions", { exact: true }).click();
      await page.getByRole("button", { name: "Delete folder…", exact: true }).click();
      await page.getByRole("button", { name: "Delete folder, keep talkgroups", exact: true }).click();
      await page.getByRole("heading", { name: "Unfiled", exact: true }).waitFor();
      assert.equal(await page.locator(".talkgroup-row").getAttribute("data-group-id"), createdId);
      assert.equal(await page.locator("#folder-title").textContent(), "Unfiled");
      await page.getByRole("button", { name: "Undo", exact: true }).click();
      await page.getByLabel("Find folders", { exact: true }).fill("Spare");
      await page.getByLabel("Find folders", { exact: true }).press("Enter");
      await page.getByLabel("Find folders", { exact: true }).press("Escape");
      assert.equal(await page.locator(".talkgroup-row").getAttribute("data-group-id"), createdId);
      await domain("Contacts");
      await page.getByRole("button", { name: "Test contact", exact: true }).click();
      await page.getByLabel("Contact type", { exact: true }).selectOption("external");
      await page.getByLabel("Gateway", { exact: true }).selectOption("gateway");
      await page.getByLabel("External number", { exact: true }).fill("1234");
      const radioRequestsBeforeContact = fixture.requests.filter((r) => ["config.stage", "config.commit", "config.apply"].includes(r.op)).length;
      const radioRevisionBeforeContact = structuredClone(fixture.revision);
      await page.getByRole("button", { name: "Save contact", exact: true }).click();
      await page.getByText("Contact saved.", { exact: true }).waitFor();
      assert.equal(fixture.requests.filter((r) => ["config.stage", "config.commit", "config.apply"].includes(r.op)).length, radioRequestsBeforeContact);
      assert.deepEqual(fixture.revision, radioRevisionBeforeContact);
      assert.equal(Object.hasOwn(fixture.contacts.get("contact").contact, "order"), false);
      await page.getByRole("button", { name: "← Back to contacts", exact: true }).click();
      await page.getByRole("button", { name: "Load more contacts", exact: true }).click();
      await page.getByRole("button", { name: "Old gateway contact", exact: true }).waitFor();
      assert.equal(await page.locator(".contacts-page").evaluate((root) => [...root.childNodes].some((node) => node.nodeType === Node.TEXT_NODE && node.textContent.trim() === "null")), false);
      await capture("contacts");
      await page.getByRole("button", { name: "Test contact", exact: true }).click();
      await capture("contact-editor");
      await page.getByLabel("Name", { exact: true }).fill("Local contact draft");
      fixture.contacts.get("contact").contact.name = "Remote contact change";
      fixture.contactVersion += 7;
      fixture.contacts.get("contact").version = fixture.contactVersion;
      fixture.notify("contacts.changed", { scope: fixture.contactScope, id: "contact", version: fixture.contactVersion, deleted: false });
      await page.getByText("This contact or the station data changed.", { exact: false }).waitFor();
      assert.equal(await page.getByLabel("Name", { exact: true }).inputValue(), "Local contact draft");
      assert.equal(await page.getByRole("button", { name: "Save contact", exact: true }).isEnabled(), false);
      await page.getByRole("button", { name: "Reload contact", exact: true }).first().click();
      await page.getByRole("button", { name: "Reload contact", exact: true }).last().click();
      await page.getByRole("heading", { name: "Remote contact change", exact: true }).waitFor();
      await page.getByRole("button", { name: "← Back to contacts", exact: true }).click();
      await page.getByRole("button", { name: "New contact", exact: true }).click();
      assert.equal(await page.evaluate(() => document.activeElement.id), "contact-name");
      await page.getByLabel("Name", { exact: true }).fill("Temporary contact");
      assert.equal(await page.locator("#contact-edit-state").isVisible(), true);
      assert.equal(await page.locator("#contact-edit-state").textContent(), "Unsaved contact");
      await page.getByLabel("Individual ISSI", { exact: true }).fill("100005");
      await page.getByRole("button", { name: "Save contact", exact: true }).click();
      await page.getByText("Contact saved.", { exact: true }).waitFor();
      const newContactId = fixture.requests.filter((r) => r.op === "contacts.save").at(-1).args.contact.id;
      fixture.operator.state.selected_contact = newContactId;
      await page.getByRole("button", { name: "Delete contact", exact: true }).click();
      await page.getByRole("button", { name: "Delete contact", exact: true }).last().click();
      await page.getByText("Contact deleted.", { exact: true }).waitFor();
      assert.equal(fixture.contacts.has(newContactId), false);
      assert.equal(fixture.operator.state.selected_contact, null);
      assert.equal(fixture.requests.filter((r) => ["config.stage", "config.commit", "config.apply"].includes(r.op)).length, radioRequestsBeforeContact);
      await domain("Frequencies");
      await page.getByLabel("Acquisition source", { exact: true }).selectOption("range");
      await page.getByLabel("First carrier", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Undo", exact: true }).click();
      assert.equal(await page.getByLabel("Downlink frequencies (Hz)", { exact: true }).inputValue(), "439825000\n439850000");
      if (name === "mobile") {
        const editor = await page.locator(".record-browser").evaluate((root) => ({
          height: root.clientHeight, scroll: root.scrollHeight,
          recordOverflow: getComputedStyle(root.querySelector(".record")).overflowY,
        }));
        assert.ok(editor.height > 240 && editor.scroll > editor.height, JSON.stringify(editor));
        assert.equal(editor.recordOverflow, "visible", "mobile forms must not be trapped in a tiny nested scroll pane");
      }
      await capture("frequency-editor");
      await page.goto(`${baseUrl}#device`);
      await page.getByRole("heading", { name: "Hardware setup", exact: true }).waitFor();
      assert.equal(await page.getByLabel("Radio backend", { exact: true }).count(), 0);
      assert.equal(await page.getByRole("button", { name: "Write to station", exact: true }).count(), 0);
      await domain("Talkgroups");
      await write().click();
      await page.getByText("Saved and active. Network registration is a separate state.", { exact: true }).waitFor();
      assert.equal(await page.locator("#confirmation").evaluate((dialog) => dialog.open), false, "metadata writes need no routine confirmation wizard");
      assert.deepEqual(fixture.requests.filter((r) => ["config.stage", "config.commit", "config.apply"].includes(r.op)).slice(0, 3).map((r) => r.op), ["config.stage", "config.commit", "config.apply"]);
      assert.deepEqual(fixture.saved.subscriber, fixtureDocument().subscriber);
      assert.deepEqual(fixture.saved.codeplug.scanlists[0].talkgroups, ["group"], "moving folders must preserve scanlist references");
      assert.deepEqual(fixture.saved.codeplug.startup.attach_talkgroups, []);
      assert.deepEqual(fixture.contacts.get("contact").contact.target, { kind: "external", gateway: "gateway", number: "1234" });
      assert.equal(Object.hasOwn(fixture.saved.codeplug, "contacts"), false);
      const importedDocument = structuredClone(fixture.saved);
      importedDocument.codeplug.networks[0].name = "Imported network";
      const beforeImport = fixture.requests.filter((r) => r.op === "config.commit").length;
      await page.getByLabel("Open codeplug file", { exact: true }).setInputFiles({
        name: "test-station.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(importedDocument)),
      });
      await page.getByText("File opened into the local draft only.", { exact: false }).waitFor();
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, beforeImport);
      assert.equal(fixture.requests.find((r) => r.op === "maintenance.import").args.format, "station_json");
      await page.getByRole("button", { name: "Undo", exact: true }).click();
      const oldContactFile = { schema_version: 1, codeplug: structuredClone(fixture.saved.codeplug) };
      oldContactFile.codeplug.duplex = {};
      delete oldContactFile.codeplug.startup.choice;
      oldContactFile.codeplug.contacts = [
        { id: "contact", name: "Do not overwrite", callsign: null, target: { kind: "issi", issi: 100003 }, order: 0 },
        { id: "imported-contact", name: "Imported address", callsign: null, target: { kind: "issi", issi: 100004 }, order: 1 },
      ];
      const beforeBookImport = fixture.requests.filter((r) => r.op === "contacts.save").length;
      await page.getByLabel("Open codeplug file", { exact: true }).setInputFiles({
        name: "old-contacts.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(oldContactFile)),
      });
      await page.getByText("The file's contacts are waiting in Contacts.", { exact: false }).waitFor();
      assert.equal(fixture.requests.filter((r) => r.op === "contacts.save").length, beforeBookImport, "opening a file must not save its contacts");
      await domain("Contacts");
      await page.getByRole("button", { name: "Add new contacts", exact: true }).click();
      await page.getByText("1 contact added. 1 still need attention.", { exact: true }).waitFor();
      assert.equal(fixture.contacts.get("contact").contact.name, "Remote contact change");
      assert.ok(fixture.contacts.get("imported-contact").version > 0);
      assert.ok(fixture.requests.filter((r) => r.op === "contacts.save").slice(-2).every((request) => request.args.expected_version === 0));
      await page.getByRole("button", { name: "Clear import list", exact: true }).click();
      await domain("Talkgroups");
      await page.getByRole("button", { name: "Undo", exact: true }).click();
      const readLatest = async () => {
        if (!await page.locator(".station-details").evaluate((details) => details.open)) await page.locator(".station-details > summary").click();
        await page.getByRole("button", { name: "Read latest saved", exact: true }).click();
        if (await page.locator("#confirmation").evaluate((dialog) => dialog.open)) await page.getByRole("button", { name: "Discard and reload", exact: true }).click();
        await page.getByText("Loaded the latest saved revision.", { exact: true }).waitFor();
      };
      const exportDraft = async () => {
        await domain("Talkgroups");
        const download = page.waitForEvent("download");
        await page.locator(".small-menu summary").filter({ hasText: "File" }).click();
        await page.getByRole("button", { name: "Export local draft", exact: true }).click();
        return JSON.parse(await readFile(await (await download).path(), "utf8"));
      };
      await domain("Networks & home");
      await page.getByPlaceholder("Index 0–7", { exact: true }).fill("8");
      await page.getByLabel("New duplex spacing (Hz)", { exact: true }).fill("9400000");
      await page.getByRole("button", { name: "Add override", exact: true }).click();
      assert.equal(await write().isEnabled(), false);
      await page.getByRole("button", { name: "Clear new override", exact: true }).click();
      await page.getByPlaceholder("Index 0–7", { exact: true }).fill("7");
      await page.getByRole("button", { name: "Add override", exact: true }).click();
      await page.getByText("Enter a number.", { exact: false }).first().waitFor();
      await page.getByLabel("New duplex spacing (Hz)", { exact: true }).fill("9400000");
      await page.getByRole("button", { name: "Add override", exact: true }).click();
      await page.getByRole("button", { name: "Add network", exact: true }).click();
      await page.getByLabel("Network name", { exact: true }).fill("Roaming test");
      await page.getByLabel("MCC", { exact: true }).fill("902");
      await page.getByLabel("MNC", { exact: true }).fill("10001");
      await page.getByPlaceholder("Index 0–7", { exact: true }).fill("7");
      await page.getByLabel("New duplex spacing (Hz)", { exact: true }).fill("10000000");
      await page.getByRole("button", { name: "Add override", exact: true }).click();
      await page.getByRole("button", { name: "Test network", exact: true }).click();
      assert.equal(await page.getByLabel("Duplex index 7 spacing (Hz)", { exact: true }).inputValue(), "9400000");
      await page.getByRole("button", { name: "Roaming test", exact: true }).click();
      assert.equal(await page.getByLabel("Duplex index 7 spacing (Hz)", { exact: true }).inputValue(), "10000000");
      const duplexDocument = await exportDraft();
      assert.equal(duplexDocument.schema_version, 2);
      assert.equal(Object.hasOwn(duplexDocument, "device"), false);
      assert.equal(Object.hasOwn(duplexDocument.codeplug, "duplex"), false);
      assert.deepEqual(duplexDocument.codeplug.networks.map((network) => network.duplex), [{ 7: 9400000 }, { 7: 10000000 }]);
      await readLatest();
      await domain("Subscriber");
      await page.getByLabel("Own ISSI", { exact: true }).fill("100011");
      await domain("Talkgroups");
      const oldPortable = { schema_version: 1, codeplug: structuredClone(fixture.saved.codeplug) };
      oldPortable.codeplug.duplex = { 7: 9400000 };
      for (const network of oldPortable.codeplug.networks) delete network.duplex;
      delete oldPortable.codeplug.startup.choice;
      await page.getByLabel("Open codeplug file", { exact: true }).setInputFiles({
        name: "old-portable.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(oldPortable)),
      });
      await page.getByText("File opened into the local draft only.", { exact: false }).waitFor();
      const portableImports = fixture.requests.filter((r) => r.op === "maintenance.import").slice(-2);
      assert.deepEqual(portableImports.map((r) => r.args.format), ["codeplug_v1_json", "station_json"]);
      assert.equal(portableImports[1].args.document.subscriber.issi, 100011, "portable migration must preserve pending local subscriber edits");
      const migrated = await exportDraft();
      assert.equal(migrated.subscriber.issi, 100011);
      assert.deepEqual(migrated.codeplug.networks[0].duplex, { 7: 9400000 });
      assert.equal(Object.hasOwn(migrated, "device"), false);
      await readLatest();
      const oldStation = {
        ...structuredClone(fixture.saved), schema_version: 1, codeplug: structuredClone(oldPortable.codeplug),
        device: { backend: "SoapySdr", soapysdr: { selector: "test-import-selector-not-host-hardware", sample_rate: 2000000,
          ppm_error: 0, rx_channel: null, tx_channel: null, rx_antenna: null, tx_antenna: null, rx_gains: {}, tx_gains: {} } },
      };
      await page.getByLabel("Open codeplug file", { exact: true }).setInputFiles({
        name: "old-station.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(oldStation)),
      });
      await page.getByText("Old hardware settings were not installed.", { exact: false }).waitFor();
      assert.equal(fixture.requests.filter((r) => r.op === "maintenance.import").at(-1).args.format, "station_v1_json");
      assert.equal((await page.locator("#content").innerText()).includes("test-import-selector-not-host-hardware"), false);
      const migratedStation = await exportDraft();
      assert.equal(migratedStation.schema_version, 2);
      assert.equal(Object.hasOwn(migratedStation, "device"), false);
      await readLatest();
      await domain("Startup policy");
      await page.getByLabel("Home folder", { exact: true }).selectOption("work");
      await page.getByLabel("Home scanlist", { exact: true }).selectOption("scan");
      assert.equal(await page.getByLabel("Home talkgroup", { exact: true }).locator("option").count(), 1, "scope has no intersection after the original group moved away");
      await page.getByLabel("Home folder", { exact: true }).selectOption("");
      await page.getByLabel("Home talkgroup", { exact: true }).selectOption("group");
      await page.getByLabel("At power-on", { exact: true }).selectOption("last_valid");
      await page.getByRole("heading", { name: "Fallback home selection", exact: true }).waitFor();
      assert.equal(await page.getByLabel("Home talkgroup", { exact: true }).inputValue(), "group");
      assert.equal(fixture.requests.some((r) => r.op === "operator.update"), false, "editing cold-start policy must not rewrite current operator state");
      await domain("Talkgroups");

      const readsBeforeEvent = fixture.requests.filter((r) => r.op === "config.read").length;
      fixture.notify();
      for (let attempt = 0; attempt < 75 && fixture.requests.filter((r) => r.op === "config.read").length <= readsBeforeEvent; attempt++) await page.waitForTimeout(20);
      assert.ok(fixture.requests.filter((r) => r.op === "config.read").length > readsBeforeEvent);
      await page.evaluate(() => new Promise(requestAnimationFrame));
      await firstName().fill("Pending activation");
      assert.equal(await write().isEnabled(), true, "same-revision status refreshes must not replace the object bound to editable controls");
      fixture.busyApply = true;
      await write().click();
      await page.getByText("Saved, not active.", { exact: false }).waitFor();
      const acknowledged = structuredClone(fixture.revision);
      assert.deepEqual(fixture.saved.codeplug.startup.choice, { mode: "last_valid", fallback: { folder: null, scanlist: "scan", talkgroup: "group" } });
      const commits = fixture.requests.filter((r) => r.op === "config.commit").length;
      fixture.saved = structuredClone(fixture.saved);
      fixture.saved.codeplug.networks[0].name = "Another editor";
      fixture.revision = token(++fixture.revisionNumber);
      fixture.documents.set(fixture.revision.revision_id, structuredClone(fixture.saved));
      await navigate("Status & health");
      await page.getByRole("heading", { name: "Station overview", exact: true }).waitFor();
      await page.getByRole("button", { name: "Refresh status", exact: true }).click();
      await domain("Talkgroups");
      fixture.busyApply = false;
      await write().click();
      await page.getByText("Your acknowledged saved revision is active.", { exact: false }).waitFor();
      assert.deepEqual(fixture.requests.filter((r) => r.op === "config.apply").at(-1).args, { revision: acknowledged, allow_disruption: false });
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, commits, "Apply retry must not resave or select another editor's newer revision");
      await page.locator(".station-details > summary").click();
      await page.getByRole("button", { name: "Read latest saved", exact: true }).click();
      await domain("Subscriber");
      await page.getByLabel("Own ISSI", { exact: true }).fill("100003");
      fixture.restart = true;
      await write().click();
      await page.getByRole("button", { name: "Cancel", exact: true }).click();
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, commits);
      await write().click();
      await page.getByRole("button", { name: "Write and restart", exact: true }).click();
      await page.getByText("Saved and active. Network registration is a separate state.", { exact: true }).waitFor();
      await page.getByLabel("Own ISSI", { exact: true }).fill("100004");
      const afterRestart = fixture.requests.filter((r) => r.op === "config.commit").length;
      await write().click();
      await page.keyboard.press("Escape");
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, afterRestart, "Escape must cancel even after an earlier confirmed dialog");
      await page.getByRole("button", { name: "Undo", exact: true }).click();
      fixture.restart = false;
      await domain("Talkgroups");
      await chooseWork();
      await page.getByRole("button", { name: /^All talkgroups \(/ }).click();
      await page.getByLabel("Find talkgroups", { exact: true }).fill("Dispatch edited");
      await page.getByRole("button", { name: "Properties of Dispatch edited", exact: true }).click();
      await page.getByRole("button", { name: "Delete talkgroup", exact: true }).click();
      await page.getByText("Cannot delete Dispatch edited", { exact: false }).waitFor();
      await domain("Talkgroups");
      await chooseWork();
      await firstName().fill("Preserved offline draft");
      const beforeDisconnect = fixture.requests.filter((r) => r.op === "config.commit").length;
      await fixture.socket.close();
      await page.getByRole("button", { name: "Reconnect", exact: true }).waitFor();
      assert.equal(await firstName().inputValue(), "Preserved offline draft");
      await page.getByRole("button", { name: "Reconnect", exact: true }).click();
      await page.getByRole("heading", { name: "Unlock station", exact: true }).waitFor();
      assert.equal(await page.locator(".topbar").isVisible(), false);
      assert.equal(await page.evaluate(() => document.activeElement.id), "credential");
      await login();
      await firstName().waitFor();
      assert.equal(await firstName().inputValue(), "Preserved offline draft");
      assert.equal(fixture.requests.filter((r) => r.op === "config.commit").length, beforeDisconnect);
      fixture.conflict = true;
      await write().click();
      await page.getByText("Conflict: another editor saved a new revision.", { exact: false }).waitFor();
      assert.equal(await firstName().inputValue(), "Preserved offline draft");
      assert.equal(await write().isEnabled(), false);
      fixture.conflict = false;
      assert.equal(fixture.requests.some((r) => r.roles?.includes("controller")), false);
    } else if (process.env.MS_TEST_WRITES === "1" && name === "desktop") {
      const document = received.findLast((frame) => frame.result?.document)?.result.document;
      const status = received.findLast((frame) => frame.result?.engine)?.result;
      assert.equal(document?.schema_version, 2);
      assert.equal(status?.hardware?.device?.backend || status?.engine?.backend, "None", "Refusing UI writes to a real radio backend");
      await domain("Networks & home");
      const networkName = () => page.getByLabel("Network name", { exact: true });
      const originalName = await networkName().inputValue();
      const realWrite = async () => {
        await write().click();
        await page.waitForFunction(() => {
          const notice = document.querySelector("#global-notice");
          return document.querySelector("#confirmation").open ||
            notice.textContent.includes("Saved and active.") || notice.classList.contains("error");
        });
        if (await page.locator("#confirmation").evaluate((dialog) => dialog.open)) await page.getByRole("button", { name: "Write and restart", exact: true }).click();
        try { await page.getByText("Saved and active. Network registration is a separate state.", { exact: true }).waitFor(); }
        catch (error) { throw new Error(`Real offline UI write did not finish: ${await page.locator("#global-notice").textContent()}`, { cause: error }); }
      };
      await networkName().fill(`${originalName || "Test network"} - browser check`);
      await realWrite();
      await networkName().fill(originalName);
      await realWrite();
      assert.equal(await networkName().inputValue(), originalName);
      await domain("Talkgroups");
    }
    await capture("talkgroups");
    for (const section of ["Networks & home", "Frequencies", "Scanlists", "Contacts", "Gateways", "Startup policy", "Subscriber", "Advanced", "Talkgroups"]) {
      await domain(section);
      await page.getByRole("heading", { name: section, exact: true }).first().waitFor();
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, `${name}/${section} page-wide overflow`);
      if (section === "Subscriber") await capture("subscriber");
      if (section === "Contacts") assert.equal(await page.getByLabel("Display order", { exact: true }).count(), 0, "contacts must not expose internal display-order bookkeeping");
      if (section === "Contacts" && realUrl) {
        await page.waitForFunction(() => [...document.querySelectorAll("button")].some((button) => button.textContent === "New contact" && !button.disabled));
        if (name === "desktop" && process.env.MS_TEST_WRITES === "1") {
          const before = sentOps.filter((op) => ["config.stage", "config.commit", "config.apply"].includes(op)).length;
          await page.getByRole("button", { name: "New contact", exact: true }).click();
          await page.getByLabel("Name", { exact: true }).fill(`Offline browser contact ${Date.now()}`);
          await page.getByLabel("Individual ISSI", { exact: true }).fill("100002");
          await page.getByRole("button", { name: "Save contact", exact: true }).click();
          await page.getByText("Contact saved.", { exact: true }).waitFor();
          await capture("contact-editor");
          await page.getByRole("button", { name: "Delete contact", exact: true }).click();
          await page.getByRole("button", { name: "Delete contact", exact: true }).last().click();
          await page.getByText("Contact deleted.", { exact: true }).waitFor();
          assert.equal(sentOps.filter((op) => ["config.stage", "config.commit", "config.apply"].includes(op)).length, before, "live contact UI must not write or apply radio settings");
        }
        await capture("contacts");
      }
    }
    await navigate("Status & health");
    await capture("status");
    await navigate("Messages & calls");
    await page.getByRole("button", { name: "Refresh history", exact: true }).click();
    if (fixture) {
      await page.getByRole("heading", { name: "Incoming SDS", exact: true }).waitFor();
      await page.getByRole("button", { name: "Mark read", exact: true }).click();
      await page.getByRole("button", { name: "Mark unread", exact: true }).waitFor();
      assert.equal(fixture.messages[0].is_read, true);
      await page.getByText("Read receipt queued", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Load next page", exact: true }).click();
      await page.getByText("Unknown outcome · no automatic resend", { exact: true }).waitFor();
      await page.getByRole("button", { name: "Load next page", exact: true }).click();
      await page.getByRole("heading", { name: "Unmatched received SDS-TL report", exact: true }).waitFor();
      await capture("history");
      const reported = fixture.messages[1];
      fixture.notify("messages.rejected", { reason: "Synthetic report-reference limit" });
      const rejectionNotice = page.getByText("Message was saved but radio admission failed: Synthetic report-reference limit", { exact: true });
      await rejectionNotice.waitFor();
      for (const [report, sequence, label] of [["delivered", 4, "Delivered to recipient"], ["read", 5, "Read by recipient"]]) {
        reported.remote_report = report; reported.outbox.state = "remote_report"; reported.version++;
        fixture.historyEntries = [{ sequence, entity: "message", id: reported.id, version: reported.version, deleted: false }];
        fixture.notify("history", { head: { store_id: "test-store", recovery_epoch: "test-epoch", sequence } });
        await page.getByText(label, { exact: true }).waitFor();
        assert.equal(await rejectionNotice.isVisible(), true, "Background report updates must preserve admission errors");
      }
      const unseen = structuredClone(fixture.messages[0]);
      unseen.id = "fixture-unseen-message"; unseen.sequence = 6; unseen.body.peer = 100003; unseen.is_read = false; delete unseen.read_receipt;
      fixture.messages.push(unseen);
      fixture.historyEntries = [{ sequence: 6, entity: "message", id: unseen.id, version: unseen.version, deleted: false }];
      fixture.notify("history", { head: { store_id: "test-store", recovery_epoch: "test-epoch", sequence: 6 } });
      const unseenWarning = page.getByText("The station has new or changed history. Refresh to read the current shared records.", { exact: true });
      for (let check = 0; check < 2; check++) {
        await page.getByRole("button", { name: "Check durable updates", exact: true }).click();
        await unseenWarning.waitFor();
      }
      assert.equal(fixture.requests.some((request) => request.op === "history.get" && request.args.id === unseen.id), false);
      assert.equal(await page.getByRole("button", { name: "Load next page", exact: true }).count(), 0, "New records must not enter the old fixed paging boundary");
      await page.getByRole("button", { name: "Refresh history", exact: true }).click();
      await unseenWarning.waitFor({ state: "hidden" });
      for (let next = 0; next < 3; next++) await page.getByRole("button", { name: "Load next page", exact: true }).click();
      await page.getByText("Peer 100003", { exact: true }).waitFor();
      fixture.historyEntries = [];
      fixture.expiredCursor = true;
      await page.getByRole("button", { name: "Check durable updates", exact: true }).click();
      await page.getByRole("button", { name: "Reset history view", exact: true }).waitFor();
      assert.equal(await page.getByRole("button", { name: "Mark unread", exact: true }).first().isEnabled(), false);
      await page.getByRole("button", { name: "Reset history view", exact: true }).click();
      await page.getByRole("button", { name: "Mark unread", exact: true }).waitFor();
      await page.getByRole("button", { name: "Delete", exact: true }).click();
      await page.getByRole("button", { name: "Delete shared record", exact: true }).click();
      await page.getByText("Deleted from shared station history.", { exact: true }).waitFor();
      assert.equal(fixture.messages[0].deleted, true);
      await page.getByRole("button", { name: "Calls", exact: true }).click();
      await page.getByText("Interrupted · end uncertain", { exact: true }).waitFor();
    }
    await navigate("Maintenance");
    await page.getByRole("heading", { name: "Maintenance", exact: true }).waitFor();
    const maintenanceHash = new URL(page.url()).hash;
    await page.locator(".skip-link").focus();
    await page.keyboard.press("Enter");
    assert.equal(new URL(page.url()).hash, maintenanceHash, "Skip to content must not change the active workspace");
    if (fixture) {
      await page.getByText("Station status and capabilities", { exact: true }).click();
      await page.locator("#aggregate-import").setInputFiles({
        name: "pending-maintenance.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(fixtureDocument())),
      });
      const maintenanceReads = fixture.requests.filter((r) => r.op === "host.status").length;
      fixture.notify("engine");
      for (let attempt = 0; attempt < 75 && fixture.requests.filter((r) => r.op === "host.status").length <= maintenanceReads; attempt++) await page.waitForTimeout(20);
      assert.ok(fixture.requests.filter((r) => r.op === "host.status").length > maintenanceReads);
      assert.equal(await page.locator("#aggregate-import").evaluate((input) => input.files[0]?.name), "pending-maintenance.json", "background status must not replace selected setup/import files");
      assert.equal(await page.getByText("Station status and capabilities", { exact: true }).evaluate((summary) => summary.parentElement.open), true);
      await page.locator("#aggregate-import").setInputFiles([]);
      await page.getByRole("button", { name: "Refresh diagnostics", exact: true }).click();
      assert.equal(await page.getByText("Station status and capabilities", { exact: true }).evaluate((summary) => summary.parentElement.open), true, "explicit refresh must keep the reading disclosure open");
      await page.getByText("Station status and capabilities", { exact: true }).click();
      const keyInput = page.getByLabel("Import a TAA1 key", { exact: true });
      await keyInput.waitFor();
      assert.equal(await page.getByRole("button", { name: "Generate new key", exact: true }).isEnabled(), false);
      fixture.keyAllowed = true;
      await page.getByRole("button", { name: "Refresh key status", exact: true }).click();
      assert.equal(await page.getByRole("button", { name: "Generate new key", exact: true }).isEnabled(), false, "engine must be stopped");
      fixture.engineStopped = true;
      await page.getByRole("button", { name: "Refresh diagnostics", exact: true }).click();
      await keyInput.fill("f".repeat(33));
      await page.getByRole("button", { name: "Import key", exact: true }).click();
      await page.getByText("Enter exactly 32 hexadecimal characters.", { exact: false }).waitFor();
      assert.equal(await keyInput.inputValue(), "f".repeat(33), "invalid key must not be silently truncated");
      await keyInput.fill("f".repeat(32));
      fixture.keyFailOnce = true;
      await page.getByRole("button", { name: "Import key", exact: true }).click();
      await page.locator("#confirmation-accept").click();
      await page.getByText("Synthetic key commit failed; current key unchanged", { exact: false }).first().waitFor();
      assert.equal(await keyInput.inputValue(), "f".repeat(32), "known failure must preserve masked input");
      await page.getByRole("button", { name: "Refresh diagnostics", exact: true }).click();
      assert.equal(await keyInput.inputValue(), "f".repeat(32), "refresh must not discard a key awaiting import");
      await page.getByRole("button", { name: "Import key", exact: true }).click();
      await page.locator("#confirmation-accept").click();
      await page.getByText("Key saved. Authentication remains disabled;", { exact: false }).waitFor();
      assert.equal(await keyInput.inputValue(), "");
      assert.equal(fixture.keyRecord.enabled, false);
      await page.getByRole("button", { name: "Generate new key", exact: true }).click();
      await page.getByRole("button", { name: "Generate and show once", exact: true }).click();
      const shown = page.getByLabel("New 128-bit TAA1 key", { exact: true });
      await shown.waitFor();
      assert.equal(await shown.inputValue(), "0123456789abcdef0123456789abcdef");
      assert.equal(fixture.keyRecord.enabled, false);
      await capture("radio-key-once");
      await page.getByRole("button", { name: "I have stored the key", exact: true }).click();
      await shown.waitFor({ state: "detached" });
      assert.equal(await shown.count(), 0);
      assert.equal(await page.evaluate(() => Object.values(localStorage).concat(Object.values(sessionStorage)).some((value) => value.includes("0123456789abcdef"))), false);
      const generations = fixture.requests.filter((request) => request.op === "radio.key.generate").length;
      fixture.keyUnknownOnce = true;
      await page.getByRole("button", { name: "Generate new key", exact: true }).click();
      await page.getByRole("button", { name: "Generate and show once", exact: true }).click();
      await page.getByText("The key-write outcome is unknown.", { exact: false }).waitFor();
      assert.equal(await shown.count(), 0);
      await page.getByRole("button", { name: "Refresh key status", exact: true }).click();
      assert.equal(fixture.requests.filter((request) => request.op === "radio.key.generate").length, generations + 1, "refresh must not replay generation");
      assert.equal(fixture.keyRecord.enabled, false);
      assert.equal(fixture.requests.some((request) => request.op === "radio.key.set_enabled"), false, "generation must not activate a key");
      await keyInput.fill("a".repeat(32));
      await navigate("Status & health");
      await navigate("Maintenance");
      await keyInput.waitFor();
      assert.equal(await keyInput.inputValue(), "", "leaving maintenance clears secret input");
      await page.getByRole("button", { name: "Create device backup", exact: true }).click();
      await page.getByRole("button", { name: "Restore this backup", exact: true }).waitFor();
      assert.equal(fixture.backups.length, 1);
      fixture.storageFault = true;
      await page.getByRole("button", { name: "Refresh diagnostics", exact: true }).click();
      await page.getByText("An unavailable database is not proof of a first installation.", { exact: false }).waitFor();
      assert.equal(await page.getByRole("button", { name: "Initialize from document", exact: true }).count(), 0);
      assert.equal(fixture.requests.some((r) => r.op === "store.initialize"), false);
      const setup = page.locator("details").filter({ has: page.locator("summary").getByText("New station setup", { exact: true }) });
      await setup.locator("summary").click();
      await page.getByLabel("New station JSON", { exact: true }).setInputFiles({
        name: "new-station.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify(fixtureDocument())),
      });
      await page.getByRole("button", { name: "Create new station store", exact: true }).click();
      await page.getByRole("button", { name: "Cancel", exact: true }).click();
      assert.equal(fixture.requests.some((r) => r.op === "store.initialize"), false, "cancel must not initialize");
      await page.getByRole("button", { name: "Create new station store", exact: true }).click();
      await page.getByRole("button", { name: "Create new store", exact: true }).click();
      await page.getByText("New station setup was not confirmed.", { exact: false }).waitFor();
      assert.equal(fixture.storageFault, true);
      fixture.allowInitialize = true;
      await page.getByRole("button", { name: "Create new station store", exact: true }).click();
      await page.getByRole("button", { name: "Create new store", exact: true }).click();
      await page.getByText("Station store created. The radio has not been started.", { exact: false }).waitFor();
      assert.equal(fixture.engineStopped, true);
      assert.equal(fixture.requests.some((r) => r.op === "engine.start"), false);
      fixture.storageFault = false;
    }
    await capture("maintenance");
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false, `${name}/maintenance page-wide overflow`);
    await page.keyboard.press("Tab");
    assert.ok(await page.evaluate(() => document.activeElement !== document.body));
    assert.deepEqual(errors, [], `${name} browser runtime errors`);
    console.log(`${name}: ${fixture ? "200-folder organization, inline edits, one Write/CAS, pinned Apply retry, restart cancellation, draft reconnect/conflict, history and maintenance" : "actual offline host domains/status/history"}`);
    await context.close();
  }
  if (!realUrl) {
    for (const viewport of [{ width: 1440, height: 1000 }, { width: 390, height: 844 }]) {
      const context = await browser.newContext({ viewport });
      const page = await context.newPage();
      const fixture = await installStationFixture(page, "open-access");
      fixture.openAccess = true;
      await page.goto(baseUrl);
      await page.getByRole("heading", { name: "Talkgroups", exact: true }).waitFor();
      assert.equal(await page.locator("#credential").isVisible(), false);
      assert.equal(await page.locator("#access-warning").isVisible(), true);
      assert.equal(fixture.requests.find((request) => request.type === "hello").token, null);
      assert.deepEqual(fixture.requests.find((request) => request.type === "hello").roles, ["management"]);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
      await page.getByRole("button", { name: "Disconnect", exact: true }).click();
      await page.getByRole("heading", { name: "Connect to station", exact: true }).waitFor();
      assert.equal(await page.locator("#credential").isVisible(), false);
      await page.getByRole("button", { name: "Connect", exact: true }).click();
      await page.getByRole("heading", { name: "Talkgroups", exact: true }).waitFor();
      assert.deepEqual(await page.evaluate(() => [Object.keys(localStorage), Object.keys(sessionStorage)]), [[], []]);
      await page.getByRole("button", { name: "Disconnect", exact: true }).click();
      fixture.openAccess = false;
      await page.getByRole("button", { name: "Connect", exact: true }).click();
      await page.getByRole("heading", { name: "Unlock station", exact: true }).waitFor();
      assert.equal(await page.locator("#credential").isVisible(), true);
      assert.equal(await page.locator("#access-warning").isVisible(), false);
      await page.getByLabel("Management credential", { exact: true }).fill("fixture-only-credential");
      await page.getByRole("button", { name: "Unlock station", exact: true }).click();
      await page.getByRole("heading", { name: "Talkgroups", exact: true }).waitFor();
      await context.close();
    }
    {
      const context = await browser.newContext();
      const page = await context.newPage();
      await installStationFixture(page, "access-failure");
      await page.route("**/health", (route) => route.fulfill({ status: 503, body: "unavailable" }));
      await page.goto(baseUrl);
      await page.locator("#auth-error").waitFor({ state: "visible" });
      assert.match(await page.locator("#auth-error").textContent(), /Could not check station access mode/);
      assert.equal(await page.locator("#credential").isVisible(), true);
      assert.equal(await page.locator("#access-warning").isVisible(), false);
      await context.close();
    }
    const context = await browser.newContext();
    const page = await context.newPage();
    await page.route("https://station-login.test/**", async (route) => {
      const asset = assets.get(new URL(route.request().url()).pathname);
      if (!asset) { await route.abort(); return; }
      await route.fulfill({ status: 200, contentType: asset[1], body: await readFile(join(root, asset[0])) });
    });
    await page.goto("https://station-login.test/");
    await page.waitForFunction(() => !document.querySelector("#connect").disabled);
    assert.equal(await page.locator("#auth-transport").isVisible(), false, "HTTPS must not show a plaintext warning");
    await page.getByText("Connection help", { exact: true }).click();
    assert.equal(await page.locator("#auth-tls-help").isVisible(), true);
    await context.close();
    const noScript = await browser.newContext({ javaScriptEnabled: false });
    const locked = await noScript.newPage();
    await locked.goto(baseUrl);
    assert.equal(await locked.locator("#connect").isEnabled(), false, "do not submit credentials without the JS handshake");
    assert.equal(await locked.locator(".topbar").isVisible(), false);
    await noScript.close();
  }
} finally {
  if (browser) await browser.close();
  if (server.listening) await new Promise((resolve) => server.close(resolve));
}

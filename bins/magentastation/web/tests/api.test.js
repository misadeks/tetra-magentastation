import test from "node:test";
import assert from "node:assert/strict";
import { StationApi, StationError, writeConfiguration } from "../api.js";
import { fixtureDocument, token } from "./station-fixture.js";

class Socket extends EventTarget {
  static OPEN = 1;
  static instances = [];
  readyState = 0;
  sent = [];
  constructor(url, protocol) {
    super(); this.url = url; this.protocol = protocol; Socket.instances.push(this);
  }
  send(raw) { this.sent.push(JSON.parse(raw)); }
  close() { this.readyState = 3; this.dispatchEvent(new Event("close")); }
  open() { this.readyState = 1; this.dispatchEvent(new Event("open")); }
  receive(value) { this.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(value) })); }
}
async function connectedApi(extra = {}) {
  const api = new StationApi({ WebSocketClass: Socket, location: { href: "https://station.example/" }, requestTimeout: 100, ...extra });
  const connection = api.connect("test-secret");
  const socket = Socket.instances.at(-1);
  socket.open();
  socket.receive({ type: "welcome", version: 1, session: "test-session", roles: ["management"], max_message_bytes: 1048576 });
  socket.receive({ type: "snapshot", sequence: 10, status: {}, health: {} });
  await connection;
  return { api, socket };
}

test("authentication stays in hello; browser requests management only on same-origin secure WS", async () => {
  const { api, socket } = await connectedApi();
  assert.equal(socket.url, "wss://station.example/ms");
  assert.equal(socket.protocol, "magentastation-host-v1");
  assert.deepEqual(socket.sent[0], { type: "hello", version: 1, token: "test-secret", roles: ["management"] });
  const response = api.request("config.read");
  const request = socket.sent[1];
  assert.deepEqual(request, { type: "request", session: "test-session", id: "1", op: "config.read", args: {} });
  assert.equal(JSON.stringify(request).includes("test-secret"), false);
  socket.receive({ type: "response", id: "1", result: { revision: "saved" } });
  assert.deepEqual(await response, { revision: "saved" });
  api.close();
});

test("explicit HTTP origins use same-origin WS with credentials only in hello", async () => {
  const { api, socket } = await connectedApi({ location: { href: "http://192.168.7.2:9100/" } });
  assert.equal(socket.url, "ws://192.168.7.2:9100/ms");
  assert.equal(socket.url.includes("test-secret"), false);
  assert.deepEqual(socket.sent[0], { type: "hello", version: 1, token: "test-secret", roles: ["management"] });
  api.close();
});

test("disconnect rejects uncertain writes and never replays requests on a new session", async () => {
  const { api, socket } = await connectedApi();
  const pending = api.request("config.commit", { stage_id: "stage", expected_revision: {} });
  socket.close();
  await assert.rejects(pending, (error) => error.code === "disconnected");
  const reconnect = api.connect("new-test-secret");
  const next = Socket.instances.at(-1);
  next.open();
  next.receive({ type: "welcome", version: 1, session: "next", roles: ["management"] });
  next.receive({ type: "snapshot", sequence: 0, status: {}, health: {} });
  await reconnect;
  assert.equal(next.sent.length, 1);
  assert.equal(next.sent[0].type, "hello");
  api.close();
});

test("error field paths are retained and gaps trigger resnapshot without treating sequence as durable history", async () => {
  const { api, socket } = await connectedApi();
  let gaps = 0;
  api.addEventListener("resync", () => gaps++);
  socket.receive({ type: "event", sequence: 12, event: "history", payload: {} });
  assert.equal(gaps, 1);
  const response = api.request("config.stage", {});
  socket.receive({ type: "response", id: "1", error: { code: "validation_failed", message: "Invalid", details: { validation: { errors: [{ path: "subscriber.issi", message: "out of range" }] } } } });
  await assert.rejects(response, (error) => error instanceof StationError && error.details.validation.errors[0].path === "subscriber.issi");
  api.close();
});

test("message size and pending request timeouts are bounded", async () => {
  const { api, socket } = await connectedApi({ requestTimeout: 15 });
  api.maxBytes = 150;
  await assert.rejects(api.request("config.stage", { document: "a".repeat(300) }), (error) => error.code === "invalid_request");
  assert.equal(socket.sent.length, 1);
  api.maxBytes = 1048576;
  await assert.rejects(api.request("host.status"), (error) => error.code === "timeout");
  assert.equal(api.pending.size, 0);
  api.close();
});

test("one Write stages, commits with CAS, then applies the exact acknowledged revision", async () => {
  const calls = [];
  const document = fixtureDocument();
  let saved = null;
  const api = { request: async (op, args) => {
    calls.push({ op, args });
    if (op === "config.stage") return { stage_id: "s1", base_revision: token(1), validation: { valid: true }, restart_required: false };
    if (op === "config.commit") return { revision: token(2), document };
    if (op === "config.apply") { assert.ok(saved); return { state: "applying", revision: args.revision }; }
    throw new Error("Unexpected test operation");
  } };
  const result = await writeConfiguration(api, { document, baseRevision: token(1), dirty: true, confirmRestart: async () => { throw new Error("Metadata-only writes must not open confirmation"); }, onSaved: (value) => { saved = value; } });
  assert.deepEqual(calls.map((call) => call.op), ["config.stage", "config.commit", "config.apply"]);
  assert.deepEqual(calls[1].args.expected_revision, token(1));
  assert.deepEqual(calls[2].args, { revision: token(2), allow_disruption: false });
  assert.equal(result.applied.state, "applying");
});

test("a refused Apply keeps the saved result and retry does not resave or retarget to another editor", async () => {
  const calls = [];
  let acknowledged;
  let refuse = true;
  const document = fixtureDocument();
  const api = { request: async (op, args) => {
    calls.push({ op, args });
    if (op === "config.stage") return { stage_id: "s1", base_revision: token(1), validation: { valid: true }, restart_required: false };
    if (op === "config.commit") return { revision: token(2), document };
    if (op === "config.validate") return { valid: true, restart_required: false };
    if (op === "config.apply") {
      if (refuse) throw new StationError("busy", "An active call prevents Apply.");
      return { revision: args.revision, state: "active" };
    }
    throw new Error("Must not read a newer saved head to retarget an acknowledged write");
  } };
  await assert.rejects(writeConfiguration(api, { document, baseRevision: token(1), dirty: true, onSaved: (value) => { acknowledged = value; } }),
    (error) => error.code === "busy" && error.phase === "apply" && error.savedRevision.revision_id === token(2).revision_id);
  assert.deepEqual(acknowledged.revision, token(2));
  refuse = false;
  const result = await writeConfiguration(api, { document: acknowledged.document, baseRevision: acknowledged.revision, dirty: false });
  assert.deepEqual(result.applied.revision, token(2));
  assert.equal(calls.filter((call) => call.op === "config.commit").length, 1);
  assert.deepEqual(calls.slice(-2).map((call) => call.op), ["config.validate", "config.apply"]);
});

test("restart cancellation, invalid validation and stale CAS never proceed to Apply", async () => {
  for (const mode of ["cancel", "invalid", "conflict", "timeout"]) {
    const calls = [];
    const api = { request: async (op) => {
      calls.push(op);
      if (op === "config.stage") return { stage_id: "s", base_revision: token(1), restart_required: mode === "cancel", validation: { valid: mode !== "invalid", errors: [] } };
      if (op === "config.commit") throw new StationError(mode, "Test failure");
      throw new Error("Must not Apply");
    } };
    const work = writeConfiguration(api, { document: fixtureDocument(), baseRevision: token(1), dirty: true, confirmRestart: async () => false });
    if (mode === "cancel") assert.equal((await work).cancelled, true);
    else await assert.rejects(work, (error) => mode === "invalid" ? error.code === "validation_failed" : error.code === mode && error.phase === "commit");
    assert.equal(calls.includes("config.apply"), false);
    assert.ok(calls.filter((op) => op === "config.commit").length <= 1);
  }
});

test("full, read-only and I/O commit failures never acknowledge Save or dispatch Apply", async () => {
  for (const message of ["database or disk is full", "attempt to write a readonly database", "disk I/O error", "durable commit failed"]) {
    let acknowledged = 0;
    const calls = [];
    const progress = [];
    const api = { request: async (op) => {
      calls.push(op);
      if (op === "config.stage") return { stage_id: "s", base_revision: token(1), validation: { valid: true }, restart_required: false };
      if (op === "config.commit") throw new StationError("store_unavailable", message);
      throw new Error("Must not Apply an unacknowledged revision");
    } };
    await assert.rejects(writeConfiguration(api, {
      document: fixtureDocument(), baseRevision: token(1), dirty: true,
      onSaved: () => { acknowledged++; }, onProgress: (value) => progress.push(value),
    }), (error) => error.phase === "commit" && error.message === message && !error.savedRevision);
    assert.equal(acknowledged, 0);
    assert.deepEqual(calls, ["config.stage", "config.commit"]);
    assert.equal(progress.some((value) => value.startsWith("Saved.")), false);
  }
});

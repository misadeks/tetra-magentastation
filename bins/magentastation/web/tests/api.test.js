import test from "node:test";
import assert from "node:assert/strict";
import { StationApi, StationError } from "../api.js";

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

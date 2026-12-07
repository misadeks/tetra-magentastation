import { sameRevision } from "./model.js";

export class StationError extends Error {
  constructor(code, message, details = null) {
    super(message);
    this.name = "StationError";
    this.code = code;
    this.details = details;
  }
}
export const errorMessages = {
  conflict: "The station changed since this draft was opened. Your draft is preserved. Compare it with the latest saved revision before saving again.",
  validation_failed: "The station rejected this draft. Correct the indicated fields, then validate again.",
  forbidden: "This credential does not permit that operation.",
  unauthorized: "Authentication failed or expired. Unlock the station with a provisioned management credential.",
  store_unavailable: "The station database is unavailable. Check Maintenance before attempting recovery. No empty database has been created.",
  engine_unavailable: "The radio engine is unavailable. Management and saved programming are separate from engine operation.",
  busy: "The station is busy. No operation was automatically retried.",
  unsupported: "This operation is not supported by this station.",
  too_late: "The station no longer has custody of this operation. Cancellation cannot be guaranteed.",
  disconnected: "Connection lost. Your draft is preserved. A write may have completed; refresh station state before taking another action.",
  timeout: "The station did not respond in time. The outcome is unknown; inspect station state before retrying any write.",
  invalid_request: "The station could not accept this request. Check the supplied fields.",
  internal: "The station reported an internal error. Check diagnostics before retrying.",
  protocol: "This page and station could not agree on the management protocol. Reload the page from this device.",
  cursor_expired: "This history cursor expired. Refresh history explicitly to begin a new station snapshot.",
  cursor_reset: "The station history generation changed. Refresh history explicitly; old cached records are no longer authoritative.",
  resync_required: "Station data changed or the saved position expired. Reload this view; your local edits are still here.",
  route_unavailable: "This contact cannot be routed in the current radio setup.",
};

export function explainError(error) {
  const reason = errorMessages[error.code] || "The station operation failed. No automatic retry was made.";
  return error.message && error.message !== reason ? `${reason} ${error.message}` : reason;
}

export async function writeConfiguration(api, {
  document, baseRevision, dirty, apply = true, confirmRestart, onStage = () => {},
  onSaved = () => {}, onProgress = () => {},
}) {
  let phase = "stage";
  let saved = null;
  try {
    onProgress("Validating changes…");
    const stage = dirty ? await api.request("config.stage", { document, base_revision: baseRevision })
      : { validation: await api.request("config.validate", { document }), base_revision: baseRevision };
    if (!sameRevision(stage.base_revision, baseRevision) || dirty && typeof stage.stage_id !== "string") {
      throw new StationError("protocol", "The station returned a plan for a different revision.");
    }
    if (!dirty) stage.restart_required = stage.validation.restart_required ?? null;
    onStage(stage);
    if (!stage.validation?.valid) {
      throw new StationError("validation_failed", "Correct the indicated fields.", { validation: stage.validation });
    }
    if (apply && stage.restart_required === true && !await confirmRestart(stage)) return { cancelled: true };
    if (dirty) {
      phase = "commit";
      onProgress("Saving revision…");
      saved = await api.request("config.commit", { stage_id: stage.stage_id, expected_revision: baseRevision });
      onSaved(saved);
    } else saved = { revision: baseRevision, document };
    if (!apply) return { saved, applied: null, stage };
    phase = "apply";
    onProgress("Saved. Applying the selected revision…");
    const applied = await api.request("config.apply", { revision: saved.revision, allow_disruption: false });
    return { saved, applied, stage };
  } catch (error) {
    const failure = error instanceof Error ? error : new StationError("internal", "The write operation failed.");
    failure.phase = phase;
    if (phase === "apply") failure.savedRevision = saved.revision;
    throw failure;
  }
}

export class StationApi extends EventTarget {
  constructor({ WebSocketClass = globalThis.WebSocket, location = globalThis.location, requestTimeout = 15000 } = {}) {
    super();
    this.WebSocketClass = WebSocketClass;
    this.location = location;
    this.requestTimeout = requestTimeout;
    this.socket = null;
    this.session = null;
    this.sequence = null;
    this.maxBytes = 1048576;
    this.pending = new Map();
    this.nextId = 0;
  }

  emit(name, detail) {
    this.dispatchEvent(new CustomEvent(name, { detail }));
  }

  get connected() {
    return this.socket?.readyState === 1 && this.session !== null;
  }

  connect(credential) {
    this.close();
    const url = new URL("/ms", this.location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const socket = new this.WebSocketClass(url.href, "magentastation-host-v1");
    this.socket = socket;
    this.emit("connection", { state: "connecting" });
    return new Promise((resolve, reject) => {
      let welcomed = false;
      let settled = false;
      const finish = (error, value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        credential = "";
        if (error) reject(error);
        else resolve(value);
      };
      const timer = setTimeout(() => {
        finish(new StationError("timeout", "The management handshake did not finish."));
        socket.close();
      }, this.requestTimeout);
      socket.addEventListener("open", () => {
        if (socket !== this.socket) return;
        socket.send(JSON.stringify({ type: "hello", version: 1, token: credential, roles: ["management"] }));
        credential = "";
      });
      socket.addEventListener("message", ({ data }) => {
        if (socket !== this.socket) return;
        try {
          if (typeof data !== "string" || new TextEncoder().encode(data).length > this.maxBytes) {
            throw new StationError("protocol", "Invalid management message.");
          }
          const frame = JSON.parse(data);
          if (frame.type === "error") {
            throw new StationError(frame.code || "protocol", frame.message || "Connection rejected.");
          }
          if (frame.type === "welcome") {
            if (welcomed || frame.version !== 1 || typeof frame.session !== "string" ||
                !Array.isArray(frame.roles) || !frame.roles.includes("management")) {
              throw new StationError("protocol", "A management session was not granted.");
            }
            welcomed = true;
            this.session = frame.session;
            if (Number.isSafeInteger(frame.max_message_bytes) && frame.max_message_bytes > 0) {
              this.maxBytes = Math.min(1048576, frame.max_message_bytes);
            }
            this.welcome = frame;
            this.emit("welcome", frame);
            return;
          }
          if (!welcomed) throw new StationError("protocol", "Expected an authenticated welcome.");
          if (frame.type === "snapshot") {
            if (!Number.isSafeInteger(frame.sequence)) throw new StationError("protocol", "Missing snapshot sequence.");
            this.sequence = frame.sequence;
            this.emit("snapshot", frame);
            this.emit("connection", { state: "connected" });
            finish(null, frame);
          } else if (frame.type === "response") {
            const pending = this.pending.get(frame.id);
            if (!pending) return;
            clearTimeout(pending.timer);
            this.pending.delete(frame.id);
            if (frame.error) pending.reject(new StationError(frame.error.code, frame.error.message, frame.error.details));
            else if (Object.hasOwn(frame, "result")) pending.resolve(frame.result);
            else pending.reject(new StationError("protocol", "Response has no result or error."));
          } else if (frame.type === "event") {
            if (!Number.isSafeInteger(frame.sequence)) throw new StationError("protocol", "Invalid event sequence.");
            if (this.sequence !== null && frame.sequence !== this.sequence + 1) this.emit("resync", frame);
            this.sequence = frame.sequence;
            this.emit("event", frame);
          } else {
            throw new StationError("protocol", "Unexpected management frame.");
          }
        } catch (error) {
          const failure = error instanceof StationError ? error : new StationError("protocol", "Malformed station response.");
          finish(failure);
          this.emit("fault", failure);
          socket.close();
        }
      });
      socket.addEventListener("error", () => {
        finish(new StationError("disconnected", "Unable to open the device management connection."));
      });
      socket.addEventListener("close", () => {
        if (socket !== this.socket) return;
        this.session = null;
        this.rejectPending();
        finish(new StationError("disconnected", "The station closed the connection."));
        this.emit("connection", { state: "offline" });
      });
    });
  }

  request(op, args = {}) {
    if (!this.connected) return Promise.reject(new StationError("disconnected", "Unlock the station first."));
    if (this.pending.size >= 16) return Promise.reject(new StationError("busy", "Too many pending requests."));
    const id = String(++this.nextId);
    const frame = JSON.stringify({ type: "request", session: this.session, id, op, args });
    if (new TextEncoder().encode(frame).length > this.maxBytes) {
      return Promise.reject(new StationError("invalid_request", "This document exceeds the station's message limit."));
    }
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new StationError("timeout", "Request outcome is not known."));
      }, this.requestTimeout);
      this.pending.set(id, { resolve, reject, timer });
      try { this.socket.send(frame); }
      catch {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(new StationError("disconnected", "The request could not be sent."));
      }
    });
  }

  rejectPending() {
    for (const { reject, timer } of this.pending.values()) {
      clearTimeout(timer);
      reject(new StationError("disconnected", "Inspect authoritative state before retrying a write."));
    }
    this.pending.clear();
  }

  close() {
    const previous = this.socket;
    this.socket = null;
    this.session = null;
    this.sequence = null;
    this.welcome = null;
    this.rejectPending();
    if (previous && previous.readyState < 2) previous.close();
  }
}

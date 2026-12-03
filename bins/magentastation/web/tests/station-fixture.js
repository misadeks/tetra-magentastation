// Synthetic test data only. Production code never imports this module.
export const token = (id = 1) => ({ store_id: "test-store", recovery_epoch: "test-epoch", revision_id: `test-revision-${id}` });
export function fixtureDocument() {
  return {
    schema_version: 1,
    subscriber: {
      issi: 100001, subscriber_class: 1,
      registration: { class_of_ms: 1572960, initial_class_of_ms: false, initial_ssi: false, initial_mni: false, initial_groups: false, request_to_append_la: false, energy_saving_mode: null },
    },
    device: { backend: "None", soapysdr: null },
    legacy_seeds: { initial_downlink_hz: null, initial_uplink_hz: null, cell: { main_carrier: 0, band: 0, offset_hz: 0, duplex_index: 0, custom_duplex_spacing: null, reverse_operation: false, location_area: 0, colour_code: 0 } },
    codeplug: {
      id: "test-codeplug", home_network: "home",
      networks: [{ id: "home", name: "Test network", order: 0, mcc: 901, mnc: 9999, priority_hint: 0 }],
      folders: [{ id: "work", name: "Test folder", order: 0 }],
      talkgroups: [{ id: "group", name: "Test group", order: 0, gssi: 101, folder: "work", class_of_usage_hint: null }],
      frequency_lists: [{ id: "primary", name: "Test frequencies", order: 0, dwell_ms_hint: 1000, source: { kind: "list", frequencies_hz: [439825000, 439850000] } }],
      acquisition: ["primary"],
      scanlists: [{ id: "scan", name: "Test scan", order: 0, talkgroups: ["group"] }],
      startup: { attach_talkgroups: [], raw_attach_groups: [], enabled_scanlists: [] },
      gateways: [{ id: "gateway", name: "Test gateway", order: 0, gateway_issi: 8000002, prefix: null }],
      contacts: [{ id: "contact", name: "Test contact", order: 0, callsign: null, target: { kind: "issi", issi: 100002 } }],
      duplex: {}, features: { home_display: { enabled: false, pid: 130 } }, legacy: { carrier_hints: [] },
    },
  };
}
export function largeFixtureDocument() {
  const document = fixtureDocument();
  document.codeplug.talkgroups.push(
    { id: "command", name: "Test command", order: 10, gssi: 102, folder: "work", class_of_usage_hint: null },
    { id: "operations", name: "Test operations", order: 20, gssi: 103, folder: "work", class_of_usage_hint: null },
  );
  for (let index = 1; index < 200; index++) {
    const label = String(index).padStart(3, "0");
    const folder = { id: `district-${label}`, name: `District ${label} operations and coordination`, order: index * 10 };
    document.codeplug.folders.push(folder);
    document.codeplug.talkgroups.push({ id: `district-group-${label}`, name: `District ${label} dispatch`, gssi: 1000 + index, folder: folder.id, order: 0, class_of_usage_hint: null });
  }
  return document;
}
export function fixtureStatus() {
  return {
    host_lifetime: "TEST_FIXTURE_NOT_RADIO",
    storage: { state: "ready", reason: null, heads: {} },
    engine: { state: "ready", generation: 1, reason: null, backend: "None", active: null, applying: null, runtime: null, calls: [], pending_originations: 0, restarts: 0 },
    controller: { held: true }, capabilities: {},
  };
}
export function fixtureHealth() {
  const unavailable = { value: null, reason: "Synthetic fixture has no RF or host measurements", age_ms: null };
  return {
    version: 1, host_lifetime: "TEST_FIXTURE_NOT_RADIO", host: { state: "running", uptime_ms: 120000 },
    storage: fixtureStatus().storage, engine: fixtureStatus().engine,
    measurements: { disk_free_bytes: unavailable, rss_bytes: unavailable, rx_sync: unavailable, rssi_dbfs: unavailable },
    recording: { dropped: 0, unknown_tail: true },
    tetra: { registration: null, reason: "Offline test fixture; no registration" },
  };
}
export function fixtureOperator() {
  return { version: 1, state: { selected_talkgroup: null, selected_contact: null, selected_folder: null, enabled_scanlists: [], manual_talkgroups: [], selection_mode: "automatic", resume_on_cold_boot: false } };
}
export const fixtureTime = { boot_id: "fixture-boot", monotonic_ms: 120, utc_ms: null, clock_quality: "unknown" };
export function fixtureMessages() {
  return [
    { id: "fixture-incoming", sequence: 1, version: 1, direction: "incoming", body: { peer: 100002, destination: null, group: false, mcc: null, mnc: null, pid: 0, payload: [65, 66, 67], bit_length: 24, observed: fixtureTime }, is_read: false, deleted: false, outbox: null },
    { id: "fixture-outgoing", sequence: 2, version: 1, direction: "outgoing", body: { peer: null, destination: 100002, group: false, mcc: null, mnc: null, pid: 0, payload: [0, 255], bit_length: 13, observed: fixtureTime }, is_read: true, deleted: false, outbox: { state: "unknown", updated: fixtureTime } },
  ];
}
export function fixtureCalls() {
  return [
    { id: "fixture-call", sequence: 3, version: 1, body: { direction: "incoming", kind: "group", peer: null, group: 101, started: fixtureTime, connected: null, ended: null, end_reason: null, interrupted: true, live_call_id: 1, engine_generation: "fixture-1" }, deleted: false },
  ];
}
export async function installStationFixture(page, name) {
  const document = largeFixtureDocument();
  const fixture = {
    requests: [], saved: document, revision: token(1), revisionNumber: 1, boot: token(1),
    staged: null, active: { revision: token(1), engine_loaded_revision: token(1), engine_fingerprint: "test-fingerprint", engine_generation: 1, initialized_ms: 10 },
    conflict: false, restart: false, busyApply: false, socket: null, expiredCursor: false, backups: [],
    messages: fixtureMessages(), calls: fixtureCalls(),
    sequence: 0,
  };
  fixture.messages.push({
    id: "fixture-unmatched-report", sequence: 3, version: 1, direction: "incoming", is_read: false, deleted: false, outbox: null,
    body: { peer: 100002, destination: null, group: false, mcc: null, mnc: null, pid: null, payload: [1, 2], bit_length: 16,
      observed: fixtureTime, kind: "unmatched_tlsds_report", sds_reference: 7, report_status: 2 },
  });
  const same = (left, right) => left.store_id === right.store_id && left.recovery_epoch === right.recovery_epoch && left.revision_id === right.revision_id;
  await page.routeWebSocket("**/ms", (socket) => {
    fixture.socket = socket;
    fixture.sequence = 0;
    fixture.notify = (event = "configuration") => socket.send(JSON.stringify({ type: "event", sequence: ++fixture.sequence, event, payload: {} }));
    socket.onMessage((raw) => {
      const request = JSON.parse(raw);
      fixture.requests.push(request);
      const send = (value) => socket.send(JSON.stringify(value));
      const status = () => { const result = fixtureStatus(); result.engine.active = fixture.active; return result; };
      if (request.type === "hello") {
        if (request.token !== "fixture-only-credential") { send({ type: "error", code: "unauthorized", message: "Synthetic rejected credential" }); return; }
        send({ type: "welcome", version: 1, session: `fixture-${name}`, host_lifetime: "TEST_FIXTURE_NOT_RADIO", roles: ["management"], capabilities: {}, max_message_bytes: 1048576, heartbeat_seconds: 5, timeout_seconds: 15 });
        send({ type: "snapshot", sequence: 0, status: status(), health: fixtureHealth() }); return;
      }
      let result;
      const error = (code, message, details) => send({ type: "response", id: request.id, error: { code, message, details } });
      switch (request.op) {
        case "host.status": result = status(); break;
        case "host.health": result = fixtureHealth(); break;
        case "operator.read": result = fixtureOperator(); break;
        case "config.read": result = { revision: fixture.revision, document: fixture.saved, boot_selected: fixture.boot, active: fixture.active, applying: null, last_good: token(1) }; break;
        case "config.validate": result = { valid: true, errors: [], warnings: [], engine_fingerprint: "test-fingerprint", restart_required: fixture.restart }; break;
        case "config.stage":
          if (fixture.conflict || !same(request.args.base_revision, fixture.revision)) { error("conflict", "Another test editor saved."); return; }
          fixture.staged = structuredClone(request.args.document);
          result = { stage_id: "fixture-stage", base_revision: request.args.base_revision, validation: { valid: true, errors: [], warnings: [], engine_fingerprint: "test-fingerprint", restart_required: fixture.restart }, diff: { changed_paths: ["codeplug.talkgroups"] }, restart_required: fixture.restart }; break;
        case "config.commit":
          if (!same(request.args.expected_revision, fixture.revision)) { error("conflict", "Saved head changed."); return; }
          fixture.saved = structuredClone(fixture.staged); fixture.revision = token(++fixture.revisionNumber);
          result = { revision: fixture.revision, document: fixture.saved }; break;
        case "config.apply":
          if (fixture.busyApply) { error("busy", "An active call prevents Apply."); return; }
          fixture.active = { ...fixture.active, revision: request.args.revision }; fixture.boot = request.args.revision;
          result = { revision: request.args.revision, operation_id: "test-apply", state: "active" }; break;
        case "history.page": {
          const rows = request.args.entity === "message" ? fixture.messages : fixture.calls;
          const start = request.args.after ? rows.findIndex((row) => row.id === request.args.after.id) + 1 : 0;
          const records = rows.slice(start, start + 1);
          result = { records, boundary: { store_id: "test-store", recovery_epoch: "test-epoch", entity: request.args.entity, max_sequence: 3, journal_high_water: 3 },
            next: start + 1 < rows.length ? { sequence: records[0].sequence, id: records[0].id } : null }; break;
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
        case "maintenance.import":
          if (!same(request.args.base_revision, fixture.revision)) { error("conflict", "Saved head changed."); return; }
          result = { stage_id: "fixture-import", base_revision: request.args.base_revision, document: request.args.document,
            validation: { valid: true, errors: [], warnings: [] }, diff: { changed_paths: ["codeplug.contacts"] }, restart_required: false, import_warnings: [] }; break;
        case "maintenance.backup":
          fixture.backups.push({ id: "test-backup", bytes: 102400 }); result = fixture.backups[0]; break;
        case "maintenance.list_backups": result = { backups: fixture.backups }; break;
        default: error("unsupported", `No synthetic test handler for ${request.op}`); return;
      }
      send({ type: "response", id: request.id, result });
      if (request.op === "config.commit" || request.op === "config.apply") fixture.notify(request.op === "config.commit" ? "configuration" : "engine");
    });
  });
  return fixture;
}

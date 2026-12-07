// Synthetic test data only. Production code never imports this module.
export const token = (id = 1) => ({ store_id: "test-store", recovery_epoch: "test-epoch", revision_id: `test-revision-${id}` });
export function fixtureDocument() {
  return {
    schema_version: 2,
    subscriber: {
      issi: 100001, subscriber_class: 1,
      registration: { class_of_ms: 1572960, initial_class_of_ms: false, initial_ssi: false, initial_mni: false, initial_groups: false, request_to_append_la: false, energy_saving_mode: null },
    },
    legacy_seeds: { initial_downlink_hz: null, initial_uplink_hz: null, cell: { main_carrier: 0, band: 0, offset_hz: 0, duplex_index: 0, custom_duplex_spacing: null, reverse_operation: false, location_area: 0, colour_code: 0 } },
    codeplug: {
      id: "test-codeplug", home_network: "home",
      networks: [{ id: "home", name: "Test network", order: 0, mcc: 901, mnc: 9999, priority_hint: 0, duplex: {} }],
      folders: [{ id: "work", name: "Test folder", order: 0 }],
      talkgroups: [{ id: "group", name: "Test group", order: 0, gssi: 101, folder: "work", class_of_usage_hint: null }],
      frequency_lists: [{ id: "primary", name: "Test frequencies", order: 0, dwell_ms_hint: 1000, source: { kind: "list", frequencies_hz: [439825000, 439850000] } }],
      acquisition: ["primary"],
      scanlists: [{ id: "scan", name: "Test scan", order: 0, talkgroups: ["group"] }],
      startup: { attach_talkgroups: [], raw_attach_groups: [], enabled_scanlists: [],
        choice: { mode: "programmed", home: { talkgroup: null, folder: null, scanlist: null } } },
      gateways: [{ id: "gateway", name: "Test gateway", order: 0, gateway_issi: 8000002, prefix: null }],
      features: { home_display: { enabled: false, pid: 130 } }, legacy: { carrier_hints: [] },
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
    hardware: { configured: true, device: { backend: "None", soapysdr: null }, reason: null },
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
  return { version: 1, state: { selected_talkgroup: null, selected_contact: null, selected_folder: null, enabled_scanlists: [], manual_talkgroups: [], selection_mode: "automatic" } };
}
export function fixtureContacts() {
  return [
    { contact: { id: "contact", name: "Test contact", callsign: null, target: { kind: "issi", issi: 100002 } }, version: 1 },
    { contact: { id: "external", name: "Desk number", callsign: null, target: { kind: "external", gateway: "gateway", number: "1234" } }, version: 1 },
    { contact: { id: "unavailable", name: "Old gateway contact", callsign: null, target: { kind: "external", gateway: "removed", number: "5678" } }, version: 1 },
  ];
}
export const fixtureTime = { boot_id: "fixture-boot", monotonic_ms: 120, utc_ms: null, clock_quality: "unknown" };
export function fixtureMessages() {
  return [
    { id: "fixture-incoming", sequence: 1, version: 1, direction: "incoming", body: { kind: "sds_tl", delivery_report_request: "ReceivedAndConsumed", sds_reference: 7, peer: 100002, destination: null, group: false, mcc: null, mnc: null, pid: 130, payload: [65, 66, 67], bit_length: 24, observed: fixtureTime }, is_read: false, deleted: false, outbox: null },
    { id: "fixture-outgoing", sequence: 2, version: 1, direction: "outgoing", body: { kind: "sds_tl", delivery_report_request: "ReceivedAndConsumed", peer: null, destination: 100002, group: false, mcc: null, mnc: null, pid: 130, payload: [0, 255], bit_length: 13, observed: fixtureTime }, is_read: true, deleted: false, outbox: { state: "unknown", updated: fixtureTime } },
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
    staged: null, active: { revision: token(1), operation_id: "fixture-boot", engine_generation: 1 },
    conflict: false, restart: false, busyApply: false, socket: null, expiredCursor: false, backups: [],
    messages: fixtureMessages(), calls: fixtureCalls(),
    sequence: 0,
    storageFault: false, engineWarnings: [],
    allowInitialize: false, engineStopped: false,
    keyAllowed: false, keyFailOnce: false, keyUnknownOnce: false,
    keyRecord: { format_version: 1, generation: 1, configured: false, enabled: false, last_operation: null, last_operation_kind: null },
    contacts: new Map(fixtureContacts().map((record) => [record.contact.id, record])),
    contactVersion: 100, // Gaps catch clients that guess the next row version.
    contactScope: { store_id: "test-store", recovery_epoch: "test-epoch" },
    documents: new Map([[token(1).revision_id, structuredClone(document)]]),
    operator: fixtureOperator(),
  };
  fixture.messages.push({
    id: "fixture-unmatched-report", sequence: 3, version: 1, direction: "incoming", is_read: false, deleted: false, outbox: null,
    body: { peer: 100002, destination: null, group: false, mcc: null, mnc: null, pid: null, payload: [1, 2], bit_length: 16,
      observed: fixtureTime, kind: "unmatched_tlsds_report", sds_reference: 7, report_status: 2 },
  });
  const same = (left, right) => left.store_id === right.store_id && left.recovery_epoch === right.recovery_epoch && left.revision_id === right.revision_id;
  await page.route("**/health", (route) => route.fulfill({
    status: 200, contentType: "application/json",
    body: JSON.stringify({ service: "magentastation-host", alive: true, authentication_required: !fixture.openAccess }),
  }));
  await page.routeWebSocket("**/ms", (socket) => {
    fixture.socket = socket;
    fixture.sequence = 0;
    fixture.notify = (event = "configuration", payload = {}) => socket.send(JSON.stringify({ type: "event", sequence: ++fixture.sequence, event, payload }));
    socket.onMessage((raw) => {
      const request = JSON.parse(raw);
      fixture.requests.push(request);
      const send = (value) => socket.send(JSON.stringify(value));
      const status = () => {
        const result = fixtureStatus(); result.engine.active = fixture.active; result.engine.warnings = fixture.engineWarnings;
        if (fixture.engineStopped) result.engine.state = "stopped";
        if (fixture.storageFault) {
          result.storage = { state: "unavailable", reason: "Test store failed integrity validation", heads: null };
          result.engine.state = "stopped"; result.engine.active = null; result.engine.reason = "Storage unavailable";
        }
        return result;
      };
      if (request.type === "hello") {
        if (!fixture.openAccess && request.token !== "fixture-only-credential") { send({ type: "error", code: "unauthorized", message: "Synthetic rejected credential" }); return; }
        const welcome = () => {
          send({ type: "welcome", version: 1, session: `fixture-${name}`, host_lifetime: "TEST_FIXTURE_NOT_RADIO", roles: ["management"], capabilities: {}, max_message_bytes: 1048576, heartbeat_seconds: 5, timeout_seconds: 15 });
          send({ type: "snapshot", sequence: 0, status: status(), health: fixtureHealth() });
        };
        if (fixture.pauseHello) fixture.resumeHello = welcome;
        else welcome();
        return;
      }
      let result;
      const error = (code, message, details) => send({ type: "response", id: request.id, error: { code, message, details } });
      const currentScope = (scope) => scope?.store_id === fixture.contactScope.store_id && scope?.recovery_epoch === fixture.contactScope.recovery_epoch;
      const contactRoute = (contact) => {
        const program = fixture.documents.get((fixture.active?.revision || fixture.boot).revision_id);
        return contact.target.kind === "external" && !program?.codeplug.gateways.some((gateway) => gateway.id === contact.target.gateway)
          ? { code: "route_unavailable", message: "The active setup does not have this gateway." } : null;
      };
      switch (request.op) {
        case "radio.key.status": result = {
          configured_on_host: true, commissioning_allowed: fixture.keyAllowed, secure_commissioning: false,
          engine_stopped: fixture.engineStopped, scope: { host_lifetime: "TEST_FIXTURE_NOT_RADIO", generation: fixture.keyRecord.generation },
          identity: { issi: 100001, mcc: 901, mnc: 9999 }, record: fixture.keyRecord,
          reason: fixture.keyAllowed ? null : "Key provisioning requires authenticated HTTPS or an explicit trusted-private-link host option.",
        }; break;
        case "radio.key.import":
        case "radio.key.generate":
        case "radio.key.set_enabled": {
          if (!fixture.keyAllowed || !request.args.acknowledge_insecure_provisioning) { error("forbidden", "Synthetic commissioning blocked"); return; }
          if (!fixture.engineStopped) { error("busy", "Synthetic engine not stopped"); return; }
          if (fixture.keyFailOnce) { fixture.keyFailOnce = false; error("key_store_unavailable", "Synthetic key commit failed; current key unchanged"); return; }
          if (request.args.scope.generation !== fixture.keyRecord.generation) { error("conflict", "Synthetic key version changed"); return; }
          const enabled = request.op === "radio.key.set_enabled";
          fixture.keyRecord = { ...fixture.keyRecord, generation: fixture.keyRecord.generation + 1,
            configured: true, enabled: enabled && request.args.enabled, last_operation: request.args.operation_id,
            last_operation_kind: enabled ? "enable" : request.op === "radio.key.generate" ? "generate" : "import" };
          if (fixture.keyUnknownOnce) { fixture.keyUnknownOnce = false; error("key_commit_unknown", "Synthetic commit outcome unknown"); return; }
          result = { saved: true, metadata: fixture.keyRecord, replayed: false, requires_engine_start: true };
          if (request.op === "radio.key.generate") result.generated_key = "0123456789abcdef0123456789abcdef";
          break;
        }
        case "host.status": result = status(); break;
        case "host.health": result = fixtureHealth(); result.storage = status().storage; result.engine = status().engine; break;
        case "host.bootstrap": result = { schema_version: 1, bind: "127.0.0.1", port: 9100, editor_enabled: true, authentication_configured: true, tls_configured: false, hardware: fixtureStatus().hardware }; break;
        case "store.initialize":
          if (!fixture.allowInitialize) { error("conflict", "Existing files are never replaced."); return; }
          fixture.saved = structuredClone(request.args.document); fixture.revision = token(++fixture.revisionNumber);
          fixture.documents.set(fixture.revision.revision_id, structuredClone(fixture.saved));
          fixture.boot = fixture.revision; fixture.storageFault = false; fixture.engineStopped = true; fixture.active = null; fixture.allowInitialize = false;
          result = { heads: { saved: fixture.revision, boot_selected: fixture.boot }, requires_engine_start: true }; break;
        case "operator.read": result = fixture.operator; break;
        case "config.read":
          if (fixture.storageFault) { error("store_unavailable", "Test store failed integrity validation"); return; }
          result = { revision: request.args.revision || fixture.revision,
            document: request.args.revision ? fixture.documents.get(request.args.revision.revision_id) : fixture.saved,
            boot_selected: fixture.boot, active: fixture.active, applying: null, last_good: token(1) }; break;
        case "config.validate": result = { valid: true, errors: [], warnings: [], restart_required: fixture.restart }; break;
        case "config.stage":
          if (fixture.conflict || !same(request.args.base_revision, fixture.revision)) { error("conflict", "Another test editor saved."); return; }
          fixture.staged = structuredClone(request.args.document);
          result = { stage_id: "fixture-stage", base_revision: request.args.base_revision, validation: { valid: true, errors: [], warnings: [], restart_required: fixture.restart }, diff: { changed_paths: ["codeplug.talkgroups"] }, restart_required: fixture.restart }; break;
        case "config.commit":
          if (!same(request.args.expected_revision, fixture.revision)) { error("conflict", "Saved head changed."); return; }
          fixture.saved = structuredClone(fixture.staged); fixture.revision = token(++fixture.revisionNumber);
          fixture.documents.set(fixture.revision.revision_id, structuredClone(fixture.saved));
          result = { revision: fixture.revision, document: fixture.saved }; break;
        case "config.apply":
          if (fixture.busyApply) { error("busy", "An active call prevents Apply."); return; }
          fixture.active = { ...fixture.active, revision: request.args.revision }; fixture.boot = request.args.revision;
          result = { revision: request.args.revision, operation_id: "test-apply", state: "active" }; break;
        case "contacts.list": {
          if (request.args.scope && !currentScope(request.args.scope)) { error("conflict", "Address book was restored."); return; }
          const records = [...fixture.contacts.values()].sort((a, b) => a.contact.id.localeCompare(b.contact.id));
          const start = request.args.after ? records.findIndex((record) => record.contact.id === request.args.after) + 1 : 0;
          const rows = records.slice(start, start + Math.min(request.args.limit || 100, 2));
          result = { scope: fixture.contactScope, contacts: rows.map((record) => ({ ...record, route_error: contactRoute(record.contact) })),
            next: start + rows.length < records.length ? rows.at(-1).contact.id : null }; break;
        }
        case "contacts.get": {
          const record = fixture.contacts.get(request.args.id);
          if (!record) { error("invalid_request", "Contact no longer exists."); return; }
          result = { ...record, route_error: contactRoute(record.contact) }; break;
        }
        case "contacts.save": {
          const { contact, expected_version: expected } = request.args;
          const record = fixture.contacts.get(contact.id);
          const currentVersion = record?.version || 0;
          if (!currentScope(request.args.scope) || currentVersion !== expected) { error("conflict", "Contact version changed."); return; }
          const route = contactRoute(contact);
          if (route) { error(route.code, route.message); return; }
          fixture.contactVersion += 7;
          result = { contact: structuredClone(contact), version: fixture.contactVersion, route_error: null };
          fixture.contacts.set(contact.id, structuredClone(result)); break;
        }
        case "contacts.delete": {
          const record = fixture.contacts.get(request.args.id);
          if (!currentScope(request.args.scope) || !record || record.version !== request.args.expected_version) { error("conflict", "Contact version changed."); return; }
          fixture.contacts.delete(record.contact.id);
          fixture.contactVersion += 7;
          if (fixture.operator.state.selected_contact === record.contact.id) {
            fixture.operator.state.selected_contact = null; fixture.operator.version++;
          }
          result = { scope: fixture.contactScope, id: record.contact.id, version: fixture.contactVersion, deleted: true }; break;
        }
        case "history.page": {
          const all = request.args.entity === "message" ? fixture.messages : fixture.calls;
          const maxSequence = Math.max(0, ...all.map((row) => row.sequence));
          const boundary = request.args.boundary || { store_id: "test-store", recovery_epoch: "test-epoch", entity: request.args.entity,
            max_sequence: maxSequence, journal_high_water: Math.max(maxSequence, ...(fixture.historyEntries || []).map((entry) => entry.sequence)) };
          const rows = all.filter((row) => row.sequence <= boundary.max_sequence);
          const start = request.args.after ? rows.findIndex((row) => row.id === request.args.after.id) + 1 : 0;
          const records = rows.slice(start, start + 1);
          result = { records, boundary,
            next: start + 1 < rows.length ? { sequence: records[0].sequence, id: records[0].id } : null }; break;
        }
        case "history.changes": {
          if (fixture.expiredCursor) { error("resync_required", "Synthetic expired cursor"); return; }
          const entries = (fixture.historyEntries || []).filter((entry) => entry.sequence > request.args.cursor.sequence);
          result = { entries, next: { ...request.args.cursor, sequence: entries.at(-1)?.sequence || request.args.cursor.sequence },
            has_more: false, lower_cursor: request.args.cursor, head_cursor: request.args.cursor }; break;
        }
        case "history.get": {
          const rows = request.args.entity === "message" ? fixture.messages : fixture.calls;
          result = rows.find((row) => row.id === request.args.id);
          if (!result) { error("not_found", "Synthetic missing history row"); return; }
          break;
        }
        case "history.read": {
          const row = fixture.messages.find((row) => row.id === request.args.id);
          if (request.args.expected_version !== row.version) { error("conflict", "Version changed"); return; }
          row.is_read = request.args.is_read;
          if (row.is_read && !row.read_receipt && ["Consumed", "ReceivedAndConsumed"].includes(row.body?.delivery_report_request)) {
            row.read_receipt = { state: "queued", engine_generation: null, local_handle: null, reason: null };
          }
          row.version++; result = row; break;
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
          {
            const old = request.args.document;
            const migrated = request.args.format === "station_v1_json" || request.args.format === "codeplug_v1_json";
            let imported = structuredClone(old);
            if (migrated) {
              const cp = structuredClone(old.codeplug);
              for (const network of cp.networks) network.duplex = structuredClone(cp.duplex || {});
              delete cp.duplex;
              cp.startup.choice = { mode: "programmed", home: { talkgroup: null, folder: null, scanlist: null } };
              imported = { schema_version: 2, subscriber: old.subscriber || fixture.saved.subscriber,
                legacy_seeds: old.legacy_seeds || fixture.saved.legacy_seeds, codeplug: cp };
            }
            const contacts = (imported.codeplug.contacts || []).map(({ order, ...contact }) => contact);
            delete imported.codeplug.contacts;
            result = { stage_id: "fixture-import", base_revision: request.args.base_revision, document: imported, contacts,
              validation: { valid: true, errors: [], warnings: [] }, diff: { changed_paths: ["codeplug"] }, restart_required: false,
              import_warnings: migrated ? ["Test migration: global duplex copied to each network; hardware not installed."] : [],
              host_device: migrated ? old.device || null : null };
          } break;
        case "maintenance.backup":
          fixture.backups.push({ id: "test-backup", bytes: 102400 }); result = fixture.backups[0]; break;
        case "maintenance.list_backups": result = { backups: fixture.backups }; break;
        default: error("unsupported", `No synthetic test handler for ${request.op}`); return;
      }
      send({ type: "response", id: request.id, result });
      if (request.op === "config.commit" || request.op === "config.apply") fixture.notify(request.op === "config.commit" ? "configuration" : "engine");
      if (request.op === "contacts.save" || request.op === "contacts.delete") fixture.notify("contacts.changed", {
        scope: fixture.contactScope, id: result.contact?.id || result.id, version: result.version, deleted: !!result.deleted,
      });
    });
  });
  return fixture;
}

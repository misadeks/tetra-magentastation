import { StationApi, StationError, explainError, writeConfiguration } from "./api.js";
import { AddressBook } from "./contacts.js";
import {
  Draft, clone, domains, getPath, setPath, recordFields, singletonFields,
  newRecord, ordered, referencesTo, parseField, sameRevision, revisionLabel, revisionDetail,
  sameDocument, folderMembers, moveTalkgroups, placeTalkgroups, reorderTalkgroups, removeFolderKeepingTalkgroups,
  DOCUMENT_VERSION, startupHome, setStartupMode, referenceOptions, randomUuid,
} from "./model.js";

const $ = (selector) => document.querySelector(selector);
const api = new StationApi();
const draft = new Draft();
const state = {
  area: "programming", domain: "talkgroups", connected: false, locked: true, openAccess: false,
  status: null, health: null, saved: null, loading: false, busy: false,
  fieldErrors: new Map(), rawValues: new Map(), serverErrors: [],
  historyKind: "messages", history: null, historyCursor: null,
  historyLoading: false, historyStale: false, historyNeedsSnapshot: false, historyInvalid: false, backups: null,
  operator: null,
  statusObservedAt: null, healthObservedAt: null,
  selections: new Map(), filters: new Map(),
  applyWatch: null,
  folderId: undefined, folderSearch: "", groupSearch: "", groupSelection: new Set(), groupLimit: 100,
  editingGroup: null, undo: [], writeUncertain: false, refreshQueued: false, lastPlan: null,
  acknowledgedWrite: null, folderInitialized: false,
  registrationOpen: false,
  lastWrittenRevision: null,
  bootstrap: null,
  radioKey: null, radioKeyError: null, radioKeyUncertain: false,
};
let radioKeyInput;
let radioKeyDialog;
let fieldId = 0;
let refreshTimer = null;
let refreshInFlight = false;
const sectionMedia = window.matchMedia("(max-width: 900px)");
let returnSectionFocus = true;
let focusSectionContent = false;
const addressBook = new AddressBook(api, {
  el, button, heading, notice, empty, notify: setNotice, confirm: confirmAction, download: downloadJson,
  active: () => !state.locked && state.area === "programming" && state.domain === "contacts",
  busy: () => state.busy,
  render: () => render(),
  program: () => activeState()?.revision || state.saved?.boot_selected || null,
});

function focusMainContent() {
  $("#main").focus({ preventScroll: true });
  $("#main").scrollTop = 0;
}
function closeSections(returnFocus = true) {
  returnSectionFocus = returnFocus;
  const drawer = $("#section-drawer");
  if (drawer.open) drawer.close();
  $("#section-toggle").setAttribute("aria-expanded", "false");
}
function syncSectionNavigation() {
  const sidebar = $("#section-sidebar");
  const toggle = $("#section-toggle");
  const menu = $("#section-menu");
  $("#program-actions").hidden = state.locked || state.area !== "programming" || ["contacts", "device"].includes(state.domain);
  sidebar.hidden = state.locked || sectionMedia.matches;
  toggle.hidden = state.locked || !sectionMedia.matches;
  const destination = sectionMedia.matches ? $("#section-drawer-content") : sidebar;
  if (!sectionMedia.matches) closeSections(false);
  if (menu.parentElement !== destination) destination.append(menu);
  if (state.locked) closeSections(false);
}

function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (name === "className") node.className = value;
    else if (name === "text") node.textContent = value;
    else if (name.startsWith("on")) node.addEventListener(name.slice(2).toLowerCase(), value);
    else if (["checked", "disabled", "readOnly", "draggable"].includes(name)) node[name] = value;
    else node.setAttribute(name, value === true ? "" : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child === null || child === undefined || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

function button(text, onClick, attrs = {}) {
  return el("button", { type: "button", ...attrs, onClick }, text);
}
function announce(message) { $("#announcer").textContent = message; }
function notice(message, kind = "", actions = []) {
  return el("div", { className: `notice ${kind}`, role: kind === "error" ? "alert" : "status" },
    el("p", {}, message), actions.length ? el("div", { className: "actions" }, actions) : null);
}
function setNotice(message = "", kind = "") {
  const target = $("#global-notice");
  target.hidden = !message;
  target.className = `notice ${kind}`;
  target.setAttribute("role", kind === "error" ? "alert" : "status");
  target.textContent = message;
}
function showError(error) {
  if (["conflict", "timeout", "disconnected"].includes(error.code)) draft.stage = null;
  if (error.details?.validation) {
    draft.validation = error.details.validation;
    state.serverErrors = error.details.validation.errors || [];
    render();
  }
  if (["timeout", "disconnected"].includes(error.code) && ["commit", "apply"].includes(error.phase)) state.writeUncertain = true;
  const prefix = error.savedRevision ? ["timeout", "disconnected"].includes(error.code)
    ? "Saved. Activation outcome is uncertain; refresh station state before retrying. "
    : "Saved, not active. " : "";
  setNotice(prefix + explainError(error), "error");
  announce("Operation failed. Your local draft has not been discarded.");
}
function heading(title, description, actions = []) {
  return el("div", { className: "section-heading" },
    el("div", {}, el("h1", {}, title), description ? el("p", {}, description) : null),
    actions.length ? el("div", { className: "actions" }, actions) : null);
}
function surface(title, description, children, actions = [], className = "") {
  return el("section", { className: `surface ${className}` },
    el("div", { className: "surface-heading" },
      el("div", {}, el("h2", {}, title), description ? el("p", {}, description) : null),
      actions), children);
}
function loading(message) {
  return el("div", { className: "surface loading", role: "status" }, el("p", {}, message),
    el("div", { className: "skeleton" }), el("div", { className: "skeleton" }), el("div", { className: "skeleton" }));
}
function empty(title, description, actions = []) {
  return el("div", { className: "empty" }, el("h3", {}, title), el("p", {}, description),
    actions.length ? el("div", { className: "actions" }, actions) : null);
}
function labelize(value) {
  return String(value).replaceAll("_", " ").replace(/^\w/, (letter) => letter.toUpperCase());
}
function display(value) {
  if (value === null || value === undefined) return "Unavailable";
  if (typeof value === "boolean") return value ? "Yes" : "No";
  return String(value);
}
function facts(rows) {
  const list = el("dl", { className: "facts" });
  for (const [name, value, detail] of rows) {
    list.append(el("dt", {}, name), el("dd", {},
      el("span", { className: "status-value" }, display(value)),
      detail ? el("span", { className: "status-detail" }, detail) : null));
  }
  return list;
}
function revisionNode(revision) {
  return el("span", { className: "mono", title: revisionDetail(revision) }, revisionLabel(revision));
}
function activeState() {
  return state.connected && state.status?.engine?.state === "ready" ? state.status.engine.active : null;
}
function activationNotice(target) {
  return sameRevision(state.saved?.revision, target) ? "Saved and active. Network registration is a separate state."
    : "Your acknowledged saved revision is active. Another saved revision exists; read it explicitly before editing.";
}
function measurement(value, unit, format = (n) => n) {
  const age = value?.age_ms === null || value?.age_ms === undefined ? null
    : value.age_ms + (state.healthObservedAt ? Date.now() - state.healthObservedAt : 0);
  return value?.value !== null && value?.value !== undefined
    ? [format(value.value) + unit, age === null ? "Observation age unavailable" : `Observed ${Math.max(0, Math.round(age))} ms ago`]
    : ["Unavailable", value?.reason || "Not reported by the station"];
}
function readableBytes(value) {
  if (value < 1024) return `${value} B`;
  if (value < 1048576) return `${(value / 1024).toFixed(1)} KiB`;
  if (value < 1073741824) return `${(value / 1048576).toFixed(1)} MiB`;
  return `${(value / 1073741824).toFixed(1)} GiB`;
}
function confirmAction(title, body, accept = "Confirm", danger = false) {
  const dialog = $("#confirmation");
  dialog.returnValue = "cancel";
  $("#confirmation-title").textContent = title;
  $("#confirmation-body").textContent = body;
  $("#confirmation-accept").textContent = accept;
  $("#confirmation-accept").className = danger ? "danger" : "primary";
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "confirm"), { once: true });
    dialog.showModal();
  });
}
async function operation(work, { draftWrite = false, preserveNotice = false } = {}) {
  if (state.busy) return;
  state.busy = true;
  if (!preserveNotice) setNotice();
  updateActions();
  try { await work(); }
  catch (error) {
    if (error.savedRevision) showError(error);
    else if (error.code === "conflict" && draftWrite && error.phase !== "apply") {
      draft.conflict = true; draft.stage = null; setNotice(); render();
      announce("Configuration conflict. Your draft is preserved and cannot overwrite the saved revision.");
    } else if (error.code === "conflict") {
      setNotice("The shared station record changed. Refresh its current version before trying again; no overwrite was made.", "error");
    } else showError(error);
  }
  finally {
    state.busy = false; updateActions();
    if (state.refreshQueued) { state.refreshQueued = false; scheduleRefresh(); }
  }
}
function updateActions() {
  if (!state.locked && state.area === "programming" && state.domain === "contacts") { addressBook.syncControls(); return; }
  for (const control of document.querySelectorAll("#content input, #content select, #content textarea")) {
    control.disabled = state.busy;
  }
  for (const control of document.querySelectorAll("#content button")) {
    if (state.busy) {
      if (!control.hasAttribute("data-was-disabled")) control.dataset.wasDisabled = String(control.disabled);
      control.disabled = true;
    } else if (control.hasAttribute("data-was-disabled")) {
      control.disabled = control.dataset.wasDisabled === "true";
      delete control.dataset.wasDisabled;
    }
  }
  for (const control of document.querySelectorAll("[data-online]")) {
    control.disabled = !state.connected || state.busy || control.hasAttribute("data-history-mutation") && state.historyInvalid;
  }
  for (const control of document.querySelectorAll("[data-radio-key]")) {
    control.disabled = !state.connected || state.busy || state.radioKeyUncertain || !state.radioKey?.commissioning_allowed
      || state.status?.engine?.state !== "stopped"
      || control.hasAttribute("data-key-required") && !state.radioKey?.record?.configured;
  }
  for (const control of document.querySelectorAll("[data-save]")) {
    control.disabled = !state.connected || state.busy || !draft.stage || draft.conflict || state.fieldErrors.size > 0;
  }
  for (const control of document.querySelectorAll("[data-stage]")) {
    control.disabled = !state.connected || state.busy || !draft.dirty || draft.conflict || state.fieldErrors.size > 0;
  }
  for (const control of document.querySelectorAll("[data-apply]")) {
    const activeMatches = sameRevision(state.saved?.revision, activeState()?.revision);
    const bootMatches = sameRevision(state.saved?.revision, state.saved?.boot_selected);
    control.disabled = !state.connected || state.busy || !state.saved || activeMatches && bootMatches;
    control.textContent = `${activeMatches && !bootMatches ? "Select saved for boot" : "Apply saved"}${state.saved ? ` · ${revisionLabel(state.saved.revision).slice(0, 12)}` : ""}`;
    control.title = state.saved ? `Explicit target: ${revisionLabel(state.saved.revision)}. Unsaved draft edits are not included.` : "No saved target is available";
    control.className = activeMatches ? "" : "primary";
  }
  for (const control of document.querySelectorAll("[data-write]")) {
    const target = state.acknowledgedWrite?.revision || draft.base;
    const activeMatches = sameRevision(target, activeState()?.revision);
    const bootMatches = sameRevision(target, state.saved?.boot_selected);
    const applying = state.status?.engine?.applying || state.saved?.applying;
    control.disabled = !state.connected || state.busy || !draft.document || draft.conflict || state.writeUncertain ||
      state.fieldErrors.size > 0 || !draft.dirty && (activeMatches && bootMatches || sameRevision(applying?.revision, target));
    control.textContent = state.busy ? "Working…" : !draft.dirty && sameRevision(applying?.revision, target) ? "Applying…" : "Write to station";
  }
  for (const control of document.querySelectorAll("[data-undo]")) control.disabled = state.busy || !state.undo.length;
  for (const control of document.querySelectorAll("[data-save-only]")) control.disabled = !state.connected || state.busy || !draft.dirty || draft.conflict || state.fieldErrors.size > 0;
  for (const control of document.querySelectorAll("[data-draft-state]")) {
    control.textContent = draft.conflict ? "Conflict · draft preserved" : state.fieldErrors.size ? `${state.fieldErrors.size} invalid fields`
      : draft.dirty ? "Unsaved changes" : "No local changes";
  }
  const status = $("#draft-status");
  if (status) {
    status.textContent = draft.conflict ? "Conflict · draft preserved" : state.fieldErrors.size ? "Invalid fields · draft not saved"
      : draft.stage ? "Validated · ready to save" : draft.dirty ? "Unsaved local draft" : "Saved · no local changes";
    status.className = `badge ${draft.conflict || state.fieldErrors.size ? "error" : draft.dirty ? "warning" : ""}`;
  }
  const review = $("#stage-review");
  if (review && !draft.stage) review.remove();
  const issues = $("#client-issues");
  if (issues) {
    const signature = JSON.stringify([...state.fieldErrors]);
    if (issues.dataset.signature !== signature) {
      issues.dataset.signature = signature;
      issues.replaceChildren();
      if (state.fieldErrors.size) {
        const list = el("ul", {});
        for (const [key, message] of state.fieldErrors) {
          let path = key;
          let label = key;
          for (const domain of domains.filter((item) => item.singular)) {
            const records = draft.document.codeplug[domain.id];
            const index = records.findIndex((record) => key.startsWith(`${domain.id}:${record.id}.`));
            if (index >= 0) {
              const record = records[index];
              const field = key.slice(`${domain.id}:${record.id}.`.length);
              path = `codeplug.${domain.id}[${index}].${field}`;
              label = `${domain.title} / ${record.name || record.id} / ${labelize(field)}`;
              break;
            }
          }
          list.append(el("li", {}, button(`${label}: ${message}`, () => jumpToField(path), { className: "text-button" })));
        }
        issues.append(el("div", { className: "notice error" },
          el("p", {}, `${state.fieldErrors.size} ${state.fieldErrors.size === 1 ? "field needs" : "fields need"} attention before Write.`), list));
      }
    }
  }
}
function changed() {
  draft.changed();
  state.serverErrors = [];
  state.lastPlan = null;
  updateActions();
}
function remember() {
  const snapshot = { document: clone(draft.document), raw: new Map(state.rawValues), errors: new Map(state.fieldErrors) };
  const previous = state.undo.at(-1);
  if (previous && sameDocument(previous.document, snapshot.document) && JSON.stringify([...previous.raw]) === JSON.stringify([...snapshot.raw])) return;
  state.undo.push(snapshot);
  if (state.undo.length > 8) state.undo.shift();
  updateActions();
}
function undoEdit() {
  const snapshot = state.undo.pop();
  if (!snapshot) return;
  draft.document = snapshot.document; state.rawValues = snapshot.raw; state.fieldErrors = snapshot.errors;
  if (typeof state.folderId === "string" && !draft.document.codeplug.folders.some((folder) => folder.id === state.folderId)) state.folderId = undefined;
  state.groupSelection.clear(); changed(); render();
}
async function readSaved({ replace = false } = {}) {
  const result = await api.request("config.read");
  state.saved = result;
  if (!replace && draft.base && (draft.base.store_id !== result.revision.store_id || draft.base.recovery_epoch !== result.revision.recovery_epoch)) {
    addressBook.scopeChanged = !!addressBook.scope;
    draft.conflict = true; draft.stage = null; state.acknowledgedWrite = null;
    state.lastPlan = null;
    state.historyInvalid = true; state.historyStale = true;
    setNotice("The station store was replaced or restored. Your draft is preserved. Export it, then explicitly reload the saved configuration and reset history.", "warning");
    return result;
  }
  const pendingWrite = state.acknowledgedWrite && !sameRevision(state.acknowledgedWrite.revision, activeState()?.revision);
  const recoveredSave = state.busy && state.writeUncertain && draft.document && !state.fieldErrors.size && sameDocument(draft.document, result.document);
  if (!draft.document || replace || recoveredSave) {
    draft.load(result);
    state.fieldErrors.clear();
    state.rawValues.clear();
    state.serverErrors = [];
    state.undo = [];
    state.writeUncertain = false;
    if (replace) state.acknowledgedWrite = null;
    if (replace) state.lastPlan = null;
    if (recoveredSave) state.acknowledgedWrite = { revision: clone(result.revision), document: clone(result.document) };
    if (!state.folderInitialized) {
      state.folderId = ordered(result.document.codeplug.folders)[0]?.id ?? null; state.folderInitialized = true;
    }
  } else if (!sameRevision(draft.base, result.revision) && (!pendingWrite || draft.dirty || state.fieldErrors.size)) {
    draft.conflict = true;
    draft.stage = null;
  }
  return result;
}
async function refreshStation({ config = true, operator = true } = {}) {
  if (!state.connected || refreshInFlight) return;
  refreshInFlight = true;
  const reads = [
    api.request("host.status").then((value) => { state.status = value; state.statusObservedAt = Date.now(); }),
    api.request("host.health").then((value) => { state.health = value; state.healthObservedAt = Date.now(); }),
    api.request("host.bootstrap").then((value) => { state.bootstrap = value; }),
  ];
  if (operator) reads.push(api.request("operator.read").then((value) => { state.operator = value; }));
  if (config) reads.push(readSaved());
  if (state.area === "maintenance") reads.push(refreshRadioKeyStatus());
  const results = await Promise.allSettled(reads);
  refreshInFlight = false;
  for (const result of results) if (result.status === "rejected") showError(result.reason);
  return results.every((result) => result.status === "fulfilled");
}
function scheduleRefresh(event) {
  if (event === "contacts.changed") return;
  if (event === "history") {
    state.historyStale = true;
    if (state.area === "history" && !state.busy) render();
  }
  if (state.busy) { state.refreshQueued = true; return; }
  if (refreshTimer) return;
  refreshTimer = setTimeout(async () => {
    refreshTimer = null;
    await refreshStation();
    addressBook.programChanged(event === "configuration");
    if (state.applyWatch) {
      if (sameRevision(activeState()?.revision, state.applyWatch.revision)) {
        const target = state.applyWatch.revision;
        state.lastWrittenRevision = target;
        state.acknowledgedWrite = null;
        state.applyWatch = null;
        state.writeUncertain = false;
        setNotice(activationNotice(target), "success");
      } else if (state.status?.engine?.state === "fault") {
        state.applyWatch = null;
        setNotice(`Apply failed: ${state.status.engine.reason || "engine initialization failed"}. Management and the saved revision remain available.`, "error");
      }
    }
    if (state.area === "overview") render();
    else if (state.area === "history" && state.historyCursor && !state.historyInvalid && !state.historyLoading && state.historyStale) {
      await checkHistoryChanges(true);
    }
    else {
      updateActions();
      if (draft.conflict && state.area === "programming") {
        const writtenTargetActive = !draft.dirty && !state.fieldErrors.size &&
          sameRevision(draft.base, state.lastWrittenRevision) && sameRevision(activeState()?.revision, state.lastWrittenRevision) &&
          !sameRevision(state.saved?.revision, state.lastWrittenRevision);
        setNotice(writtenTargetActive ? activationNotice(state.lastWrittenRevision)
          : "Another frontend saved a different revision. Your draft is preserved. Export it, then reload saved and reapply changes deliberately; no stale overwrite is allowed.",
        writtenTargetActive ? "warning" : "error");
      }
    }
  }, 300);
}

function renderOverview() {
  const status = state.status;
  const health = state.health;
  const engine = status?.engine;
  const storage = status?.storage;
  const network = health?.tetra;
  const disk = measurement(health?.measurements?.disk_free_bytes, "", readableBytes);
  const rss = measurement(health?.measurements?.rss_bytes, "", readableBytes);
  const sync = measurement(health?.measurements?.rx_sync, "", (value) => value === true ? "Synchronized" : value === false ? "Not synchronized" : value);
  const rssi = measurement(health?.measurements?.rssi_dbfs, " dBFS");
  const result = el("div", {},
    heading("Station overview", "Host health, engine operation, and network service are independent.",
      [button("Refresh status", () => operation(async () => { await refreshStation(); render(); }), { "data-online": true })]));
  if (state.statusObservedAt) result.append(el("p", { className: "help observation-age", id: "snapshot-age" },
    `Status snapshot received ${Math.floor((Date.now() - state.statusObservedAt) / 1000)} seconds ago. Refresh for a new observation.`));
  if (state.loading) { result.append(loading("Reading station status…")); return result; }
  if (!state.connected) result.append(notice("Offline. Values below are the last observation, not current health. Your draft remains in this page.", "warning"));
  const active = activeState();
  const pending = state.saved && !sameRevision(state.saved.revision, active?.revision);
  if (pending) result.append(notice("Saved programming is not the acknowledged active revision. Saving alone does not select a boot target or restart the radio.", "warning", [
    button("Open codeplug", () => { location.hash = "talkgroups"; }),
  ]));
  const grid = el("div", { className: "status-layout" });
  grid.append(surface("Host & storage", "Device management remains available independently of the radio.", el("div", { className: "surface-body" }, facts([
    ["Host service", health?.host?.state ? labelize(health.host.state) : "Unavailable", Number.isFinite(health?.host?.uptime_ms) ? `Uptime ${(health.host.uptime_ms / 1000).toFixed(0)} seconds` : "Uptime observation unavailable"],
    ["Station database", storage?.state ? labelize(storage.state) : "Unavailable", storage?.reason],
    ["Available disk", ...disk],
    ["Host memory", ...rss],
    ["History recording", Number.isFinite(health?.recording?.dropped) ? `${health.recording.dropped} detected drops` : "Unavailable", health?.recording?.unknown_tail === true ? "An uncertain crash tail exists; zero detected drops is not a zero-loss guarantee." : "Only station-reported recording evidence is available."],
  ]))));
  grid.append(surface("Radio engine", "Initialization is not proof of network registration.", el("div", { className: "surface-body" }, facts([
    ["Engine", engine?.state ? labelize(engine.state) : "Unavailable", engine?.reason],
    ["Configured backend", engine?.backend, engine?.backend === "None" ? "Offline management. No RF or simulated coverage." : null],
    ["Engine generation", engine?.generation],
    ["Engine restarts", engine?.restarts],
    ["Initialization warnings", Array.isArray(engine?.warnings) ? engine.warnings.join(" ") || "None reported" : "Unavailable", "Actual host materialization warnings, not inferred from a future policy."],
    ["Receive sync", ...sync],
    ["Received level", ...rssi],
    ["Native controller", status?.controller ? status.controller.held ? "Lease held" : "No lease held" : null, "This browser does not request or release the RF-control lease."],
  ]))));
  const registration = network?.registration;
  grid.append(surface("Network service", "Coverage and registration do not determine host health.", el("div", { className: "surface-body" }, facts([
    ["Registration", typeof registration === "string" ? labelize(registration) : registration?.state ? labelize(registration.state) : "Unavailable", network?.reason || "Only station-reported network evidence is shown."],
    ["Current calls", engine?.calls ? engine.calls.length : null],
    ["Pending originations", engine?.pending_originations],
  ]))));
  grid.append(surface("Programming lifecycle", "Only a live engine acknowledgement establishes active state.", el("div", { className: "surface-body" },
    facts([
      ["Saved revision", revisionLabel(state.saved?.revision)],
      ["Boot-selected revision", revisionLabel(state.saved?.boot_selected)],
      ["Active revision", revisionLabel(active?.revision), active
        ? `Generation ${display(active.engine_generation)}${Number.isFinite(active.initialized_ms) ? `; initialized at host time ${active.initialized_ms} ms` : ""}`
        : "No live acknowledgement reported"],
      ["Applying target", state.saved?.applying ? revisionLabel(state.saved.applying.revision) : "None reported", state.saved?.applying?.state],
      ["Last known good", revisionLabel(state.saved?.last_good)],
    ]))));
  const operator = state.operator?.state;
  grid.append(surface("Portable operator state", "Shared device-owned choices, not programmed startup defaults or confirmed affiliations.", el("div", { className: "surface-body" },
    facts([
      ["Operator-state version", state.operator?.version],
      ["Selected talkgroup (TX/RX)", operator?.selected_talkgroup, "Also requested for reception. Network affiliation and permission to transmit are separate results."],
      ["Selected contact", operator?.selected_contact],
      ["Selected folder", operator?.selected_folder],
      ["Remembered scanlists", operator ? operator.enabled_scanlists.join(", ") || "None" : null],
      ["Additional manual receive groups", operator ? operator.manual_talkgroups.join(", ") || "None" : null],
      ["Selection mode", operator ? labelize(operator.selection_mode) : null],
    ])), [], "wide"));
  result.append(grid);
  return result;
}

function fieldControl(field, object, prefix = "", stablePrefix = null) {
  const fullPath = prefix ? `${prefix}.${field.path}` : field.path;
  const statePath = stablePrefix ? `${stablePrefix}.${field.path}` : fullPath;
  const id = `field-${++fieldId}`;
  const value = getPath(object, field.path);
  const wrapper = el("div", { className: `field ${["refs", "numbers", "map", "offsets"].includes(field.type) ? "full" : ""}` });
  const helpId = `${id}-help`;
  const errorId = `${id}-error`;
  const error = el("p", { id: errorId, className: "field-error", hidden: !state.fieldErrors.has(statePath) }, state.fieldErrors.get(statePath));
  const serverError = state.serverErrors.filter((item) => item.path === fullPath);
  const description = [field.help ? helpId : "", errorId].filter(Boolean).join(" ");
  const store = (next) => {
    setPath(object, field.path, next);
    state.fieldErrors.delete(statePath);
    state.rawValues.delete(statePath);
    error.hidden = true;
    changed();
  };
  const invalid = (message) => {
    state.fieldErrors.set(statePath, message);
    error.textContent = message;
    error.hidden = false;
    changed();
  };
  if (field.type === "boolean") {
    wrapper.append(el("label", { className: "check", for: id },
      el("input", { id, type: "checkbox", checked: value, "data-path": fullPath, onChange: (event) => { remember(); store(event.target.checked); } }), field.label));
  } else if (field.type === "refs" || field.type === "offsets") {
    const group = el("fieldset", { "aria-describedby": description }, el("legend", {}, field.label));
    const options = field.type === "offsets" ? [0, 6250, -6250, 12500].map((n) => ({ id: n, name: String(n) }))
      : ordered(draft.document.codeplug[field.source]);
    const current = value || [];
    if (field.ordered) options.sort((a, b) => {
      const ai = current.indexOf(a.id), bi = current.indexOf(b.id);
      return (ai < 0 ? Infinity : ai) - (bi < 0 ? Infinity : bi);
    });
    const choices = el("div", { className: "check-group" });
    if (!options.length) choices.append(el("p", { className: "help" }, `No ${field.source?.replaceAll("_", " ") || "options"} programmed. Add them in their own section first.`));
    for (const option of options) {
      const controlId = `field-${++fieldId}`;
      const choice = el("div", {},
        el("label", { className: "check", for: controlId },
          el("input", { type: "checkbox", id: controlId, checked: current.includes(option.id), onChange: (event) => {
            remember();
            const next = [...(getPath(object, field.path) || [])];
            if (event.target.checked) next.push(option.id);
            else next.splice(next.indexOf(option.id), 1);
            store(next);
            if (field.ordered) render();
          } }), `${option.name || option.id}${option.gssi ? ` · GSSI ${option.gssi}` : ""}`));
      choice.dataset.search = `${option.name || ""} ${option.id} ${option.gssi || ""}`.toLocaleLowerCase();
      if (field.ordered && current.includes(option.id)) {
        const index = current.indexOf(option.id);
        const move = (offset) => {
          remember();
          const next = [...current];
          [next[index], next[index + offset]] = [next[index + offset], next[index]];
          store(next); render();
        };
        choice.append(el("div", { className: "record-tools" },
          button("Move up", () => move(-1), { disabled: index === 0, "aria-label": `Move ${option.name} up in ${field.orderLabel || "list order"}` }),
          button("Move down", () => move(1), { disabled: index === current.length - 1, "aria-label": `Move ${option.name} down in ${field.orderLabel || "list order"}` })));
      }
      choices.append(choice);
    }
    const missing = current.filter((entry) => !options.some((option) => option.id === entry));
    for (const entry of missing) choices.append(notice(`Missing reference: ${entry}`, "error", [
      button("Remove missing reference", () => { store(current.filter((item) => item !== entry)); render(); }),
    ]));
    if (options.length > 8) group.append(el("input", { type: "search", placeholder: "Find a reference…", "aria-label": `Find ${field.label.toLocaleLowerCase()}`,
      onInput: (event) => {
        const query = event.target.value.trim().toLocaleLowerCase();
        for (const choice of choices.children) if (choice.dataset.search !== undefined) choice.hidden = !choice.dataset.search.includes(query);
      } }));
    group.append(choices); wrapper.append(group);
  } else if (field.type === "map") {
    wrapper.append(el("label", {}, field.label));
    const entries = el("div", { className: "form-grid" });
    for (const [key, number] of Object.entries(value || {})) {
      const mapId = `field-${++fieldId}`;
      const mapKey = `${statePath}.${key}`;
      const mapError = el("p", { id: `${mapId}-error`, className: "field-error", hidden: !state.fieldErrors.has(mapKey) }, state.fieldErrors.get(mapKey));
      const numberInput = el("input", { id: mapId, type: "number", step: field.decimal ? "any" : "1",
        "data-path": `${fullPath}.${key}`,
        value: state.rawValues.has(mapKey) ? state.rawValues.get(mapKey) : number,
        "aria-describedby": `${mapId}-error`, "aria-invalid": state.fieldErrors.has(mapKey) ? "true" : null, onFocus: remember,
        onInput: (event) => {
          const parsed = parseField({ type: "number", min: field.min ?? -1000000, max: field.max ?? 1000000, decimal: field.decimal }, event.target.value);
          if (parsed.error) {
            state.fieldErrors.set(mapKey, parsed.error); state.rawValues.set(mapKey, event.target.value);
            mapError.hidden = false; mapError.textContent = parsed.error; event.target.setAttribute("aria-invalid", "true");
            changed(); return;
          }
          state.fieldErrors.delete(mapKey); state.rawValues.delete(mapKey); mapError.hidden = true; event.target.removeAttribute("aria-invalid");
          store({ ...getPath(object, field.path), [key]: parsed.value });
        } });
      entries.append(el("div", {}, el("label", { for: mapId }, field.keyKind === "duplex" ? `Duplex index ${key} spacing (Hz)` : key), numberInput, mapError,
        button("Remove", () => {
          remember(); state.fieldErrors.delete(mapKey); state.rawValues.delete(mapKey);
          const next = { ...getPath(object, field.path) }; delete next[key]; store(next); render();
        }, { className: "quiet", "aria-label": `Remove ${field.label} ${key}` })));
    }
    const keyInput = el("input", { type: "text", placeholder: field.keyKind === "duplex" ? "Index 0–7" : "Element name", "aria-label": `New ${field.label} key` });
    const spacingInput = el("input", { type: "number", min: field.min, max: field.max, step: "1",
      placeholder: "Spacing (Hz)", "aria-label": "New duplex spacing (Hz)" });
    wrapper.append(entries, el("div", { className: "actions" }, keyInput, field.keyKind === "duplex" ? spacingInput : null,
      button(field.keyKind === "duplex" ? "Add override" : "Add element", () => {
        const key = keyInput.value.trim();
        if (!key || ["__proto__", "constructor", "prototype"].includes(key) ||
            field.keyKind === "duplex" && !/^[0-7]$/.test(key) ||
            Object.hasOwn(getPath(object, field.path) || {}, key)) {
          invalid(field.keyKind === "duplex" ? "Choose an unused duplex index from 0 to 7." : "Use a new valid element name."); return;
        }
        const parsed = field.keyKind === "duplex" ? parseField({ type: "number", min: field.min, max: field.max }, spacingInput.value) : { value: 0 };
        if (parsed.error) { invalid(parsed.error); return; }
        remember(); store({ ...getPath(object, field.path), [key]: parsed.value }); render();
      }),
      field.keyKind === "duplex" ? button("Clear new override", () => {
        keyInput.value = ""; spacingInput.value = ""; state.fieldErrors.delete(statePath); error.hidden = true; updateActions();
      }, { className: "quiet" }) : null));
  } else {
    let control;
    if (field.type === "ref" || field.type === "select") {
      control = el("select", { id, "data-path": fullPath, "aria-describedby": description, onFocus: remember, onChange: (event) => {
        remember();
        store(event.target.value === "" && field.nullable ? null : event.target.value);
        if (field.path.startsWith("codeplug.startup.choice.")) render();
      } });
      const options = field.type === "select" ? field.options.map((entry) => ({ id: entry, name: entry }))
        : referenceOptions(draft.document, field);
      const optionLabel = (option) => `${option.name || (option.mcc !== undefined ? `${option.mcc}/${option.mnc}` : option.id)}${option.gssi ? ` · GSSI ${option.gssi}` : ""}`;
      const populate = (query = "") => {
        const selected = getPath(object, field.path);
        control.replaceChildren();
        if (field.nullable || !selected) control.append(el("option", { value: "" }, field.nullable ? field.emptyLabel || "None" : "Choose…"));
        for (const option of options.filter((item) => item.id === selected || optionLabel(item).toLocaleLowerCase().includes(query))) {
          control.append(el("option", { value: option.id }, optionLabel(option)));
        }
        if (selected && !options.some((option) => option.id === selected)) {
          const known = field.source ? draft.document.codeplug[field.source].find((item) => item.id === selected) : null;
          control.append(el("option", { value: selected }, `Missing or outside selected scope: ${known ? optionLabel(known) : selected}`));
        }
        control.value = selected ?? "";
      };
      if (options.length > 12) wrapper.append(el("label", { className: "sr-only", for: `${id}-search` }, `Find ${field.label.toLocaleLowerCase()}`),
        el("input", { id: `${id}-search`, type: "search", placeholder: "Find a reference…", "aria-label": `Find ${field.label.toLocaleLowerCase()}`,
          onInput: (event) => populate(event.target.value.trim().toLocaleLowerCase()) }));
      populate();
    } else {
      control = el(field.type === "numbers" ? "textarea" : "input", {
        id, type: field.type === "number" ? "number" : "text",
        min: field.min, max: field.max, step: field.decimal ? "any" : field.type === "number" ? "1" : null,
        "data-path": fullPath, "aria-describedby": description, required: field.required,
        spellcheck: "false",
        onFocus: remember,
        onInput: (event) => {
          const raw = event.target.value;
          const parsed = parseField(field, raw);
          if (parsed.error) {
            state.rawValues.set(statePath, raw);
            event.target.setAttribute("aria-invalid", "true");
            invalid(parsed.error);
          } else {
            event.target.removeAttribute("aria-invalid");
            store(parsed.value);
          }
        },
      });
      control.value = state.rawValues.has(statePath) ? state.rawValues.get(statePath)
        : field.type === "numbers" ? (value || []).join("\n") : value ?? "";
    }
    if (state.fieldErrors.has(statePath) || serverError.length) control.setAttribute("aria-invalid", "true");
    wrapper.append(el("label", { for: id }, field.label), control);
  }
  if (field.help) wrapper.append(el("p", { id: helpId, className: "help" }, field.help));
  wrapper.append(error);
  for (const diagnostic of serverError) wrapper.append(el("p", { className: "field-error" }, diagnostic.message));
  return wrapper;
}

function localDialog(title, children) {
  const dialog = $("#editor-dialog");
  $("#editor-dialog-body").replaceChildren(
    el("div", { className: "dialog-heading" }, el("h2", { id: "editor-dialog-title" }, title),
      button("Close", () => dialog.close(), { className: "quiet" })), ...children);
  dialog.showModal();
  return dialog;
}
function localForm(title, fields, submitText, submit, description = "") {
  const form = el("form", {});
  if (description) form.append(el("p", { className: "help" }, description));
  const controls = new Map();
  for (const [index, field] of fields.entries()) {
    const id = `dialog-field-${index}`;
    const input = el("input", { id, type: field.type || "text", required: true, min: field.min, max: field.max, step: field.type === "number" ? "1" : null });
    input.value = field.value ?? "";
    controls.set(field.key, input);
    form.append(el("div", { className: "field" }, el("label", { for: id }, field.label), input));
  }
  const error = el("p", { className: "field-error", role: "alert", hidden: true });
  form.append(error, el("div", { className: "actions dialog-actions" }, button("Cancel", () => $("#editor-dialog").close()),
    el("button", { type: "submit", className: "primary" }, submitText)));
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    try {
      submit(Object.fromEntries([...controls].map(([key, input]) => [key, input.value.trim()])));
      $("#editor-dialog").close();
    } catch (failure) { error.hidden = false; error.textContent = failure.message; }
  });
  localDialog(title, [form]);
}
function folderTitle(id = state.folderId) {
  if (id === undefined) return "All talkgroups";
  if (id === null) return "Unfiled";
  return draft.document.codeplug.folders.find((folder) => folder.id === id)?.name || `Missing folder: ${id}`;
}
function chooseFolder(id, focus = false) {
  state.folderId = id; state.groupSearch = ""; state.groupSelection.clear(); state.groupLimit = 100;
  state.editingGroup = null; render();
  if (focus) $("#folder-title")?.focus();
}
function createFolder() {
  localForm("New folder", [{ key: "name", label: "Folder name" }], "Create folder", ({ name }) => {
    if (!name) throw new Error("Enter a folder name.");
    remember();
    const folder = newRecord("folders", draft.document); folder.name = name;
    draft.document.codeplug.folders.push(folder);
    state.folderSearch = ""; changed(); chooseFolder(folder.id);
  });
}
function renameFolder() {
  const folder = draft.document.codeplug.folders.find((item) => item.id === state.folderId);
  if (!folder) return;
  localForm("Rename folder", [{ key: "name", label: "Folder name", value: folder.name }], "Rename", ({ name }) => {
    if (!name) throw new Error("Enter a folder name.");
    remember(); folder.name = name; changed(); render();
  });
}
async function deleteFolder() {
  const id = state.folderId;
  const name = folderTitle(id);
  if (startupHome(draft.document).folder === id) {
    setNotice("This folder is used by the startup home or fallback. Change that selection explicitly before deleting the folder.", "error");
    return;
  }
  const count = folderMembers(draft.document, id).length;
  if (!await confirmAction(`Delete ${name}?`, `Keep all ${count} talkgroups in Unfiled. Their stable identities, startup and scanlist references will not be deleted. This changes only the local draft until Write.`, "Delete folder, keep talkgroups", true)) return;
  remember(); removeFolderKeepingTalkgroups(draft.document, id);
  state.folderId = null; state.groupSelection.clear(); changed(); render();
  setNotice("Folder removed from the local draft. Its talkgroups remain in Unfiled; Undo restores the folder.");
}
function folderPicker(title, action) {
  const count = el("p", { className: "help", role: "status" });
  const list = el("div", { className: "picker-list", role: "group", "aria-label": "Folder results" });
  const search = el("input", { type: "search", placeholder: "Find a folder…", "aria-label": "Find destination folder" });
  const populate = () => {
    const query = search.value.trim().toLocaleLowerCase();
    const matches = ordered(draft.document.codeplug.folders).filter((folder) => folder.name.toLocaleLowerCase().includes(query));
    count.textContent = `${matches.length} of ${draft.document.codeplug.folders.length} folders`;
    list.replaceChildren(button("Unfiled", () => { $("#editor-dialog").close(); action(null); }),
      ...matches.map((folder, index) => button(folder.name, () => { $("#editor-dialog").close(); action(folder.id); }, {
        title: folder.name, onKeydown: (event) => pickerKeys(event, list, index + 1),
      })));
    if (!matches.length) list.append(el("p", { className: "help" }, query ? "No matching folders." : "No folders yet. Use + to create one."));
  };
  search.addEventListener("input", populate);
  search.addEventListener("keydown", (event) => {
    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); search.value = ""; populate(); }
    if (event.key === "ArrowDown") { event.preventDefault(); list.querySelector("button")?.focus(); }
  });
  populate(); localDialog(title, [search, count, list]);
}
function pickerKeys(event, list, index) {
  if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(event.key)) return;
  event.preventDefault();
  const controls = list.querySelectorAll("button");
  const next = event.key === "Home" ? 0 : event.key === "End" ? controls.length - 1
    : Math.max(0, Math.min(controls.length - 1, index + (event.key === "ArrowUp" ? -1 : 1)));
  controls[next]?.focus();
}
function moveSelection(ids, destination, beforeId = undefined) {
  try {
    const candidate = clone(draft.document);
    if (beforeId === undefined) moveTalkgroups(candidate, ids, destination);
    else if (!placeTalkgroups(candidate, ids, destination, beforeId)) return;
    if (sameDocument(candidate, draft.document)) return;
    remember(); draft.document = candidate;
    state.groupSelection.clear(); changed(); render();
    announce(`Moved ${ids.length} talkgroups to ${folderTitle(destination)} in the local draft.`);
  } catch (error) { setNotice(error.message, "error"); }
}
const talkgroupDragType = "application/x-ms-talkgroups";
function talkgroupDropTarget(destination, beforeId = undefined) {
  if (destination === undefined) return {};
  const marker = beforeId === undefined ? "drop-folder" : beforeId === null ? "drop-end" : "drop-before";
  const accepts = (event) => !state.busy && Array.from(event.dataTransfer?.types || []).includes(talkgroupDragType);
  return {
    onDragover: (event) => {
      if (!accepts(event)) return;
      event.preventDefault(); event.stopPropagation();
      event.dataTransfer.dropEffect = "move";
      event.currentTarget.classList.add(marker);
    },
    onDragleave: (event) => {
      if (!event.currentTarget.contains(event.relatedTarget)) event.currentTarget.classList.remove(marker);
    },
    onDrop: (event) => {
      if (!accepts(event)) return;
      event.preventDefault(); event.stopPropagation();
      event.currentTarget.classList.remove(marker);
      const ids = event.dataTransfer.getData(talkgroupDragType).split("\n").filter(Boolean);
      if (ids.length) moveSelection(ids, destination, beforeId);
    },
  };
}
function createTalkgroup(template = null) {
  const destination = template ? template.folder : state.folderId ?? null;
  localForm(`${template ? "Duplicate" : "New"} talkgroup in ${folderTitle(destination)}`, [
    { key: "name", label: "Talkgroup name", value: template ? `${template.name} copy` : "" },
    { key: "gssi", label: "GSSI", type: "number", min: 1, max: 16777215 },
  ], "Create talkgroup", ({ name, gssi }) => {
    const identity = Number(gssi);
    if (!name || !Number.isSafeInteger(identity) || identity < 1 || identity > 16777215) throw new Error("Enter a name and a valid 24-bit GSSI.");
    if (draft.document.codeplug.talkgroups.some((group) => group.gssi === identity)) throw new Error("That GSSI is already programmed. Add the existing talkgroup instead.");
    remember();
    const identityRecord = newRecord("talkgroups", draft.document);
    const group = template ? { ...clone(template), id: identityRecord.id } : identityRecord;
    group.name = name; group.gssi = identity; group.folder = destination;
    const rows = folderMembers(draft.document, destination);
    group.order = Math.min(4294967295, (rows.at(-1)?.order || 0) + 10);
    draft.document.codeplug.talkgroups.push(group);
    state.groupSearch = ""; state.groupLimit = rows.length + 100; changed(); render();
  }, "Not automatically added to scanlists or startup groups.");
}
async function deleteTalkgroup(group) {
  const references = referencesTo(draft.document, "talkgroups", group.id);
  if (references.length) {
    setNotice(`Cannot delete ${group.name}: used by ${references.join(", ")}. Remove those references explicitly first.`, "error");
    return;
  }
  if (!await confirmAction("Delete talkgroup from the codeplug?", `Delete ${group.name} (GSSI ${group.gssi}) from the local draft? This is not just removing it from a folder. The station is unchanged until Write.`, "Delete talkgroup", true)) return;
  remember();
  draft.document.codeplug.talkgroups.splice(draft.document.codeplug.talkgroups.indexOf(group), 1);
  clearRecordIssues(`talkgroups:${group.id}`); state.groupSelection.delete(group.id); state.editingGroup = null;
  changed(); render();
}
function addExistingTalkgroups() {
  const destination = state.folderId;
  if (destination === undefined) { setNotice("Open a folder or Unfiled before adding existing talkgroups."); return; }
  const selection = new Set();
  let limit = 100;
  const count = el("p", { className: "help", role: "status" });
  const list = el("div", { className: "picker-list group-picker" });
  const search = el("input", { type: "search", placeholder: "Find alias or GSSI…", "aria-label": "Find existing talkgroups" });
  const submit = button("Move selected into folder", () => {
    $("#editor-dialog").close(); moveSelection([...selection], destination);
  }, { className: "primary", disabled: true });
  const more = button("Show more", () => { limit += 100; populate(); });
  const populate = () => {
    const query = search.value.trim().toLocaleLowerCase();
    const matches = ordered(draft.document.codeplug.talkgroups).filter((group) => group.folder !== destination && `${group.name} ${group.gssi} ${folderTitle(group.folder)}`.toLocaleLowerCase().includes(query));
    count.textContent = `${Math.min(limit, matches.length)} of ${matches.length} shown · ${selection.size} selected`;
    list.replaceChildren(...matches.slice(0, limit).map((group) => el("label", { className: "catalog-group" },
      el("input", { type: "checkbox", checked: selection.has(group.id), onChange: (event) => {
        if (event.target.checked) selection.add(group.id); else selection.delete(group.id);
        submit.disabled = !selection.size;
        submit.textContent = selection.size ? `Move ${selection.size} into ${folderTitle(destination)}` : "Move selected into folder";
        count.textContent = `${Math.min(limit, matches.length)} of ${matches.length} shown · ${selection.size} selected`;
      } }),
      el("span", {}, el("strong", {}, group.name), el("small", {}, `GSSI ${group.gssi} · currently in ${folderTitle(group.folder)}`)))));
    if (!matches.length) list.append(el("p", { className: "help" }, "No matching talkgroups outside this folder."));
    more.hidden = limit >= matches.length;
  };
  search.addEventListener("input", () => { limit = 100; populate(); });
  populate();
  localDialog(`Add to ${folderTitle(destination)}`, [
    el("p", { className: "help" }, "Moves talkgroups without changing their scanlist or startup membership."),
    search, count, list, more, el("div", { className: "actions dialog-actions" }, submit),
  ]);
}
function renderFolderNavigator() {
  const cp = draft.document.codeplug;
  const counts = new Map();
  for (const group of cp.talkgroups) counts.set(group.folder, (counts.get(group.folder) || 0) + 1);
  const root = el("aside", { className: "folder-nav", "aria-label": "Folders" });
  const search = el("input", { id: "find-folders", type: "search", placeholder: "Find a folder…", "aria-label": "Find folders" });
  search.value = state.folderSearch;
  const count = el("span", { className: "result-count", role: "status" });
  const list = el("div", { className: "folder-list", role: "group", "aria-label": "Folder search results" });
  const hiddenSelection = el("div", { className: "hidden-selection", hidden: true });
  const populate = () => {
    const query = state.folderSearch.trim().toLocaleLowerCase();
    const matches = ordered(cp.folders).filter((folder) => folder.name.toLocaleLowerCase().includes(query));
    count.textContent = `${query ? `${matches.length} of ` : ""}${cp.folders.length} ${cp.folders.length === 1 ? "folder" : "folders"}`;
    const selectedVisible = matches.some((folder) => folder.id === state.folderId);
    list.replaceChildren(...matches.map((folder, index) => button("", () => chooseFolder(folder.id, true), {
      className: `folder-result ${state.folderId === folder.id ? "selected" : ""}`, title: folder.name,
      tabindex: state.folderId === folder.id || !selectedVisible && index === 0 ? "0" : "-1",
      "aria-current": state.folderId === folder.id ? "true" : "false",
      onKeydown: (event) => pickerKeys(event, list, index),
      ...talkgroupDropTarget(folder.id),
    })));
    matches.forEach((folder, index) => list.children[index].append(
      el("span", { className: "folder-glyph", "aria-hidden": true }, "▱"),
      el("span", { className: "folder-name" }, folder.name), el("span", { className: "member-count" }, counts.get(folder.id) || 0)));
    if (!matches.length) list.append(el("p", { className: "help" }, query ? "No matching folders." : "No folders yet. Use + to create one."));
    hiddenSelection.hidden = !query || selectedVisible || typeof state.folderId !== "string";
    hiddenSelection.replaceChildren(el("span", {}, `Open folder: ${folderTitle()}`),
      button("Clear filter", () => { state.folderSearch = ""; search.value = ""; populate(); }, { className: "text-button" }));
    updateActions();
  };
  search.addEventListener("input", (event) => { state.folderSearch = event.target.value; populate(); });
  search.addEventListener("keydown", (event) => {
    if (event.key === "Escape") { event.preventDefault(); state.folderSearch = ""; search.value = ""; populate(); }
    if (event.key === "ArrowDown") { event.preventDefault(); list.querySelector("[tabindex='0']")?.focus(); }
    if (event.key === "Enter") { event.preventDefault(); list.querySelector("button")?.click(); }
  });
  root.append(el("div", { className: "folder-nav-heading" }, el("h2", {}, "Folders"),
    button("+", createFolder, { className: "icon-button", "aria-label": "New folder" })),
    search,
    el("div", { className: "catalog-links" },
      button(`All talkgroups (${cp.talkgroups.length})`, () => chooseFolder(undefined), { className: state.folderId === undefined ? "selected" : "" }),
      button(`Unfiled (${counts.get(null) || 0})`, () => chooseFolder(null), {
        className: state.folderId === null ? "selected" : "", ...talkgroupDropTarget(null),
      })),
    el("div", { className: "folder-count" }, count,
      button("Browse all", () => folderPicker("Find a folder", (id) => chooseFolder(id, true)), { className: "text-button" })),
    hiddenSelection, list);
  populate(); return root;
}
function renderTalkgroups() {
  const cp = draft.document.codeplug;
  if (state.editingGroup) {
    const group = cp.talkgroups.find((item) => item.id === state.editingGroup);
    if (group) {
      const index = cp.talkgroups.indexOf(group);
      return el("div", { className: "group-properties" },
        button("← Back to folder", () => { state.editingGroup = null; render(); }, { className: "back" }),
        surface(group.name, `GSSI ${group.gssi} · in ${folderTitle(group.folder)}. Folder membership is managed in the folder list.`,
          el("div", { className: "surface-body form-grid" }, recordFields("talkgroups", group).map((field) =>
            fieldControl(field, group, `codeplug.talkgroups[${index}]`, `talkgroups:${group.id}`))),
          el("div", { className: "record-tools" }, button("Duplicate", () => createTalkgroup(group)),
            button("Delete talkgroup", () => deleteTalkgroup(group), { className: "danger" }))));
    }
    state.editingGroup = null;
  }
  const rows = folderMembers(draft.document, state.folderId);
  const shell = el("div", { className: "organize-shell" }, renderFolderNavigator());
  const content = el("section", { className: "folder-content", "aria-labelledby": "folder-title" });
  const file = el("input", { type: "file", accept: ".json,application/json", hidden: true, "aria-label": "Open codeplug file",
    onChange: (event) => importJsonFile(event.target.files[0]) });
  const files = el("details", { className: "small-menu" }, el("summary", {}, "File"),
    el("div", { className: "menu-items" },
      button("Read saved from station", reloadDraft, { "data-online": true }),
      button("Open codeplug file", () => file.click(), { "data-online": true }),
      button("Export local draft", exportLocalDraft),
      button("Save revision only (no Apply)", () => writeDraft(false), { "data-save-only": true })));
  const folderActions = typeof state.folderId === "string" ? el("details", { className: "small-menu" },
    el("summary", { "aria-label": "Folder actions" }, "•••"), el("div", { className: "menu-items" },
      button("Rename folder", renameFolder), button("Delete folder…", deleteFolder, { className: "danger" }))) : null;
  content.append(file, el("div", { className: "folder-content-heading" },
    el("div", {}, el("h2", { id: "folder-title", tabindex: "-1" }, folderTitle()),
      el("p", {}, `${rows.length} ${rows.length === 1 ? "talkgroup" : "talkgroups"}`,
        el("span", { className: "folder-order-note" }, state.folderId === undefined ? " · complete catalog" : " · ordered as they appear on the radio"))),
    el("div", { className: "folder-actions" }, files, folderActions)));
  const search = el("input", { id: "find-groups", type: "search", placeholder: "Find a talkgroup in this folder", "aria-label": "Find talkgroups" });
  search.value = state.groupSearch;
  const bulk = el("div", { className: "bulk-actions" });
  const count = el("p", { className: "member-search-count", role: "status" });
  const list = el("div", { className: "members", role: "group", "aria-label": "Talkgroups in selected folder",
    ...talkgroupDropTarget(state.folderId, null) });
  const more = button("Show more talkgroups", () => { state.groupLimit += 100; populateRows(); });
  const populateBulk = () => {
    const ids = [...state.groupSelection];
    bulk.hidden = !ids.length;
    bulk.replaceChildren(el("strong", {}, `${ids.length} selected`),
      button("Move…", () => folderPicker(`Move ${ids.length} talkgroups`, (destination) => moveSelection(ids, destination))),
      ...[-1, 1].map((direction) => button(direction < 0 ? "Move up" : "Move down", () => {
        try { remember(); reorderTalkgroups(draft.document, state.folderId, ids, direction); changed(); render(); }
        catch (error) { setNotice(error.message, "error"); }
      }, { disabled: state.folderId === undefined })),
      button("Remove to Unfiled", () => moveSelection(ids, null), { className: "text-button" }),
      button("Clear selection", () => { state.groupSelection.clear(); populateBulk(); }, { className: "quiet" }));
  };
  const populateRows = () => {
    const query = state.groupSearch.trim().toLocaleLowerCase();
    const matches = rows.filter((group) => `${group.name} ${group.gssi}`.toLocaleLowerCase().includes(query));
    count.textContent = matches.length > state.groupLimit ? `${state.groupLimit} of ${matches.length} shown`
      : query ? `${matches.length} of ${rows.length} shown` : "";
    list.replaceChildren(...matches.slice(0, state.groupLimit).map((group) => {
      const index = cp.talkgroups.indexOf(group);
      const modified = !sameDocument(group, draft.original.codeplug.talkgroups.find((original) => original.id === group.id));
      const name = recordFields("talkgroups", group).find((field) => field.path === "name");
      const gssi = recordFields("talkgroups", group).find((field) => field.path === "gssi");
      return el("div", { className: `talkgroup-row ${modified ? "modified" : ""}`, "data-group-id": group.id,
        ...talkgroupDropTarget(state.folderId, group.id) },
        el("label", { className: "talkgroup-select" }, el("input", { type: "checkbox", checked: state.groupSelection.has(group.id), "aria-label": `Select ${group.name || group.id}`,
          onChange: (event) => {
            if (event.target.checked) state.groupSelection.add(group.id); else state.groupSelection.delete(group.id);
            populateBulk();
          } }), el("span", { className: "sr-only" }, `Select ${group.name || group.id}`)),
        el("span", { className: "drag-handle", draggable: true, "aria-hidden": "true", title: "Drag to move or reorder",
          onDragstart: (event) => {
            if (state.busy) { event.preventDefault(); return; }
            const ids = state.groupSelection.has(group.id) ? [...state.groupSelection] : [group.id];
            event.dataTransfer.effectAllowed = "move";
            event.dataTransfer.setData(talkgroupDragType, ids.join("\n"));
            event.dataTransfer.setData("text/plain", ids.join("\n"));
            event.currentTarget.closest(".talkgroup-row").classList.add("dragging");
          } }, "⠿"),
        el("span", { className: "ordinal" }, rows.indexOf(group) + 1),
        fieldControl({ ...name, label: `Name of ${group.name || group.id}` }, group, `codeplug.talkgroups[${index}]`, `talkgroups:${group.id}`),
        fieldControl({ ...gssi, label: `GSSI of ${group.name || group.id}` }, group, `codeplug.talkgroups[${index}]`, `talkgroups:${group.id}`),
        button("Properties", () => { state.editingGroup = group.id; render(); }, { className: "edit-button", "aria-label": `Properties of ${group.name || group.id}` }));
    }));
    if (!matches.length) list.append(empty(query ? "No matching talkgroups" : "This folder is empty",
      query ? "Try another name or GSSI." : cp.talkgroups.length ? "Add existing talkgroups or create one here." : "Create a talkgroup here, or open a codeplug from File."));
    more.hidden = matches.length <= state.groupLimit; updateActions();
  };
  search.addEventListener("input", (event) => { state.groupSearch = event.target.value; state.groupLimit = 100; populateRows(); });
  content.append(el("div", { className: "member-toolbar" }, search,
    button("Add talkgroups", addExistingTalkgroups, {
      disabled: state.folderId === undefined || !cp.talkgroups.some((group) => group.folder !== state.folderId),
      title: state.folderId === undefined ? "Open a folder or Unfiled first" : "Move existing talkgroups into this folder",
    }),
    button("New", () => createTalkgroup(), { className: "text-button", "aria-label": "New talkgroup in this folder" })),
    bulk, count, el("div", { className: "column-headings", "aria-hidden": true }, el("span", {}, "Name"), el("span", {}, "GSSI")), list,
    el("div", { className: "member-more" }, more));
  populateBulk(); populateRows(); shell.append(content); return shell;
}

function renderRecords(domain) {
  const rows = draft.document.codeplug[domain.id];
  const add = (variant = null) => {
    remember();
    const record = newRecord(domain.id, draft.document, variant);
    rows.push(record); state.selections.set(domain.id, record.id); state.filters.delete(domain.id);
    changed(); render(); document.querySelector(".record input")?.focus();
  };
  const addControls = domain.id === "frequency_lists" ? [
    button("Add list", () => add("list")), button("Add range", () => add("range")),
  ] : [button(`Add ${domain.singular}`, () => add())];
  const body = el("div", { className: "records-body" });
  if (domain.id === "networks") body.append(el("div", { className: "surface-body" },
    fieldControl({ path: "codeplug.home_network", label: "Home network", type: "ref", source: "networks" }, draft.document)));
  if (domain.id === "frequency_lists") body.append(el("div", { className: "surface-body" },
    fieldControl({ path: "codeplug.acquisition", label: "Acquisition order", type: "refs", source: "frequency_lists", ordered: true,
      orderLabel: "acquisition order", help: "Only selected lists are used for acquisition, in this order. Adding a list does not silently activate it." }, draft.document)));
  if (!rows.length) body.append(empty(`No ${domain.id.replaceAll("_", " ")} programmed`,
    `Add a ${domain.singular}, then Write to station when ready.`));
  const sorted = ordered(rows);
  const selected = sorted.find((row) => row.id === state.selections.get(domain.id)) || sorted[0];
  if (selected) {
    state.selections.set(domain.id, selected.id);
    const row = selected;
    const position = sorted.indexOf(row);
    const index = rows.indexOf(row);
    const prefix = `codeplug.${domain.id}[${index}]`;
    const move = (offset) => {
      remember();
      const reordered = [...sorted];
      [reordered[position], reordered[position + offset]] = [reordered[position + offset], reordered[position]];
      reordered.forEach((item, i) => { item.order = i * 10; });
      changed(); render();
    };
    const remove = async () => {
      const references = referencesTo(draft.document, domain.id, row.id);
      if (references.length) {
        setNotice(`Cannot remove ${row.name || row.id}: referenced by ${references.join(", ")}. Update those references in this draft first.`, "error");
        return;
      }
      if (!await confirmAction(`Remove ${domain.singular}?`, `Remove "${row.name || row.id}" from this local draft? The station is not changed until you validate and save.`, "Remove from draft", true)) return;
      remember();
      rows.splice(index, 1);
      clearRecordIssues(`${domain.id}:${row.id}`);
      state.selections.delete(domain.id); changed(); render();
    };
    const record = el("section", { className: "record", "aria-label": `${domain.singular} ${row.name || position + 1}` },
      el("div", { className: "record-heading" },
        el("div", {}, el("h3", { id: "selected-record-title", tabindex: "-1" }, row.name || (domain.id === "networks" ? `Network ${row.mcc}/${row.mnc}` : `New ${domain.singular}`)),
          el("p", { className: "help" }, recordSummary(domain.id, row))),
        el("div", { className: "record-tools" },
          button("↑", () => move(-1), { disabled: position === 0, "aria-label": `Move ${row.name || domain.singular} up` }),
          button("↓", () => move(1), { disabled: position === sorted.length - 1, "aria-label": `Move ${row.name || domain.singular} down` }),
          button("Duplicate", () => {
            remember();
            const copy = clone(row);
            copy.id = `${domain.id.replaceAll("_", "-")}-${randomUuid()}`;
            copy.name = `${row.name || domain.singular} copy`;
            copy.order = Math.min(4294967295, sorted.at(-1).order + 10);
            rows.push(copy); state.selections.set(domain.id, copy.id); state.filters.delete(domain.id);
            changed(); render();
            setNotice("Duplicated in the draft. Check the copied values before Write.", "warning");
          }),
          button("Remove", remove, { className: "danger", "aria-label": `Remove ${row.name || domain.singular}` }))),
      row.source ? el("p", { className: "help" }, row.source.kind === "range" ? "Carrier range" : "Explicit downlink list") : null,
      row.target ? el("p", { className: "help" }, row.target.kind === "external" ? "External number via gateway" : "Individual subscriber") : null,
      el("div", { className: "form-grid" }, recordFields(domain.id, row).map((field) => fieldControl(field, row, prefix, `${domain.id}:${row.id}`))));
    if (row.source || row.target) {
      const source = !!row.source;
      const label = source ? "Acquisition source" : "Contact type";
      const id = `variant-${domain.id}`;
      const select = el("select", { id, onChange: (event) => {
        remember();
        if (source) row.source = event.target.value === "range"
          ? { kind: "range", band: 0, start_carrier: 0, stop_carrier: 0, step: 1, offsets_hz: [0] }
          : { kind: "list", frequencies_hz: [] };
        else row.target = event.target.value === "external"
          ? { kind: "external", gateway: draft.document.codeplug.gateways[0]?.id || "", number: "" }
          : { kind: "issi", issi: 1 };
        clearRecordIssues(`${domain.id}:${row.id}.${source ? "source" : "target"}`);
        changed(); render();
      } }, (source ? [["list", "Frequency list"], ["range", "Carrier range"]]
        : [["issi", "Individual ISSI"], ["external", "External number via gateway"]]).map(([value, name]) => el("option", { value }, name)));
      select.value = source ? row.source.kind : row.target.kind;
      record.insertBefore(el("div", { className: "variant-field field" }, el("label", { for: id }, label), select,
        el("p", { className: "help" }, "Changing type replaces the previous target/source values in the local draft. Undo restores them.")), record.querySelector(".form-grid"));
    }
    const filterId = `filter-${domain.id}`;
    const countId = `count-${domain.id}`;
    const tableBody = el("tbody", {});
    const picker = el("div", { className: "record-list", "aria-describedby": countId },
      el("table", { className: "records-table" }, el("thead", {}, el("tr", {}, el("th", { scope: "col" }, "Name"), el("th", { scope: "col" }, "Details"))), tableBody));
    const count = el("p", { id: countId, className: "help", role: "status" });
    const populate = (query) => {
      const filter = query.trim().toLocaleLowerCase();
      const matching = sorted.filter((item) => `${item.name || ""} ${recordSummary(domain.id, item)}`.toLocaleLowerCase().includes(filter));
      const choose = (item, focusList = false) => {
        state.selections.set(domain.id, item.id); render();
        if (focusList) document.querySelector(".record-select[aria-pressed='true']")?.focus();
        else $("#selected-record-title")?.focus();
      };
      tableBody.replaceChildren(...matching.map((item, index) => el("tr", { className: item.id === selected.id ? "selected-record" : "" },
        el("td", {}, button(item.name || `Unnamed ${domain.singular}`, () => choose(item), {
          className: "record-select", "aria-pressed": item.id === selected.id ? "true" : "false",
          tabindex: item.id === selected.id || !matching.some((row) => row.id === selected.id) && index === 0 ? "0" : "-1",
          onKeydown: (event) => {
            if (!["ArrowUp", "ArrowDown", "Home", "End"].includes(event.key)) return;
            event.preventDefault();
            const target = event.key === "Home" ? 0 : event.key === "End" ? matching.length - 1
              : Math.min(matching.length - 1, Math.max(0, index + (event.key === "ArrowUp" ? -1 : 1)));
            choose(matching[target], true);
          },
        })), el("td", {}, recordSummary(domain.id, item)))));
      count.textContent = `${matching.length} of ${sorted.length} shown${matching.length ? "" : " · no matches"}`;
    };
    const search = el("input", { id: filterId, type: "search", placeholder: "Find a name or number", value: state.filters.get(domain.id) || "",
      onInput: (event) => { state.filters.set(domain.id, event.target.value); populate(event.target.value); } });
    const indexPanel = el("div", { className: "record-index" },
      el("label", { for: filterId }, `Find ${domain.singular}`), search,
      count, picker);
    populate(state.filters.get(domain.id) || "");
    body.append(el("div", { className: "record-browser" }, indexPanel, record));
  }
  return el("section", { className: "surface records-surface", "aria-label": domain.title },
    el("div", { className: "records-toolbar" }, addControls), body);
}
function clearRecordIssues(prefix) {
  for (const map of [state.fieldErrors, state.rawValues]) {
    for (const key of map.keys()) if (key.startsWith(prefix + ".")) map.delete(key);
  }
}
function recordSummary(domain, row) {
  if (domain === "networks") return `${row.mcc}/${row.mnc}`;
  if (domain === "talkgroups") return `GSSI ${row.gssi}`;
  if (domain === "gateways") return `ISSI ${row.gateway_issi}`;
  if (domain === "frequency_lists") return row.source.kind === "range" ? "Carrier range" : `${row.source.frequencies_hz.length} frequencies`;
  if (domain === "scanlists") return `${row.talkgroups.length} members`;
  if (domain === "contacts") return row.target.kind === "issi" ? `ISSI ${row.target.issi}` : row.target.number || "External number";
  return `Order ${row.order}`;
}
function renderSingleton(domain) {
  const body = el("div", { className: "surface-body" });
  if (domain.id === "advanced") {
    body.append(el("p", { className: "help" }, "Configure duplex overrides on the relevant network. Imported diagnostic seeds are preserved read-only below; they are not current serving-cell settings."));
    if (!draft.document.codeplug.features.home_display) body.append(button("Configure home display", () => {
      remember();
      draft.document.codeplug.features.home_display = { enabled: false, pid: 130 }; changed(); render();
    }));
  }
  const fields = singletonFields(domain.id, draft.document);
  if (domain.id === "startup") {
    const choice = draft.document.codeplug.startup.choice;
    const mode = el("select", { id: "startup-mode", onChange: (event) => {
      remember(); setStartupMode(draft.document, event.target.value);
      clearRecordIssues("codeplug.startup.choice"); changed(); render(); $("#startup-mode")?.focus();
    } }, el("option", { value: "programmed" }, "Use a home selection"),
      el("option", { value: "last_valid" }, "Use the last valid setting"));
    mode.value = choice.mode;
    body.append(el("div", { className: "field startup-mode" }, el("label", { for: "startup-mode" }, "At power-on"), mode),
      el("p", { className: "help" }, choice.mode === "last_valid"
        ? "Restore valid remembered desired selection and memberships. If they are no longer valid, use the explicit fallback below and report a warning. Calls and PTT never resume."
        : "A folder chooses its first matching talkgroup by radio order; a scanlist alone chooses its first member. HOME seeds a desired group, and a home scanlist enables its members. Network attachment is still a separate outcome."),
      el("h2", { className: "parameter-subheading" }, choice.mode === "last_valid" ? "Fallback home selection" : "Home selection"),
      el("div", { className: "form-grid" }, fields.filter((field) => field.path.startsWith("codeplug.startup.choice.")).map((field) => fieldControl(field, draft.document))),
      el("p", { className: "help" }, "Leaving all home choices empty preserves an empty home selection. This is future cold-start policy; writing it does not replace the current same-host radio selection."),
      el("details", { className: "parameter-details" }, el("summary", {}, "Additional startup affiliations"),
        el("div", { className: "form-grid" }, fields.filter((field) => !field.path.startsWith("codeplug.startup.choice.")).map((field) => fieldControl(field, draft.document)))));
  } else if (domain.id === "subscriber") {
    body.append(el("div", { className: "form-grid" }, fields.slice(0, 2).map((field) => fieldControl(field, draft.document))),
      el("details", { className: "parameter-details",
        open: state.registrationOpen || state.serverErrors.some((error) => error.path.startsWith("subscriber.registration")) ||
          [...state.fieldErrors.keys()].some((path) => path.startsWith("subscriber.registration")),
        onToggle: (event) => { state.registrationOpen = event.target.open; } },
      el("summary", {}, "Registration policy"),
      el("div", { className: "form-grid" }, fields.slice(2).map((field) => fieldControl(field, draft.document)))));
  } else body.append(el("div", { className: "form-grid" }, fields.map((field) => fieldControl(field, draft.document))));
  if (domain.id === "advanced") {
    const hints = draft.document.codeplug.legacy?.carrier_hints || [];
    const details = el("details", { className: "parameter-details" }, el("summary", {}, "Preserved legacy diagnostics (read-only)"),
      el("p", { className: "help" }, "Authored legacy seeds and stored-only carrier hints are retained unchanged. They do not describe the current cell or enforce receive-only radio behavior."),
      el("pre", { className: "json-view" }, JSON.stringify({ legacy_seeds: draft.document.legacy_seeds, carrier_hints: hints }, null, 2)));
    body.append(details);
  }
  return el("section", { className: "surface parameter-surface", "aria-label": domain.title }, body);
}
function renderHardwareSetup() {
  const hardware = state.status?.hardware || state.bootstrap?.hardware;
  const device = hardware?.device;
  const soapy = device?.soapysdr;
  const configValue = (value) => value === undefined ? "Unavailable" : value === null ? "Platform default" : String(value);
  const configured = hardware?.configured;
  const settings = [
    ["Host hardware setup", typeof configured === "boolean" ? configured ? "Configured" : "Not configured" : "Unavailable", hardware?.reason || "Read-only host observation"],
    ["Configured backend", device?.backend, hardware?.reason],
  ];
  if (soapy) settings.push(
    ["Device selector", typeof soapy.selector_configured === "boolean" ? soapy.selector_configured ? "Configured (not disclosed)" : "Not configured" : "Unavailable"],
    ["Sample rate", configValue(soapy.sample_rate)],
    ["Frequency correction (ppm)", soapy.ppm_error],
    ["RX / TX channel", `${configValue(soapy.rx_channel)} / ${configValue(soapy.tx_channel)}`],
    ["RX / TX antenna", `${configValue(soapy.rx_antenna)} / ${configValue(soapy.tx_antenna)}`],
    ["RX gain overrides", soapy.rx_gains ? Object.entries(soapy.rx_gains).map(([name, value]) => `${name}: ${value}`).join(", ") || "No explicit overrides" : "Unavailable"],
    ["TX gain overrides", soapy.tx_gains ? Object.entries(soapy.tx_gains).map(([name, value]) => `${name}: ${value}`).join(", ") || "No explicit overrides" : "Unavailable"],
  );
  return el("div", {},
    heading("Hardware setup", "Hardware is owned by host TOML, not the codeplug.", [
      button("Refresh status", () => operation(async () => { await refreshStation({ config: false, operator: false }); render(); }), { "data-online": true }),
    ]),
    notice("Use the station’s supported local host setup for SDR selection, sample rate, channels, antennas, gains and frequency correction. This browser cannot write hardware settings or install hardware extracted from an old codeplug."),
    surface("Host configuration", "Reported settings, not live RF measurements. Device selectors and secrets are not disclosed.",
      el("div", { className: "surface-body" }, facts(settings))));
}
function renderValidation() {
  const validation = draft.validation || (!draft.dirty ? state.lastPlan?.validation : null);
  if (!validation) return null;
  const errors = validation.errors || [];
  const warnings = validation.warnings || [];
  if (!errors.length && !warnings.length) return null;
  return el("details", { className: "validation-details", open: errors.length > 0 },
    el("summary", {}, errors.length ? `${errors.length} validation issues` : `${warnings.length} station warnings`),
    el("ul", {}, errors.map((error) => el("li", {}, button(`${error.path}: ${error.message}`, () => jumpToField(error.path), { className: "text-button" }))),
      warnings.map((warning) => el("li", {}, warning))));
}
function jumpToField(path) {
  const match = /^codeplug\.([a-z_]+)\[(\d+)\]/.exec(path);
  if (match) {
    const domain = domains.find((item) => item.id === match[1]);
    const record = draft.document.codeplug[match[1]]?.[Number(match[2])];
    if (domain && record) {
      state.domain = domain.id;
      state.selections.set(domain.id, record.id);
      if (domain.id === "talkgroups") {
        state.folderId = record.folder; state.groupSearch = ""; state.groupLimit = 4096;
        state.editingGroup = path.endsWith(".name") || path.endsWith(".gssi") ? null : record.id;
      }
    }
  } else {
    if (!path || path === "document") { focusMainContent(); return; }
    state.domain = path.startsWith("subscriber.") ? "subscriber" : path.startsWith("device.") ? "device"
      : path.startsWith("codeplug.startup.") ? "startup" : path === "codeplug.acquisition" ? "frequency_lists" : "advanced";
    if (path.startsWith("subscriber.registration")) state.registrationOpen = true;
  }
  state.area = "programming"; render();
  [...document.querySelectorAll("[data-path]")].find((control) => control.dataset.path === path)?.focus();
}
async function writeDraft(apply = true) {
  await operation(async () => {
    if (!draft.document || draft.conflict || state.fieldErrors.size || state.writeUncertain) return;
    const candidate = clone(draft.document);
    const dirty = draft.dirty;
    const pinned = !dirty && state.acknowledgedWrite;
    const base = clone(pinned ? pinned.revision : draft.base);
    const outcome = await writeConfiguration(api, {
      document: pinned ? clone(pinned.document) : candidate, baseRevision: base, dirty, apply,
      confirmRestart: (stage) => confirmAction("Write and restart the radio?",
        `These changes require an engine start or restart, and may detach from the network. The station will refuse interruption of an active call. ${stage.diff?.changed_paths?.length || 0} changed paths were reported.`, "Write and restart"),
      onStage: (stage) => {
        state.lastPlan = stage; draft.validation = stage.validation;
        state.serverErrors = stage.validation?.errors || [];
      },
      onProgress: (message) => setNotice(message),
      onSaved: (result) => {
        state.saved = { ...state.saved, revision: result.revision, document: result.document };
        state.acknowledgedWrite = { revision: clone(result.revision), document: clone(result.document) };
        draft.load(result); state.undo = []; state.fieldErrors.clear(); state.rawValues.clear(); state.serverErrors = [];
      },
    });
    if (outcome.cancelled) { setNotice("Write cancelled. Your local draft is preserved."); render(); return; }
    const refreshed = await refreshStation();
    const target = outcome.saved.revision;
    const active = refreshed && sameRevision(activeState()?.revision, target);
    if (active) { state.lastWrittenRevision = target; state.acknowledgedWrite = null; state.applyWatch = null; }
    else if (apply) state.applyWatch = { revision: clone(target), operation_id: outcome.applied.operation_id };
    if (!draft.conflict) state.writeUncertain = false;
    render();
    if (!apply) setNotice("Saved, not active. The boot-selected and running configuration were not changed.", "success");
    else if (refreshed) setNotice(active ? activationNotice(target)
      : "Saved. Applying the selected revision; waiting for the engine acknowledgement.", active ? "success" : "");
  }, { draftWrite: true });
}
async function reloadDraft() {
  if ((draft.dirty || state.fieldErrors.size) && !await confirmAction("Discard local draft?", "Load the latest saved station revision and discard all local unsaved edits? This cannot be undone.", "Discard and reload", true)) return;
  await operation(async () => { await readSaved({ replace: true }); render(); setNotice("Loaded the latest saved revision."); });
}
function renderProgramming() {
  const domain = domains.find((item) => item.id === state.domain);
  if (domain.id === "contacts") return addressBook.render();
  if (domain.id === "device") return renderHardwareSetup();
  const result = el("div", { className: "programming-page" }, heading(domain.title, ""));
  if (!draft.document) {
    result.append(state.loading ? loading("Loading saved programming…") : notice("No saved programming is available. Inspect Maintenance for database status and explicit setup/recovery options.", "warning"));
    return result;
  }
  if (draft.conflict) result.append(notice(`Conflict: another editor saved a new revision. Draft base: ${revisionLabel(draft.base)}. Your local draft is preserved and cannot overwrite it. Export your draft, then reload saved and reapply your changes deliberately.`, "error", [
    button("Export local draft", exportLocalDraft), button("Discard and reload saved", reloadDraft, { "data-online": true }),
  ]));
  if (!state.connected) result.append(notice("Offline editing. Your draft stays in memory; validation, saving, and Apply require an authenticated connection.", "warning"));
  if (state.writeUncertain) result.append(notice("The previous write outcome is uncertain. Refresh authoritative station state before writing again.", "warning", [
    button("Refresh station state", () => operation(async () => {
      const refreshed = await refreshStation();
      if (refreshed && state.acknowledgedWrite) state.writeUncertain = false;
      if (sameRevision(state.acknowledgedWrite?.revision, activeState()?.revision)) {
        state.acknowledgedWrite = null; state.applyWatch = null;
      }
      render();
    }), { "data-online": true }),
  ]));
  result.append(el("div", { id: "client-issues", "aria-live": "polite" }));
  const editor = el("div", { className: "domain-editor" }, domain.id === "talkgroups" ? renderTalkgroups()
    : domain.singular ? renderRecords(domain) : renderSingleton(domain));
  const validation = renderValidation();
  if (validation) editor.append(validation);
  result.append(editor);
  const pending = !sameRevision(state.saved?.revision, activeState()?.revision);
  result.append(el("details", { className: "station-details" },
    el("summary", {}, pending ? "Saved programming is not the active radio configuration" : "Saved and active configuration match"),
    facts([
      ["Editing revision", revisionLabel(draft.base)],
      ["Latest saved revision", revisionLabel(state.saved?.revision)],
      ["Boot-selected revision", revisionLabel(state.saved?.boot_selected)],
      ["Live active revision", revisionLabel(activeState()?.revision)],
      ["Applying target", state.saved?.applying ? revisionLabel(state.saved.applying.revision) : "None reported"],
      ["Pending acknowledged target", state.acknowledgedWrite ? revisionLabel(state.acknowledgedWrite.revision) : "None"],
    ]),
    state.acknowledgedWrite ? el("p", { className: "help" }, "A retry with no local edits applies this exact acknowledged saved target, even if another frontend has since saved a newer revision.") : null,
    button("Read latest saved", reloadDraft, { "data-online": true }),
    state.lastPlan ? el("details", { className: "write-details" }, el("summary", {}, "Last write plan"),
      el("p", { className: "help" }, state.lastPlan.restart_required === true ? "Engine start/restart required"
        : state.lastPlan.restart_required === false ? "No engine-effective change reported" : "Restart impact unavailable until host hardware is configured."),
      el("ul", {}, (state.lastPlan.diff?.changed_paths || []).map((path) => el("li", { className: "mono" }, path)))) : null));
  return result;
}

async function importJsonFile(selected) {
  if (!draft.document) { setNotice("Read saved programming before opening a file.", "error"); return; }
  if (!selected || selected.size > 768 * 1024) { setNotice("Choose a JSON file no larger than 768 KiB.", "error"); return; }
  let document;
  try { document = JSON.parse(await selected.text()); }
  catch { setNotice("The selected file is not valid JSON.", "error"); return; }
  if (![1, DOCUMENT_VERSION].includes(document?.schema_version) || !document.codeplug) {
    setNotice("This is not a supported codeplug or station document.", "error"); return;
  }
  const portable = Object.keys(document).every((key) => ["schema_version", "codeplug"].includes(key));
  const legacy = document.schema_version === 1;
  const current = clone(draft.document);
  const retainedRaw = portable ? new Map([...state.rawValues].filter(([key]) => key.startsWith("subscriber.") || key.startsWith("legacy_seeds."))) : new Map();
  const retainedErrors = portable ? new Map([...state.fieldErrors].filter(([key]) => key.startsWith("subscriber.") || key.startsWith("legacy_seeds."))) : new Map();
  if (portable && !legacy) document = { ...current, codeplug: document.codeplug };
  await operation(async () => {
    const format = legacy ? portable ? "codeplug_v1_json" : "station_v1_json" : "station_json";
    let imported = await api.request("maintenance.import", { format, document, base_revision: clone(draft.base) });
    const migrationWarnings = [...(imported.import_warnings || [])];
    addressBook.queueImport(imported.contacts || [], selected.name);
    if (portable && legacy && imported.document?.schema_version === DOCUMENT_VERSION) {
      imported = await api.request("maintenance.import", {
        format: "station_json", document: { ...current, codeplug: imported.document.codeplug }, base_revision: clone(draft.base),
      });
      addressBook.queueImport(imported.contacts || [], selected.name);
    }
    const validation = imported.validation;
    if (!validation?.valid) {
      draft.validation = validation; state.serverErrors = validation?.errors || [];
      setNotice("File rejected by station validation. Your existing draft is preserved.", "error"); render(); return;
    }
    if (imported.document?.schema_version !== DOCUMENT_VERSION) throw new StationError("protocol", "The station did not return a normalized version 2 document for this import.");
    remember(); draft.document = clone(imported.document); changed(); state.rawValues = retainedRaw; state.fieldErrors = retainedErrors;
    if (typeof state.folderId === "string" && !draft.document.codeplug.folders.some((folder) => folder.id === state.folderId)) state.folderId = undefined;
    state.groupSelection.clear(); state.groupSearch = ""; state.editingGroup = null;
    location.hash = "talkgroups"; render();
    setNotice([...new Set(["File opened into the local draft only. Undo restores the previous draft; Write to station when ready.",
      ...migrationWarnings, ...(imported.import_warnings || []),
      legacy && !portable ? "Old hardware settings were not installed." : "",
      addressBook.imports.length ? "The file's contacts are waiting in Contacts. Import them there; radio Write will not save them." : ""].filter(Boolean))].join(" "), "warning");
  }, { draftWrite: true });
}

function download(content, name, mime) {
  const url = URL.createObjectURL(new Blob([content], { type: mime }));
  const link = el("a", { href: url, download: name });
  document.body.append(link); link.click(); link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
function downloadJson(value, name) { download(JSON.stringify(value, null, 2) + "\n", name, "application/json"); }
function exportLocalDraft() {
  if (!draft.document) { setNotice("No local draft is loaded.", "error"); return; }
  if (state.fieldErrors.size) {
    setNotice("Correct invalid fields before exporting a typed configuration. Invalid raw inputs remain in this page; exporting their previous valid values would lose your intent.", "error");
    return;
  }
  downloadJson(draft.document, "magentastation-local-draft.json");
}

function renderHistory() {
  const result = el("div", {}, heading("Messages & calls", "Shared station-owned records, independent of which frontend is connected."));
  result.append(el("details", { className: "history-guidance" }, el("summary", {}, "Delivery evidence & shared history"),
    el("p", {}, "Admission, queuing, local transfer results, and remote reports are different evidence. None alone proves delivery or reading. Read/unread state is shared by all station frontends, not browser-local state or a transmitted remote read receipt.")));
  result.append(el("div", { className: "tabs", "aria-label": "History type" },
    ["messages", "calls"].map((kind) => button(labelize(kind), () => {
      if (state.historyKind === kind) return;
      state.historyKind = kind; state.history = null; state.historyCursor = null; state.historyNeedsSnapshot = false; state.historyInvalid = false; render();
      loadHistory(true);
    }, { "aria-pressed": state.historyKind === kind ? "true" : "false", disabled: state.historyLoading }))));
  if (state.historyStale) result.append(notice("The station has new or changed history. Refresh to read the current shared records.", "warning"));
  if (state.historyInvalid) result.append(notice("This view's cursor is no longer valid. Cached records are not authoritative. Reset to a new station snapshot; no mutations will be replayed.", "error"));
  result.append(el("div", { className: "actions history-toolbar" },
    button(state.historyInvalid ? "Reset history view" : "Refresh history", () => loadHistory(true), { "data-online": true }),
    state.history ? button("Check durable updates", checkHistoryChanges, { "data-online": true }) : null));
  if (state.historyLoading) result.append(loading("Reading station history…"));
  else if (!state.history) result.append(empty("History not loaded", "Refresh to request records from the station. No browser-local message database is used."));
  else {
    const records = state.history.records.filter((record) => !record.deleted);
    result.append(el("p", { className: "help" }, `${records.length} ${state.historyKind} in this view. Shared read state and deletion affect all frontends.`));
    const body = el("div", {});
    for (const record of records) body.append(state.historyKind === "messages" ? renderMessage(record) : renderCall(record));
    if (!records.length) body.append(empty(`No ${state.historyKind} in this page`, "This is the station's response, not an empty browser-local inbox."));
    result.append(surface(state.historyKind === "messages" ? "Station messages" : "Station call history",
      "Shared read state and deletion affect all frontends. Wall time includes clock-quality evidence.", body));
    if (state.history.next && !state.historyInvalid) result.append(el("div", { className: "actions" },
      button("Load next page", () => loadHistory(false), { "data-online": true })));
  }
  return result;
}
function timeLabel(time) {
  if (!time) return "Time unavailable";
  if (time.utc_ms !== null && time.clock_quality !== "unknown") {
    const date = new Date(time.utc_ms);
    if (Number.isFinite(date.getTime())) return `${date.toLocaleString()} (${time.clock_quality})`;
  }
  return `Wall time unknown · ${time.boot_id} +${time.monotonic_ms} ms`;
}
const outboxLabels = {
  queued: "Queued · not sent",
  dispatching: "Dispatching · outcome unconfirmed",
  admitted: "Locally admitted · transmission not proven",
  admission_rejected: "Local admission rejected · not a transfer result",
  local_result: "Local transfer result recorded · delivery not proven",
  remote_report: "Remote report recorded · inspect evidence",
  unknown: "Unknown outcome · no automatic resend",
  cancelled: "Cancelled · station-reported",
};
function recordActions(record, entity) {
  return el("div", { className: "actions" },
    entity === "message" ? button(record.is_read ? "Mark unread" : "Mark read", () => operation(async () => {
      const updated = await api.request("history.read", { id: record.id, expected_version: record.version, is_read: !record.is_read });
      replaceHistoryRecord(updated); render();
    }), { "data-online": true, "data-history-mutation": true, disabled: state.historyInvalid }) : null,
    button("Export record", () => downloadJson(record, `magentastation-${entity}.json`)),
    button("Delete", () => operation(async () => {
      if (!await confirmAction(`Delete shared ${entity}?`, `Delete this ${entity} from the station's shared history on every frontend? This does not cancel a radio operation, undo a transmission, or securely erase flash/backups.`, "Delete shared record", true)) return;
      const updated = await api.request("history.delete", { entity, id: record.id, expected_version: record.version });
      replaceHistoryRecord(updated); render(); setNotice("Deleted from shared station history.", "success");
    }), { className: "danger", "data-online": true, "data-history-mutation": true, disabled: state.historyInvalid }));
}
function renderMessage(record) {
  const body = record.body;
  const unmatchedReport = body?.kind === "unmatched_tlsds_report";
  const payload = body?.payload || [];
  const previewBytes = payload.slice(0, 2048);
  const hex = previewBytes.map((byte) => byte.toString(16).padStart(2, "0")).join(" ");
  const item = el("article", { className: "history-item" },
    el("div", { className: "history-item-header" },
      el("div", {}, el("h3", {}, unmatchedReport ? "Unmatched received SDS-TL report"
        : `${labelize(record.direction)} ${body?.group ? "group " : ""}${body?.kind === "status" ? "status" : "SDS"}`),
        el("div", { className: "history-meta" },
          el("span", {}, `Peer ${body?.peer ?? "unknown"}`),
          el("span", {}, `Destination ${body?.destination ?? "unknown"}`),
          el("span", {}, `Station order ${record.sequence}`))),
      el("span", { className: `badge ${record.outbox?.state === "unknown" ? "warning" : ""}` },
        unmatchedReport ? "Unmatched · not delivery proof" : record.remote_report === "read" ? "Read by recipient"
          : record.remote_report === "delivered" ? "Delivered to recipient"
          : record.remote_report === "rejected" ? "Recipient reported rejection"
          : record.outbox ? outboxLabels[record.outbox.state] || `Unrecognized outcome: ${record.outbox.state}` : record.is_read ? "Read · shared" : "Unread · shared")),
    el("p", { className: "help" }, timeLabel(body?.observed)));
  if (body) {
    if (body.delivery_report_request && body.delivery_report_request !== "None") {
      const requests = { Received: "Delivery", Consumed: "Read", ReceivedAndConsumed: "Delivery and read" };
      item.append(el("p", { className: "help" }, `Requested reports: ${requests[body.delivery_report_request] || "Unrecognized request"}`));
    }
    if (unmatchedReport) item.append(el("p", { className: "help" }, `Received report evidence only. Reference ${body.sds_reference ?? "unknown"}; report status ${body.report_status ?? "unknown"}. No outgoing attempt has been matched, and no delivered/read state is inferred.`));
    item.append(el("p", { className: "help" }, `PID ${body.pid ?? "unknown"} · ${body.bit_length} valid bits · network ${body.mcc ?? "?"}/${body.mnc ?? "?"}`),
      el("details", {}, el("summary", {}, "Raw SDS payload"),
        el("pre", { className: "json-view" }, hex || "Empty payload"),
        payload.length > previewBytes.length ? el("p", { className: "help" }, "Preview limited to 2048 bytes. Export the record for the complete original bytes and valid bit length.") : null));
  } else item.append(el("p", { className: "help" }, "Message body unavailable; no text or addressing has been reconstructed."));
  if (record.remote_report && record.outbox && record.outbox.state !== "remote_report") {
    item.append(el("p", { className: "help" }, `Latest attempt: ${outboxLabels[record.outbox.state] || "Unrecognized outcome"}`));
  }
  if (record.read_receipt) {
    const labels = { queued: "Read receipt queued", dispatching: "Read receipt dispatching",
      admitted: "Read receipt handed to radio · transmission not proven", unknown: "Read receipt outcome unknown · not resent",
      admission_rejected: "Read receipt rejected by radio" };
    item.append(el("p", { className: "help" }, labels[record.read_receipt.state] || "Read receipt state unavailable"));
    if (record.read_receipt.reason) item.append(el("p", { className: "help" }, record.read_receipt.reason));
    if (record.read_receipt.state === "admission_rejected") item.append(button("Retry read receipt", () => operation(async () => {
      const updated = await api.request("history.read", { id: record.id, expected_version: record.version, is_read: true });
      replaceHistoryRecord(updated); render();
    }), { "data-online": true, "data-history-mutation": true, disabled: state.historyInvalid }));
  }
  item.append(recordActions(record, "message"));
  return item;
}
function renderCall(record) {
  const body = record.body;
  return el("article", { className: "history-item" },
    el("div", { className: "history-item-header" },
      el("div", {}, el("h3", {}, body ? `${labelize(body.direction)} ${body.kind} call` : "Call body unavailable"),
        el("div", { className: "history-meta" },
          el("span", {}, `Peer ${body?.peer ?? "unknown"}`), el("span", {}, `Group ${body?.group ?? "unknown"}`),
          el("span", {}, `Station order ${record.sequence}`))),
      el("span", { className: `badge ${body?.interrupted ? "warning" : ""}` }, body?.interrupted ? "Interrupted · end uncertain" : body?.ended ? "Ended locally" : "End not recorded")),
    el("p", { className: "help" }, `Started: ${timeLabel(body?.started)}`),
    body?.connected ? el("p", { className: "help" }, `Connected: ${timeLabel(body.connected)}`) : null,
    body?.ended ? el("p", { className: "help" }, `Ended: ${timeLabel(body.ended)}`) : null,
    el("p", { className: "help" }, `End reason: ${body?.end_reason ?? "Unknown"}. This is local lifecycle observation, not proof the remote party heard audio.`),
    recordActions(record, "call"));
}
function replaceHistoryRecord(record) {
  const index = state.history?.records.findIndex((entry) => entry.id === record.id) ?? -1;
  if (index >= 0 && state.history.records[index].version <= record.version) state.history.records[index] = record;
}
async function loadHistory(reset = true) {
  if (state.historyLoading || !state.connected) return;
  const kind = state.historyKind;
  const entity = kind === "messages" ? "message" : "call";
  state.historyLoading = true; render(); setNotice();
  try {
    const previous = reset ? null : state.history;
    const page = await api.request("history.page", {
      entity, boundary: previous?.boundary || null, after: previous?.next || null, limit: 50,
    });
    if (kind !== state.historyKind) return;
    const records = new Map((previous?.records || []).map((record) => [record.id, record]));
    for (const record of page.records) {
      if (!records.has(record.id) || records.get(record.id).version <= record.version) records.set(record.id, record);
    }
    state.history = { ...page, records: [...records.values()] };
    if (reset) state.historyCursor = {
      store_id: page.boundary.store_id, recovery_epoch: page.boundary.recovery_epoch, sequence: page.boundary.journal_high_water,
    };
    if (reset) state.historyNeedsSnapshot = false;
    state.historyStale = state.historyNeedsSnapshot; state.historyInvalid = false;
  } catch (error) {
    if (["resync_required", "cursor_expired", "cursor_reset"].includes(error.code)) state.historyInvalid = true;
    showError(error);
  } finally { state.historyLoading = false; render(); }
}
async function checkHistoryChanges(quiet = false) {
  quiet = quiet === true;
  await operation(async () => {
    try {
      const view = state.history;
      const kind = state.historyKind;
      const changes = await api.request("history.changes", { cursor: clone(state.historyCursor), limit: 100 });
      if (view !== state.history || kind !== state.historyKind) return;
      const entity = kind === "messages" ? "message" : "call";
      const loaded = new Set((state.history?.records || []).map((record) => record.id));
      const changed = new Set(changes.entries.filter((entry) => entry.entity === entity && loaded.has(entry.id)).map((entry) => entry.id));
      for (const id of changed) {
        const record = await api.request("history.get", { entity, id });
        if (view !== state.history || kind !== state.historyKind) return;
        replaceHistoryRecord(record);
      }
      state.historyCursor = changes.next;
      state.historyNeedsSnapshot = state.historyNeedsSnapshot || changes.entries.some((entry) => entry.entity === entity && !loaded.has(entry.id));
      state.historyStale = state.historyNeedsSnapshot || changes.has_more;
      render();
      if (!quiet && !changes.entries.length && !state.historyStale) setNotice("No durable history changes since this view's cursor.");
      if (quiet && changes.has_more) scheduleRefresh("history");
    } catch (error) {
      if (["resync_required", "cursor_expired", "cursor_reset"].includes(error.code)) { state.historyInvalid = true; render(); }
      throw error;
    }
  }, { preserveNotice: quiet });
}

async function refreshRadioKeyStatus() {
  try {
    state.radioKey = await api.request("radio.key.status");
    state.radioKeyError = null;
  } catch (error) {
    state.radioKey = null;
    state.radioKeyError = explainError(error);
  }
}

function clearRadioKeySecrets() {
  if (radioKeyInput) radioKeyInput.value = "";
  if (radioKeyDialog?.open) radioKeyDialog.close();
}

function showGeneratedRadioKey(key) {
  const value = el("input", { id: "generated-radio-key", type: "text", readOnly: true, autocomplete: "off", className: "mono" });
  value.value = key;
  key = null;
  const dialog = el("dialog", { className: "radio-key-dialog", "aria-labelledby": "generated-radio-key-title" },
    el("h2", { id: "generated-radio-key-title" }, "Store this key now"),
    el("p", {}, "This is the only display. Provision the same key in the SwMI using its protected key-management process. Authentication remains disabled."),
    el("label", { for: "generated-radio-key" }, "New 128-bit TAA1 key"), value,
    el("p", { className: "help" }, "Closing this window clears the display. The station has no API to retrieve this key later."),
    el("div", { className: "actions" }, button("I have stored the key", () => dialog.close(), { className: "primary" })));
  radioKeyDialog = dialog;
  document.body.append(dialog);
  dialog.addEventListener("close", () => {
    value.value = ""; dialog.remove(); radioKeyDialog = null;
  }, { once: true });
  dialog.showModal();
}

async function writeRadioKey(kind) {
  await operation(async () => {
    const info = state.radioKey;
    if (!info?.scope || !info.commissioning_allowed || state.radioKeyUncertain) {
      throw new StationError("forbidden", "Refresh key status and configure secure commissioning before writing.");
    }
    if (kind === "import" && !/^[0-9a-fA-F]{32}$/.test(radioKeyInput.value)) {
      radioKeyInput.setAttribute("aria-invalid", "true");
      throw new StationError("invalid_request", "Enter exactly 32 hexadecimal characters.");
    }
    const scope = clone(info.scope);
    const enabled = !info.record.enabled;
    const title = kind === "generate" ? "Generate a new radio key?" : kind === "import" ? "Import this radio key?"
      : enabled ? "Enable radio authentication?" : "Disable radio authentication?";
    const description = kind === "generate" ? "Generate and save a random 128-bit key on the MS. It is displayed once, only after the save succeeds."
      : kind === "import" ? "Save the supplied key without returning it. Authentication stays disabled until you enable it separately."
      : enabled ? "Confirm that the matching key is installed in the SwMI. This enables authentication for the next engine start; it does not start the radio."
      : "Disable authentication for the next engine start without deleting the stored key. It does not start the radio.";
    const replacement = kind !== "set_enabled" && info.record.configured
      ? " This replaces the existing key. Coordinate the change with the network and keep your own protected recovery copy." : "";
    const insecure = !info.secure_commissioning
      ? " This host explicitly permits trusted-private-link commissioning. HTTP or passwordless access can expose the key or allow replacement. Continue only on a link you control." : "";
    if (!await confirmAction(title, description + replacement + insecure, kind === "generate" ? "Generate and show once"
      : kind === "import" ? "Import key" : enabled ? "Enable authentication" : "Disable authentication", !!replacement || !info.secure_commissioning)) return;
    const args = { scope, operation_id: randomUuid(), acknowledge_insecure_provisioning: !info.secure_commissioning };
    if (kind === "set_enabled") { args.enabled = enabled; args.acknowledge_network_key = enabled; }
    else { args.acknowledge_replacement = info.record.configured; if (kind === "import") args.key = radioKeyInput.value; }
    try {
      const result = await api.request(`radio.key.${kind}`, args);
      if (Object.hasOwn(args, "key")) args.key = "";
      if (result.generated_key) { showGeneratedRadioKey(result.generated_key); result.generated_key = null; }
      state.radioKey.record = result.metadata;
      state.radioKey.scope.generation = result.metadata.generation;
      state.radioKeyError = null;
      radioKeyInput.value = "";
      render();
      setNotice(kind === "set_enabled"
        ? `Authentication ${enabled ? "enabled" : "disabled"} for the next engine start. The engine remains stopped.`
        : result.replayed ? "Key save confirmed. A previously generated key cannot be displayed again."
        : "Key saved. Authentication remains disabled; provision the matching network key before enabling it.", "success");
    } catch (error) {
      if (Object.hasOwn(args, "key")) args.key = "";
      state.radioKeyUncertain = ["timeout", "disconnected", "key_commit_unknown"].includes(error.code);
      state.radioKeyError = state.radioKeyUncertain
        ? "The key-write outcome is unknown. Refresh key status before another change. A generated key whose display was lost cannot be recovered through the API."
        : explainError(error);
      render();
      throw error;
    }
  });
}

function renderRadioKeys() {
  const info = state.radioKey;
  const body = el("div", { className: "surface-body" },
    el("p", {}, "TAA1 authenticates this subscriber to the radio network. The same key must be provisioned in the SwMI; this is not the portal password."),
    el("div", { className: "actions" }, button("Refresh key status", () => operation(async () => {
      const uncertain = state.radioKeyUncertain;
      await refreshRadioKeyStatus();
      if (state.radioKey) state.radioKeyUncertain = false;
      render();
      if (uncertain && state.radioKey) setNotice("Key metadata reread. This does not recover a lost generated-key display. Keep authentication disabled unless you already have the matching network key; replace it only through an explicit coordinated write.", "warning");
    }), { "data-online": true })));
  if (state.radioKeyError) body.append(notice(state.radioKeyError, "error"));
  if (info?.configured_on_host) {
    body.append(facts([
      ["Bound subscriber", `ISSI ${info.identity.issi}, MCC ${info.identity.mcc}, MNC ${info.identity.mnc}`],
      ["Stored key", info.record.configured ? "Provisioned; cannot be read back" : "Not provisioned"],
      ["Authentication at next start", info.record.enabled ? "Enabled" : "Disabled"],
    ]));
    if (!info.commissioning_allowed) body.append(notice(info.reason, "warning"));
    else if (state.status?.engine?.state !== "stopped") body.append(notice("Stop the engine safely before changing its key. A fault is not sufficient while automatic retries may still be pending.", "warning"));
    if (!radioKeyInput) radioKeyInput = el("input", {
      id: "import-radio-key", type: "password", autocomplete: "off", spellcheck: "false", maxlength: 256,
      "aria-describedby": "import-radio-key-help", "data-radio-key": true,
      onInput: () => radioKeyInput.removeAttribute("aria-invalid"),
    });
    body.append(el("div", { className: "subsection" },
      el("label", { for: "import-radio-key" }, "Import a TAA1 key"), radioKeyInput,
      el("p", { id: "import-radio-key-help", className: "help" }, "Exactly 32 hexadecimal characters. The supplied key is never returned and is not saved in a browser draft."),
      el("div", { className: "actions" },
        button("Import key", () => writeRadioKey("import"), { "data-radio-key": true }),
        button("Generate new key", () => writeRadioKey("generate"), { "data-radio-key": true }),
        button("Clear input", () => { radioKeyInput.value = ""; }, { disabled: state.busy }))),
      el("div", { className: "actions" }, button(info.record.enabled ? "Disable authentication" : "Enable authentication",
        () => writeRadioKey("set_enabled"), { "data-radio-key": true, "data-key-required": true })),
      el("p", { className: "help" }, "Keys are excluded from settings exports and database backups. Back up private host key files separately. Host-administrator access can still extract software-held keys."));
  } else if (!state.radioKeyError) body.append(notice(info?.reason || "Refresh key status to check local key storage and commissioning access.", "warning"));
  return surface("Radio authentication", "Write-only import, one-time generation, and separate activation.", body);
}

function renderMaintenance() {
  const result = el("div", {}, heading("Maintenance", "Import settings, manage backups, and check the station."));
  const grid = el("div", { className: "maintenance-grid" });
  grid.append(surface("Host configuration", "Read-only. Change these settings locally in host TOML.", el("div", { className: "surface-body" },
    facts([
      ["Host schema", state.bootstrap?.schema_version],
      ["Listener address", state.bootstrap?.bind],
      ["Listener port", state.bootstrap?.port],
      ["Editor enabled", state.bootstrap?.editor_enabled],
      ["Authentication configured", state.bootstrap?.authentication_configured],
      ["TLS configured", state.bootstrap?.tls_configured],
    ]),
    el("div", { className: "actions" }, button("Hardware details (read-only)", () => { location.hash = "device"; })))));
  const exportBody = el("div", { className: "surface-body" },
    el("p", {}, "Full station JSON includes subscriber identity. Portable codeplugs omit it. Neither includes host hardware, contacts, or history. Keep these files private."),
    el("div", { className: "actions" },
      button("Export portable codeplug", () => operation(async () => {
        const exported = await api.request("maintenance.export", { format: "codeplug_json" });
        downloadJson(exported.document, "magentastation-codeplug.json");
      }), { "data-online": true }),
      button("Export saved JSON", () => operation(async () => {
        const exported = await api.request("maintenance.export", { format: "station_json" });
        downloadJson(exported.document, "magentastation-saved.json");
      }), { "data-online": true }),
      button("Export legacy TOML", () => operation(async () => {
        const exported = await api.request("maintenance.export", { format: "legacy_toml" });
        download(exported.document, "magentastation-legacy-export.toml", "application/toml");
        setNotice("Legacy TOML exported. This is not a database backup and does not include shared history. Check legacy format limitations before importing elsewhere.", "warning");
      }), { "data-online": true }),
      button("Export local draft", exportLocalDraft, { disabled: !draft.document })));
  const file = el("input", { type: "file", accept: ".json,application/json", className: "file-input", id: "aggregate-import" });
  exportBody.append(el("div", { className: "subsection" }, el("label", { for: "aggregate-import" }, "Load portable codeplug or full station JSON into the local draft"),
    file, el("p", { className: "help" }, "Portable files keep your subscriber edits. Full station files replace them. Nothing takes effect until Write. Old contacts wait for separate import in Contacts; old hardware settings are never installed."),
    el("div", { className: "actions" }, button("Load into draft", () => importJsonFile(file.files[0]), { "data-online": true }))));
  const legacyFile = el("input", { id: "legacy-import", type: "file", accept: ".toml,text/plain,application/toml", className: "file-input" });
  exportBody.append(el("div", { className: "subsection" },
    el("label", { for: "legacy-import" }, "Load legacy TOML"),
    legacyFile,
    el("p", { className: "help" }, "Converts old radio settings and shows any warnings. Host settings are not imported."),
    el("div", { className: "actions" }, button("Validate legacy import", () => operation(async () => {
      if (!draft.document) throw new StationError("invalid_request", "Load a saved revision before staging an import.");
      const file = legacyFile.files[0];
      if (!file || file.size > 768 * 1024) throw new StationError("invalid_request", "Choose a TOML file no larger than 768 KiB.");
      if (!await confirmAction("Stage legacy import?", "Replace your local radio draft with the station-converted legacy document? Review subscriber/hardware changes, migration warnings, and restart impact before saving.", "Stage import")) return;
      const imported = await api.request("maintenance.import", { format: "legacy_toml", document: await file.text(), base_revision: clone(draft.base) });
      if (!imported.document) throw new StationError("protocol", "The station did not return the typed imported document for review.");
      remember(); draft.document = clone(imported.document); changed();
      addressBook.queueImport(imported.contacts || [], file.name);
      state.fieldErrors.clear(); state.rawValues.clear();
      if (!draft.staged(imported, draft.generation)) throw new StationError("conflict", "The import base no longer matches this draft.");
      state.serverErrors = imported.validation.errors || [];
      location.hash = "talkgroups"; render();
      setNotice([...(imported.import_warnings || []), "Radio settings loaded into the draft.",
        imported.contacts?.length ? "Contacts are waiting for a separate import in Contacts." : ""].filter(Boolean).join(" "), "warning");
    }, { draftWrite: true }), { "data-online": true }))));
  grid.append(surface("Configuration import & export", "Save or open radio settings files. These are not database backups.", exportBody));
  grid.append(renderBackups());
  grid.append(renderRadioKeys());
  grid.append(surface("Engine maintenance", "Start uses the boot-selected version, not newer saved-only edits.", el("div", { className: "surface-body" },
    facts([
      ["Engine state", state.status?.engine?.state, state.status?.engine?.reason],
      ["Boot-selected revision", revisionLabel(state.saved?.boot_selected)],
    ]),
    el("div", { className: "actions" },
      button("Start boot-selected engine", () => operation(async () => {
        if (!await confirmAction("Start boot-selected engine?", "Start the station's explicitly boot-selected radio configuration? With a real radio backend this can perform network/RF procedures. This is separate from saving and does not apply the latest saved draft.", "Start selected engine")) return;
        const result = await api.request("engine.start");
        await refreshStation(); render();
        setNotice(`Engine start ${result.state}. Await a matching initialization acknowledgement; this is not network registration.`, "warning");
      }), { "data-online": true }),
      button("Stop engine safely", () => operation(async () => {
        if (!await confirmAction("Stop the radio engine?", "Stop the engine without forcing disruption of an active call? The server refuses unsafe admission. Management, saved programming, and shared history remain separate.", "Stop engine", true)) return;
        const result = await api.request("engine.stop", { allow_disruption: false });
        await refreshStation(); render(); setNotice(`Engine ${result.state}.`, "warning");
      }), { className: "danger", "data-online": true })))));
  grid.append(surface("Diagnostics", "Status reported by the station.", el("div", { className: "surface-body" },
    el("div", { className: "actions" },
      button("Refresh diagnostics", () => operation(async () => { await refreshStation(); render(); }), { "data-online": true }),
      button("Download diagnostics", () => downloadJson({ status: state.status, health: state.health }, "magentastation-diagnostics.json"), { disabled: !state.status && !state.health })),
    el("details", { className: "subsection" }, el("summary", {}, "Station status and capabilities"),
      el("pre", { className: "json-view" }, JSON.stringify(state.status, null, 2))),
    el("details", { className: "subsection" }, el("summary", {}, "Health details"),
      el("pre", { className: "json-view" }, JSON.stringify(state.health, null, 2))))));
  grid.append(renderRecovery());
  result.append(grid); return result;
}

function renderBackups() {
  const body = el("div", { className: "surface-body" },
    el("p", {}, "Backups include radio settings, contacts, messages, calls, and saved preferences. Back up host TOML, hardware setup, credentials, and certificates separately."),
    el("div", { className: "actions" },
      button("Create device backup", () => operation(async () => {
        const backup = await api.request("maintenance.backup");
        state.backups = (await api.request("maintenance.list_backups")).backups;
        render(); setNotice(`Device backup ${backup.id} created (${readableBytes(backup.bytes)}). Protect backups as shared operator data.`, "success");
      }), { "data-online": true }),
      button("List device backups", () => operation(async () => {
        state.backups = (await api.request("maintenance.list_backups")).backups; render();
      }), { "data-online": true })));
  if (state.backups) {
    if (!state.backups.length) body.append(empty("No device backups reported", "Create a backup before maintenance, migrations, or recovery."));
    for (const backup of state.backups) {
      body.append(el("div", { className: "subsection" }, el("h3", { className: "mono" }, backup.id),
        el("p", { className: "help" }, readableBytes(backup.bytes)),
        el("div", { className: "actions" }, button("Restore this backup", () => operation(async () => {
          if (!await confirmAction("Restore station database backup?", `Restore backup ${backup.id}? Database radio configuration, messages, call history, outbox and preferences roll back to the backup point. Host TOML and hardware are not restored. Old cursors become invalid; pending sends require explicit resolution, not automatic retry. The engine must be safely stopped and will not start automatically.`, "Restore full backup", true)) return;
          const restored = await api.request("maintenance.restore", { id: backup.id, allow_disruption: false });
          draft.stage = null; draft.conflict = !!draft.document;
          state.historyInvalid = true; state.historyStale = true;
          await refreshStation(); render();
          setNotice(`Backup restored. Engine start is a separate operation. Reset history and deliberately reload programming before editing the recovered station.${restored.report_references_quarantined ? " Report references are quarantined until explicit retirement of old correlation context." : ""}`, "warning");
        }), { className: "danger", "data-online": true }))));
    }
  }
  return surface("Backup & restore", "A configuration export is not a full database backup.", body);
}
function renderRecovery() {
  const body = el("div", { className: "surface-body" },
    el("p", {}, "Do not delete or replace files to fix a database error. Keep the database, its binding file, journals, and backups. Recovery never starts the radio automatically."),
    facts([["Store state", state.status?.storage?.state, state.status?.storage?.reason]]));
  if (state.status?.storage?.state !== "ready") {
    body.append(notice("An unavailable database is not proof of a first installation. Keep the existing files and backups. New station setup is only for a verified new installation, not a way to repair or replace missing data.", "warning"));
    for (const [title, op, description] of [
      ["Finalize interrupted initialization", "store.finalize_initialization", "Finalize only a pending database/binding provisioning operation that the host can validate. This does not authorize creation of an empty replacement store."],
      ["Adopt existing store", "store.adopt", "Validate and bind an existing unbound database. Do not adopt an unexpected or untrusted database. The host checks identity, schema, and recovery preconditions."],
    ]) body.append(el("div", { className: "subsection" }, el("h3", {}, title), el("p", { className: "help" }, description),
      el("div", { className: "actions" }, button(title, () => operation(async () => {
        if (!await confirmAction(`${title}?`, `${description} Engine start remains a separate explicit operation.`, title, true)) return;
        await api.request(op); await refreshStation(); render();
        setNotice("The station completed the recovery operation. Inspect current status before starting the engine.", "warning");
      }), { className: "danger", "data-online": true }))));
  }
  const setupFile = el("input", { id: "new-station-file", type: "file", accept: ".json,application/json", className: "file-input" });
  body.append(el("details", { className: "subsection" }, el("summary", {}, "New station setup"),
    el("p", {}, "For a verified new installation only. Supply full station version 2 JSON. The host must already have its hardware and safety limits configured. This creates a new store; it cannot replace existing files or start the radio."),
    el("label", { for: "new-station-file" }, "New station JSON"), setupFile,
    el("div", { className: "actions" }, button("Create new station store", () => operation(async () => {
      const file = setupFile.files[0];
      if (!file || file.size > 768 * 1024) throw new StationError("invalid_request", "Choose a full station JSON file no larger than 768 KiB.");
      let document;
      try { document = JSON.parse(await file.text()); }
      catch { throw new StationError("invalid_request", "The selected file is not valid JSON."); }
      if (document?.schema_version !== DOCUMENT_VERSION || !document.subscriber || !document.codeplug ||
        Object.hasOwn(document, "device") || Object.hasOwn(document.codeplug, "contacts")) {
        throw new StationError("invalid_request", "Supply full station version 2 JSON, without host hardware or embedded contacts. Contacts are saved separately after setup.");
      }
      if (!await confirmAction("Create a new station store?", "Use this only for a verified new installation. Create a new store from this file? Existing files will not be replaced. The radio will remain stopped.", "Create new store", true)) return;
      try { await api.request("store.initialize", { document }); }
      catch (error) {
        setNotice(`New station setup was not confirmed. ${explainError(error)} Existing files must be kept.`, "error");
        return;
      }
      await refreshStation(); addressBook.onReconnect(); render();
      setNotice("Station store created. The radio has not been started. Import contacts separately if needed.", "success");
    }), { "data-online": true }))));
  return surface("Database recovery", "Keep existing data. Recovery and new-station setup are separate actions.", body);
}

function render() {
  const keyFocused = radioKeyInput && document.activeElement === radioKeyInput;
  const keySelection = keyFocused ? [radioKeyInput.selectionStart, radioKeyInput.selectionEnd] : null;
  const openMaintenancePanels = state.area === "maintenance" ? new Set(
    [...$("#content").querySelectorAll("details[open]")].map((panel) => panel.querySelector("summary")?.textContent)) : null;
  $(".workspace").dataset.area = state.locked ? "locked" : state.area;
  $(".topbar").hidden = state.locked;
  syncSectionNavigation();
  if (!state.locked) {
    const menu = $("#module-list");
    if (!menu.childElementCount) menu.append(...[
      ["Groups & scanning", ["talkgroups", "scanlists"]],
      ["Networks & acquisition", ["networks", "frequency_lists"]],
      ["Contacts & services", ["contacts", "gateways"]],
      ["General", ["subscriber", "startup", "advanced"]],
    ].map(([title, ids]) => el("section", { className: "section-group" }, el("h3", {}, title), ids.map((id) =>
      el("a", { href: `#${id}`,
        onClick: () => {
          closeSections(false); focusSectionContent = true;
          if (location.hash === `#${id}`) {
            state.area = "programming"; state.domain = id; state.editingGroup = null; render(); focusMainContent(); focusSectionContent = false;
          }
        } }, domains.find((item) => item.id === id).title)))));
    for (const link of menu.querySelectorAll("a")) {
      if (state.area === "programming" && link.hash === `#${state.domain}`) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    }
  }
  if (state.locked) return;
  fieldId = 0;
  $("#content").setAttribute("aria-busy", String(state.loading));
  const pages = { overview: renderOverview, programming: renderProgramming, history: renderHistory, maintenance: renderMaintenance };
  $("#content").replaceChildren(pages[state.area]());
  if (keyFocused && radioKeyInput.isConnected) {
    radioKeyInput.focus({ preventScroll: true }); radioKeyInput.setSelectionRange(...keySelection);
  }
  if (openMaintenancePanels) for (const panel of $("#content").querySelectorAll("details")) {
    if (openMaintenancePanels.has(panel.querySelector("summary")?.textContent)) panel.open = true;
  }
  for (const item of $("#main-nav").querySelectorAll("a")) {
    if (item.hash === `#${state.area}`) item.setAttribute("aria-current", "page");
    else item.removeAttribute("aria-current");
  }
  updateActions();
}
function route() {
  const hash = location.hash.slice(1);
  if (domains.some((domain) => domain.id === hash)) {
    state.area = "programming";
    state.domain = hash === "folders" ? "talkgroups" : hash;
    state.editingGroup = null;
  } else {
    state.area = ["overview", "history", "maintenance"].includes(hash) ? hash : "programming";
    if (state.area === "programming") state.domain = "talkgroups";
  }
  closeSections(false);
  if (state.area !== "maintenance") clearRadioKeySecrets();
  render();
  if (state.area === "maintenance" && state.connected) {
    refreshRadioKeyStatus().then(() => { if (state.area === "maintenance") render(); });
  }
  if (focusSectionContent) { focusMainContent(); focusSectionContent = false; }
}

api.addEventListener("connection", ({ detail }) => {
  state.connected = detail.state === "connected";
  $("#connection").dataset.state = detail.state;
  $("#connection").textContent = detail.state === "connected" ? "Connected" : detail.state === "connecting" ? "Connecting…" : "Offline";
  $("#connection").setAttribute("aria-label", $("#connection").textContent);
  $("#connection").title = $("#connection").textContent;
  if (detail.state === "offline" && !state.locked) {
    draft.stage = null;
    setNotice("Disconnected. Your draft is preserved in this page. Re-authenticate and inspect station state; no saves or radio actions will be replayed.", "warning");
    $("#disconnect").textContent = "Reconnect";
  }
  updateActions();
});
api.addEventListener("snapshot", ({ detail }) => {
  state.status = detail.status; state.health = detail.health;
  state.statusObservedAt = Date.now(); state.healthObservedAt = Date.now();
});
api.addEventListener("event", ({ detail }) => {
  if (detail.event === "messages.rejected") {
    setNotice(`Message was saved but radio admission failed: ${detail.payload?.reason || "station rejected the queued message"}`, "error");
    state.historyStale = true;
  }
  if (detail.event === "contacts.changed") {
    addressBook.onChange(detail.payload);
    if (detail.payload?.deleted) scheduleRefresh("operator");
  } else scheduleRefresh(detail.event);
});
api.addEventListener("resync", () => {
  addressBook.onReconnect();
  state.historyStale = true;
  setNotice("A live event sequence gap was detected. Refreshing authoritative status; history needs an explicit refresh.", "warning");
  scheduleRefresh();
});
api.addEventListener("fault", ({ detail }) => {
  if (!state.locked) showError(detail);
});
async function connectStation(credential) {
  if ($("#connect").disabled) return;
  $("#credential").value = "";
  $("#credential").disabled = true;
  $("#credential").removeAttribute("aria-invalid");
  $("#connect").disabled = true;
  $("#connect").textContent = "Connecting...";
  $("#auth-form").setAttribute("aria-busy", "true");
  $("#auth-error").hidden = true;
  try {
    await api.connect(credential);
    state.locked = false; state.connected = true; state.loading = true;
    $("#auth").hidden = true; $("#station").hidden = false; $("#disconnect").hidden = false;
    $("#disconnect").textContent = state.openAccess ? "Disconnect" : "Lock";
    setNotice(); route();
    await refreshStation();
    addressBook.onReconnect();
    state.loading = false; render();
    focusMainContent();
  } catch (error) {
    api.close(); state.connected = false;
    $("#connection").textContent = "Not connected";
    $("#connection").setAttribute("aria-label", "Not connected"); $("#connection").title = "Not connected";
    $("#auth-error").textContent = explainError(error); $("#auth-error").hidden = false;
    if (error.code === "unauthorized") $("#credential").setAttribute("aria-invalid", "true");
  } finally {
    $("#credential").disabled = false; $("#connect").disabled = false;
    $("#connect").textContent = state.openAccess ? "Connect" : "Unlock station";
    $("#auth-form").setAttribute("aria-busy", "false");
    if (state.locked) (state.openAccess ? $("#connect") : $("#credential")).focus();
  }
}
$("#auth-form").addEventListener("submit", (event) => {
  event.preventDefault();
  if (state.openAccess) checkAccess();
  else connectStation($("#credential").value);
});
$("#credential").addEventListener("input", () => $("#credential").removeAttribute("aria-invalid"));
$("#disconnect").addEventListener("click", () => {
  clearRadioKeySecrets();
  state.radioKey = null; state.radioKeyError = null;
  api.close(); state.connected = false; state.locked = true; draft.stage = null;
  $("#auth").hidden = false; $("#station").hidden = true; $("#disconnect").hidden = true;
  $("#connection").textContent = "Locked"; $("#connection").dataset.state = "offline";
  $("#connection").setAttribute("aria-label", "Locked"); $("#connection").title = "Locked";
  $("#auth-error").hidden = true; $("#credential").removeAttribute("aria-invalid");
  render();
  (state.openAccess ? $("#connect") : $("#credential")).focus();
});
$(".skip-link").addEventListener("click", (event) => {
  event.preventDefault(); focusMainContent();
});
window.addEventListener("hashchange", route);
$("#undo").addEventListener("click", undoEdit);
$("#write").addEventListener("click", () => writeDraft());
for (const link of $("#main-nav").querySelectorAll("a")) link.addEventListener("click", () => {
  closeSections(false); focusSectionContent = true;
  if (location.hash === link.hash) { focusMainContent(); focusSectionContent = false; }
});
document.addEventListener("dragend", () => {
  for (const node of document.querySelectorAll(".drop-before, .drop-folder, .drop-end, .dragging")) {
    node.classList.remove("drop-before", "drop-folder", "drop-end", "dragging");
  }
});
$("#section-toggle").addEventListener("click", () => {
  if (state.locked) return;
  returnSectionFocus = true;
  $("#section-drawer").showModal();
  $("#section-toggle").setAttribute("aria-expanded", "true");
});
$("#section-close").addEventListener("click", () => closeSections());
$("#section-drawer").addEventListener("close", () => {
  $("#section-toggle").setAttribute("aria-expanded", "false");
  if (returnSectionFocus && !$("#section-toggle").hidden) $("#section-toggle").focus();
});
sectionMedia.addEventListener("change", syncSectionNavigation);
new ResizeObserver(() => {
  document.documentElement.style.setProperty("--app-header-height", `${$(".topbar").offsetHeight}px`);
}).observe($(".topbar"));
window.addEventListener("keydown", (event) => {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k" && !state.locked && !$("#editor-dialog").open) {
    event.preventDefault();
    if (state.area !== "programming" || state.domain !== "talkgroups") { location.hash = "talkgroups"; }
    else if (state.editingGroup) { state.editingGroup = null; render(); }
    setTimeout(() => $("#find-folders")?.focus(), 0);
  }
});
window.addEventListener("beforeunload", (event) => {
  if (!draft.dirty && !state.fieldErrors.size && !addressBook.hasUnsaved() && !radioKeyInput?.value && !radioKeyDialog?.open) return;
  event.preventDefault(); event.returnValue = "";
});
setInterval(() => {
  const age = $("#snapshot-age");
  if (age && state.statusObservedAt) age.textContent = `Status snapshot received ${Math.max(0, Math.floor((Date.now() - state.statusObservedAt) / 1000))} seconds ago. ${state.connected ? "Refresh for a new observation." : "Offline; this is not current health."}`;
}, 1000);
$("#auth-address").textContent = location.host;
$("#auth-transport").hidden = location.protocol !== "http:";
$("#auth-tls-help").hidden = location.protocol !== "https:";
route();
async function checkAccess() {
  $("#connect").disabled = true;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 2000);
  try {
    const response = await fetch("/health", { cache: "no-store", signal: controller.signal });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const access = await response.json();
    if (access.service !== "magentastation-host" || access.alive !== true) throw new Error("Invalid station access response");
    if (access.authentication_required !== undefined && typeof access.authentication_required !== "boolean") {
      throw new Error("Invalid station access mode");
    }
    state.openAccess = access.authentication_required === false;
  } catch (error) {
    state.openAccess = false;
    $("#auth-error").textContent = `Could not check station access mode: ${error.message}. You can try connecting with a credential.`;
    $("#auth-error").hidden = false;
  } finally {
    clearTimeout(timer);
    $("#auth-form").hidden = false;
    $("#access-warning").hidden = !state.openAccess;
    $("#credential-field").hidden = state.openAccess;
    $("#credential").required = !state.openAccess;
    $("#auth-title").textContent = state.openAccess ? "Connect to station" : "Unlock station";
    $(".auth-heading p").textContent = state.openAccess
      ? "No credential required. Anyone with network access can manage and control this station."
      : "Enter your credential to manage this station.";
    $("#connect").textContent = state.openAccess ? "Connect" : "Unlock station";
    $(".setup-help p").textContent = state.openAccess
      ? "Use the station address supplied by its administrator. This station does not require a credential."
      : "Ask the station administrator for its address and a management credential.";
    if (location.protocol === "http:") $("#auth-transport").textContent = state.openAccess
      ? "Unencrypted connection. HTTP does not encrypt station traffic."
      : "Unencrypted connection. HTTP does not encrypt your credential or traffic. Only continue on a network you trust.";
    $("#connect").disabled = false;
  }
  if (state.openAccess) await connectStation(null);
}
checkAccess();

import { StationApi, StationError, explainError } from "./api.js";
import {
  Draft, clone, domains, getPath, setPath, recordFields, singletonFields,
  newRecord, ordered, referencesTo, parseField, sameRevision, revisionLabel, revisionDetail,
} from "./model.js";

const $ = (selector) => document.querySelector(selector);
const api = new StationApi();
const draft = new Draft();
const state = {
  area: "programming", domain: "networks", connected: false, locked: true,
  status: null, health: null, saved: null, loading: false, busy: false,
  fieldErrors: new Map(), rawValues: new Map(), serverErrors: [],
  historyKind: "messages", history: null, historyCursor: null,
  historyLoading: false, historyStale: false, historyInvalid: false, backups: null,
  operator: null,
  statusObservedAt: null, healthObservedAt: null,
  selections: new Map(), filters: new Map(),
};
let fieldId = 0;
let refreshTimer = null;
let refreshInFlight = false;

function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(attrs)) {
    if (value === undefined || value === null || value === false) continue;
    if (name === "className") node.className = value;
    else if (name === "text") node.textContent = value;
    else if (name.startsWith("on")) node.addEventListener(name.slice(2).toLowerCase(), value);
    else if (name === "checked" || name === "disabled" || name === "readOnly") node[name] = value;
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
  setNotice(explainError(error), "error");
  announce("Operation failed. Your local draft has not been discarded.");
}
function heading(title, description, actions = []) {
  return el("div", { className: "section-heading" },
    el("div", {}, el("h1", {}, title), el("p", {}, description)),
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
  $("#confirmation-title").textContent = title;
  $("#confirmation-body").textContent = body;
  $("#confirmation-accept").textContent = accept;
  $("#confirmation-accept").className = danger ? "danger" : "primary";
  return new Promise((resolve) => {
    dialog.addEventListener("close", () => resolve(dialog.returnValue === "confirm"), { once: true });
    dialog.showModal();
  });
}
async function operation(work, { draftWrite = false } = {}) {
  if (state.busy) return;
  state.busy = true;
  setNotice();
  updateActions();
  try { await work(); }
  catch (error) {
    if (error.code === "conflict" && draftWrite) {
      draft.conflict = true; draft.stage = null; setNotice(); render();
      announce("Configuration conflict. Your draft is preserved and cannot overwrite the saved revision.");
    } else if (error.code === "conflict") {
      setNotice("The shared station record changed. Refresh its current version before trying again; no overwrite was made.", "error");
    } else showError(error);
  }
  finally { state.busy = false; updateActions(); }
}
function updateActions() {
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
  for (const control of document.querySelectorAll("[data-save]")) {
    control.disabled = !state.connected || state.busy || !draft.stage || draft.conflict || state.fieldErrors.size > 0;
  }
  for (const control of document.querySelectorAll("[data-stage]")) {
    control.disabled = !state.connected || state.busy || !draft.dirty || draft.conflict || state.fieldErrors.size > 0;
  }
  for (const control of document.querySelectorAll("[data-apply]")) control.disabled = !state.connected || state.busy || !state.saved;
  const status = $("#draft-status");
  if (status) {
    status.textContent = draft.conflict ? "Conflict · draft preserved" : state.fieldErrors.size ? "Invalid fields · draft not saved"
      : draft.stage ? "Validated · ready to save" : draft.dirty ? "Unsaved local draft" : "Saved · no local changes";
    status.className = `badge ${draft.conflict || state.fieldErrors.size ? "error" : draft.dirty ? "warning" : ""}`;
  }
  const review = $("#stage-review");
  if (review && !draft.stage) review.remove();
}
function changed() {
  draft.changed();
  state.serverErrors = [];
  updateActions();
}
async function readSaved({ replace = false } = {}) {
  const result = await api.request("config.read");
  state.saved = result;
  if (!draft.document || replace || !draft.dirty && state.fieldErrors.size === 0) {
    draft.load(result);
    state.fieldErrors.clear();
    state.rawValues.clear();
    state.serverErrors = [];
  } else if (!sameRevision(draft.base, result.revision)) {
    draft.conflict = true;
    draft.stage = null;
  }
  return result;
}
async function refreshStation({ config = true } = {}) {
  if (!state.connected || refreshInFlight) return;
  refreshInFlight = true;
  const reads = [
    api.request("host.status").then((value) => { state.status = value; state.statusObservedAt = Date.now(); }),
    api.request("host.health").then((value) => { state.health = value; state.healthObservedAt = Date.now(); }),
    api.request("operator.read").then((value) => { state.operator = value; }),
  ];
  if (config) reads.push(readSaved());
  const results = await Promise.allSettled(reads);
  refreshInFlight = false;
  for (const result of results) if (result.status === "rejected") showError(result.reason);
}
function scheduleRefresh(event) {
  if (event === "history") {
    state.historyStale = true;
    if (state.area === "history") render();
  }
  if (refreshTimer) return;
  refreshTimer = setTimeout(async () => {
    refreshTimer = null;
    await refreshStation();
    if (state.area === "overview" || state.area === "maintenance") render();
    else {
      updateActions();
      if (draft.conflict && state.area === "programming") {
        setNotice("Another frontend saved a different revision. Your draft is preserved. Export it, then reload saved and reapply changes deliberately; no stale overwrite is allowed.", "error");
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
    button("Review programming", () => { location.hash = "programming"; }),
  ]));
  const grid = el("div", { className: "status-layout" });
  grid.append(surface("Host & storage", "Device management remains available independently of the radio.", el("div", { className: "surface-body" }, facts([
    ["Host service", health?.host?.state ? labelize(health.host.state) : "Unavailable", health?.host?.uptime_ms !== undefined ? `Uptime ${(health.host.uptime_ms / 1000).toFixed(0)} seconds` : "No host observation reported"],
    ["Station database", storage?.state ? labelize(storage.state) : "Unavailable", storage?.reason],
    ["Available disk", ...disk],
    ["Host memory", ...rss],
    ["History recording", health?.recording ? `${health.recording.dropped} detected drops` : "Unavailable", health?.recording?.unknown_tail ? "An uncertain crash tail exists; zero detected drops is not a zero-loss guarantee." : "No recording-loss evidence beyond what the station reports."],
  ]))));
  grid.append(surface("Radio engine", "Initialization is not proof of network registration.", el("div", { className: "surface-body" }, facts([
    ["Engine", engine?.state ? labelize(engine.state) : "Unavailable", engine?.reason],
    ["Configured backend", engine?.backend, engine?.backend === "None" ? "Offline management. No RF or simulated coverage." : null],
    ["Engine generation", engine?.generation],
    ["Engine restarts", engine?.restarts],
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
      ["Active revision", revisionLabel(active?.revision), active ? `Generation ${active.engine_generation}; initialized at host time ${active.initialized_ms} ms` : "No live acknowledgement reported"],
      ["Engine-loaded revision", revisionLabel(active?.engine_loaded_revision)],
      ["Applying target", state.saved?.applying ? revisionLabel(state.saved.applying.revision) : "None reported", state.saved?.applying?.state],
      ["Last known good", revisionLabel(state.saved?.last_good)],
    ]))));
  const operator = state.operator?.state;
  grid.append(surface("Portable operator state", "Shared device-owned choices, not programmed startup defaults or confirmed affiliations.", el("div", { className: "surface-body" },
    facts([
      ["Operator-state version", state.operator?.version],
      ["Selected TX talkgroup", operator?.selected_talkgroup, "Selection does not itself attach a group or grant PTT."],
      ["Selected contact", operator?.selected_contact],
      ["Selected folder", operator?.selected_folder],
      ["Remembered scanlists", operator ? operator.enabled_scanlists.join(", ") || "None" : null],
      ["Manual group intent", operator ? operator.manual_talkgroups.join(", ") || "None" : null],
      ["Selection mode", operator ? labelize(operator.selection_mode) : null],
      ["Resume on cold boot", operator?.resume_on_cold_boot, "PTT, grants, pending calls, and uncertain sends are never resumed."],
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
      el("input", { id, type: "checkbox", checked: value, "data-path": fullPath, onChange: (event) => store(event.target.checked) }), field.label));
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
            const next = [...(getPath(object, field.path) || [])];
            if (event.target.checked) next.push(option.id);
            else next.splice(next.indexOf(option.id), 1);
            store(next);
            if (field.ordered) render();
          } }), option.name || option.id));
      if (field.ordered && current.includes(option.id)) {
        const index = current.indexOf(option.id);
        const move = (offset) => {
          const next = [...current];
          [next[index], next[index + offset]] = [next[index + offset], next[index]];
          store(next); render();
        };
        choice.append(el("div", { className: "record-tools" },
          button("Move up", () => move(-1), { disabled: index === 0, "aria-label": `Move ${option.name} up in acquisition order` }),
          button("Move down", () => move(1), { disabled: index === current.length - 1, "aria-label": `Move ${option.name} down in acquisition order` })));
      }
      choices.append(choice);
    }
    const missing = current.filter((entry) => !options.some((option) => option.id === entry));
    for (const entry of missing) choices.append(notice(`Missing reference: ${entry}`, "error", [
      button("Remove missing reference", () => { store(current.filter((item) => item !== entry)); render(); }),
    ]));
    group.append(choices); wrapper.append(group);
  } else if (field.type === "map") {
    wrapper.append(el("label", {}, field.label));
    const entries = el("div", { className: "form-grid" });
    for (const [key, number] of Object.entries(value || {})) {
      const mapId = `field-${++fieldId}`;
      const mapError = el("p", { className: "field-error", hidden: true });
      const numberInput = el("input", { id: mapId, type: "number", step: field.decimal ? "any" : "1", value: number,
        onInput: (event) => {
          const parsed = parseField({ type: "number", min: field.min ?? -1000000, max: field.max ?? 1000000, decimal: field.decimal }, event.target.value);
          if (parsed.error) { invalid(`${key}: ${parsed.error}`); return; }
          store({ ...getPath(object, field.path), [key]: parsed.value });
        } });
      entries.append(el("div", {}, el("label", { for: mapId }, key), numberInput, mapError,
        button("Remove", () => {
          const next = { ...getPath(object, field.path) }; delete next[key]; store(next); render();
        }, { className: "quiet", "aria-label": `Remove ${field.label} ${key}` })));
    }
    const keyInput = el("input", { type: "text", placeholder: field.path === "codeplug.duplex" ? "Index 0–7" : "Gain element name", "aria-label": `New ${field.label} key` });
    wrapper.append(entries, el("div", { className: "actions" }, keyInput,
      button("Add element", () => {
        const key = keyInput.value.trim();
        if (!key || ["__proto__", "constructor", "prototype"].includes(key) ||
            field.path === "codeplug.duplex" && !/^[0-7]$/.test(key) ||
            Object.hasOwn(getPath(object, field.path), key)) {
          invalid("Use a new valid element name (duplex index 0–7)."); return;
        }
        store({ ...getPath(object, field.path), [key]: 0 }); render();
      })));
  } else {
    let control;
    if (field.type === "ref" || field.type === "select") {
      control = el("select", { id, "data-path": fullPath, "aria-describedby": description, onChange: (event) => {
        if (field.path === "device.backend" && event.target.value === "SoapySdr" && !draft.document.device.soapysdr) {
          event.target.value = value;
          setNotice("Import a validated device configuration with explicit selector, sample rate, and gains before selecting SoapySDR. No guessed hardware values have been inserted.", "warning");
          return;
        }
        store(event.target.value === "" && field.nullable ? null : event.target.value);
      } });
      const options = field.type === "select" ? field.options.map((entry) => ({ id: entry, name: entry }))
        : ordered(draft.document.codeplug[field.source]);
      if (field.nullable || !value) control.append(el("option", { value: "" }, field.nullable ? "None" : "Choose…"));
      for (const option of options) control.append(el("option", { value: option.id }, option.name || option.id));
      if (value && !options.some((option) => option.id === value)) control.append(el("option", { value }, `Missing: ${value}`));
      control.value = value ?? "";
    } else {
      control = el(field.type === "numbers" ? "textarea" : "input", {
        id, type: field.type === "number" ? "number" : "text",
        min: field.min, max: field.max, step: field.decimal ? "any" : field.type === "number" ? "1" : null,
        "data-path": fullPath, "aria-describedby": description, required: field.required,
        spellcheck: "false",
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

function renderRecords(domain) {
  const rows = draft.document.codeplug[domain.id];
  const add = (variant = null) => {
    const record = newRecord(domain.id, draft.document, variant);
    rows.push(record); state.selections.set(domain.id, record.id); state.filters.delete(domain.id);
    changed(); render(); document.querySelector(".record input")?.focus();
  };
  const addControls = domain.id === "frequency_lists" ? [
    button("Add list", () => add("list")), button("Add range", () => add("range")),
  ] : domain.id === "contacts" ? [
    button("Add ISSI contact", () => add("issi")), button("Add external", () => add("external")),
  ] : [button(`Add ${domain.singular}`, () => add())];
  const body = el("div", {});
  if (domain.id === "networks") body.append(el("div", { className: "surface-body" },
    fieldControl({ path: "codeplug.home_network", label: "Home network", type: "ref", source: "networks" }, draft.document)));
  if (domain.id === "frequency_lists") body.append(el("div", { className: "surface-body" },
    el("p", { className: "help" }, "Select and order acquisition lists in Startup policy. Adding a list here does not silently activate it.")));
  if (!rows.length) body.append(empty(`No ${domain.id.replaceAll("_", " ")} programmed`,
    `Add a ${domain.singular} to the local draft. Validate and save when ready.`));
  const sorted = ordered(rows);
  const selected = sorted.find((row) => row.id === state.selections.get(domain.id)) || sorted[0];
  if (selected) {
    state.selections.set(domain.id, selected.id);
    const row = selected;
    const position = sorted.indexOf(row);
    const index = rows.indexOf(row);
    const prefix = `codeplug.${domain.id}[${index}]`;
    const move = (offset) => {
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
      rows.splice(index, 1);
      clearRecordIssues(`${domain.id}:${row.id}`);
      state.selections.delete(domain.id); changed(); render();
    };
    const record = el("section", { className: "record", "aria-label": `${domain.singular} ${row.name || position + 1}` },
      el("div", { className: "record-heading" },
        el("div", {}, el("h3", { id: "selected-record-title", tabindex: "-1" }, row.name || `New ${domain.singular}`),
          el("p", { className: "help" }, `${recordSummary(domain.id, row)} · position ${position + 1} of ${sorted.length}`),
          el("details", { className: "object-identity" }, el("summary", {}, "Object identity"),
            el("code", {}, row.id))),
        el("div", { className: "record-tools" },
          button("↑", () => move(-1), { disabled: position === 0, "aria-label": `Move ${row.name || domain.singular} up` }),
          button("↓", () => move(1), { disabled: position === sorted.length - 1, "aria-label": `Move ${row.name || domain.singular} down` }),
          button("Duplicate", () => {
            const copy = clone(row);
            copy.id = `${domain.id.replaceAll("_", "-")}-${crypto.randomUUID()}`;
            copy.name = `${row.name || domain.singular} copy`;
            copy.order = Math.min(4294967295, sorted.at(-1).order + 10);
            rows.push(copy); state.selections.set(domain.id, copy.id); state.filters.delete(domain.id);
            changed(); render();
            setNotice("Duplicated into the local draft with a new stable ID. Assign any required unique radio identity before validating; nothing was saved.", "warning");
          }),
          button("Remove", remove, { className: "quiet", "aria-label": `Remove ${row.name || domain.singular}` }))),
      row.source ? el("p", { className: "help" }, row.source.kind === "range" ? "Carrier range" : "Explicit downlink list") : null,
      row.target ? el("p", { className: "help" }, row.target.kind === "external" ? "External number via gateway" : "Individual subscriber") : null,
      el("div", { className: "form-grid" }, recordFields(domain.id, row).map((field) => fieldControl(field, row, prefix, `${domain.id}:${row.id}`))));
    const filterId = `filter-${domain.id}`;
    const countId = `count-${domain.id}`;
    const tableBody = el("tbody", {});
    const picker = el("div", { className: "record-list", "aria-describedby": countId },
      el("table", { className: "records-table" }, el("thead", {}, el("tr", {}, el("th", { scope: "col" }, "Alias"), el("th", { scope: "col" }, "Identity / type"))), tableBody));
    const count = el("p", { id: countId, className: "help", role: "status" });
    const populate = (query) => {
      const filter = query.trim().toLocaleLowerCase();
      const matching = sorted.filter((item) => `${item.name || ""} ${item.id} ${recordSummary(domain.id, item)}`.toLocaleLowerCase().includes(filter));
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
    const search = el("input", { id: filterId, type: "search", placeholder: "Name, ID, or identity", value: state.filters.get(domain.id) || "",
      onInput: (event) => { state.filters.set(domain.id, event.target.value); populate(event.target.value); } });
    const indexPanel = el("div", { className: "record-index" },
      el("label", { for: filterId }, `Find ${domain.singular}`), search,
      count, picker, el("p", { className: "help" }, "Select an alias to edit its properties. Up/Down moves through the list."));
    populate(state.filters.get(domain.id) || "");
    body.append(el("div", { className: "record-browser" }, indexPanel, record));
  }
  return surface(domain.title, domain.description, body, el("div", { className: "actions compact" }, addControls));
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
    body.append(notice("Legacy seeds are authored diagnostics, not the current serving cell. Stored carrier hints do not enforce receive-only operation or duplex overrides.", "warning"));
    if (!draft.document.codeplug.features.home_display) body.append(button("Configure home display", () => {
      draft.document.codeplug.features.home_display = { enabled: false, pid: 130 }; changed(); render();
    }));
  }
  if (domain.id === "startup") body.append(notice("Startup defaults, remembered operator intent, and current affiliations are different. Saving these defaults does not attach groups now."));
  body.append(el("div", { className: "form-grid" }, singletonFields(domain.id, draft.document).map((field) => fieldControl(field, draft.document))));
  if (domain.id === "advanced") {
    const hints = draft.document.codeplug.legacy?.carrier_hints || [];
    const details = el("details", { className: "subsection" }, el("summary", {}, `Preserved legacy carrier hints (${hints.length})`),
      el("p", {}, "Read-only here; retained unchanged during typed editing. These hints do not imply implemented RF behavior."),
      el("pre", { className: "json-view" }, JSON.stringify(hints, null, 2)));
    body.append(details);
  }
  return surface(domain.title, domain.description, body);
}
function renderValidation() {
  const stage = draft.stage;
  const validation = stage?.validation || draft.validation;
  if (!validation) return null;
  const body = el("div", { className: "surface-body" });
  if (validation.errors?.length) body.append(notice("The draft is invalid. No station configuration has been saved.", "error"),
    el("ul", {}, validation.errors.map((error) => el("li", {}, el("code", {}, error.path), ` — ${error.message}`))));
  for (const warning of validation.warnings || []) body.append(notice(warning, "warning"));
  if (stage) {
    body.append(notice(stage.restart_required
      ? "Engine-effective changes require detach and an engine restart when explicitly applied. Saving this revision alone does not restart or select it for boot."
      : "The station reports no engine-effective change. Explicit Apply may publish metadata without RF restart only against a fresh matching engine.",
    stage.restart_required ? "warning" : ""));
    const paths = stage.diff?.changed_paths || [];
    body.append(el("h3", {}, "Changed fields"),
      paths.length ? el("ul", {}, paths.map((path) => el("li", {}, el("code", {}, path))))
        : el("p", { className: "help" }, "No changed paths reported by the station."),
      el("div", { className: "actions" },
        button("Save validated revision", saveDraft, { className: "primary", "data-save": true }),
        button("Continue editing", () => { draft.stage = null; render(); })));
  }
  return el("div", { id: stage ? "stage-review" : "validation-review", className: "review", tabindex: "-1" },
    surface(stage ? "Review before saving" : "Validation results", "Validation and staging do not save or activate programming.", body));
}
async function stageDraft() {
  await operation(async () => {
    if (state.fieldErrors.size) return;
    const generation = draft.generation;
    const result = await api.request("config.stage", { document: clone(draft.document), base_revision: clone(draft.base) });
    if (!draft.staged(result, generation)) {
      setNotice("The draft changed while validation was running. Validate the current draft again.", "warning"); return;
    }
    state.serverErrors = result.validation.errors || [];
    render(); $("#stage-review")?.focus(); announce("Validation finished. Review the diff before saving.");
  }, { draftWrite: true });
}
async function saveDraft() {
  await operation(async () => {
    if (!draft.stage || draft.conflict || state.fieldErrors.size) return;
    const stage = draft.stage;
    const result = await api.request("config.commit", { stage_id: stage.stage_id, expected_revision: clone(draft.base) });
    state.saved = { ...state.saved, revision: result.revision, document: result.document };
    draft.load(result); state.fieldErrors.clear(); state.rawValues.clear(); state.serverErrors = [];
    await refreshStation(); render();
    setNotice("Saved durably. This does not change the active or boot-selected revision. Use Apply saved revision when ready.", "success");
  }, { draftWrite: true });
}
async function applySaved() {
  await operation(async () => {
    const selected = clone(state.saved.revision);
    if (!await confirmAction("Apply saved revision?", `Apply revision ${revisionLabel(selected)}? The station will check the engine fingerprint and call state. Engine-effective changes detach and restart the radio; metadata-only changes may publish without a restart. Unsaved draft edits are not included.`, "Apply saved revision")) return;
    const result = await api.request("config.apply", { revision: selected, allow_disruption: false });
    await refreshStation(); render();
    setNotice(result.state === "active" ? "The station reports this revision active. Network registration remains a separate state."
      : `Apply ${result.state}. Active is not confirmed until the station acknowledges initialization of the pinned target.`, result.state === "active" ? "success" : "warning");
  });
}
async function reloadDraft() {
  if ((draft.dirty || state.fieldErrors.size) && !await confirmAction("Discard local draft?", "Load the latest saved station revision and discard all local unsaved edits? This cannot be undone.", "Discard and reload", true)) return;
  await operation(async () => { await readSaved({ replace: true }); render(); setNotice("Loaded the latest saved revision."); });
}
function renderProgramming() {
  const result = el("div", {}, heading("Programming", "Edit a local draft of the saved revision. Nothing is automatically saved or applied.",
    []));
  const file = el("input", { type: "file", accept: ".json,application/json", hidden: true, "aria-label": "Open codeplug file",
    onChange: (event) => importJsonFile(event.target.files[0]) });
  result.append(file, el("div", { className: "cps-toolbar", role: "toolbar", "aria-label": "Programming actions" },
    button("Read radio", reloadDraft, { "data-online": true, title: "Read the station's latest saved programming, not the live active projection" }),
    button("Open file…", () => file.click(), { disabled: !draft.document, title: "Open portable codeplug or full station JSON into a local draft" }),
    button("Save file", () => downloadJson(draft.document, "magentastation-local-draft.json"), { disabled: !draft.document, title: "Export a file only; does not write the radio" }),
    el("span", { className: "toolbar-divider", "aria-hidden": true }),
    button("Validate & review", stageDraft, { "data-stage": true }),
    button("Save revision", saveDraft, { "data-save": true }),
    button("Apply saved", applySaved, { className: "primary", "data-apply": true, disabled: !state.saved })));
  if (!draft.document) {
    result.append(state.loading ? loading("Loading saved programming…") : notice("No saved programming is available. Inspect Maintenance for database status and explicit setup/recovery options.", "warning"));
    return result;
  }
  const strip = el("dl", { className: "revision-strip" });
  for (const [name, revision] of [["Saved", state.saved?.revision], ["Boot selected", state.saved?.boot_selected], ["Live active", activeState()?.revision]]) {
    strip.append(el("div", {}, el("dt", {}, name), el("dd", {}, revisionNode(revision))));
  }
  result.append(strip);
  if (draft.conflict) result.append(notice("Conflict: another editor saved a new revision. Your local draft is preserved and cannot overwrite it. Export your draft, then reload saved and reapply your changes deliberately.", "error", [
    button("Export local draft", () => downloadJson(draft.document, "magentastation-local-draft.json")), button("Discard and reload saved", reloadDraft, { "data-online": true }),
  ]));
  if (!state.connected) result.append(notice("Offline editing. Your draft stays in memory; validation, saving, and Apply require an authenticated connection.", "warning"));
  const domain = domains.find((item) => item.id === state.domain);
  const editor = el("div", { className: "domain-editor" }, domain.singular ? renderRecords(domain) : renderSingleton(domain));
  editor.append(el("div", { className: "editor-footer" },
    el("span", { id: "draft-status", className: "badge", role: "status" }),
    el("div", { className: "actions" }, button("Validate & review", stageDraft, { className: "primary", "data-stage": true }))));
  const validation = renderValidation();
  if (validation) editor.append(validation);
  result.append(editor);
  if (state.saved && !sameRevision(state.saved.revision, activeState()?.revision)) {
    result.append(el("div", { className: "subsection" }, el("h2", {}, "Saved, not active"),
      el("p", { className: "help" }, "Apply selects the exact saved revision, not this page's unsaved draft. The server checks call-state safety; this browser never requests disruptive call interruption."),
      el("div", { className: "actions" }, button("Apply saved revision", applySaved, { "data-online": true }))));
  }
  return result;
}

function renderTree() {
  const mobile = el("select", { id: "programming-section", onChange: (event) => {
    state.domain = event.target.value; render(); $("#programming-section")?.focus();
  } }, domains.map((domain) => el("option", { value: domain.id }, domain.title)));
  mobile.value = state.domain;
  const tree = el("nav", { className: "domain-nav", "aria-label": "Programming domains" },
    el("h2", {}, "Radio programming"),
    el("div", { className: "mobile-domain" }, el("label", { for: "programming-section" }, "Programming section"), mobile));
  for (const [title, ids] of [
    ["Codeplug", ["networks", "frequency_lists", "folders", "talkgroups", "scanlists", "contacts", "gateways"]],
    ["Radio configuration", ["startup", "subscriber", "device", "advanced"]],
  ]) tree.append(el("details", { open: true }, el("summary", {}, title),
    ids.map((id) => {
      const domain = domains.find((item) => item.id === id);
      return button(domain.title, () => { state.domain = id; render(); }, { "aria-current": state.domain === id ? "true" : "false" });
    })));
  return tree;
}

async function importJsonFile(selected) {
  if (!draft.document) { setNotice("Read saved programming before opening a file.", "error"); return; }
  if (!selected || selected.size > 768 * 1024) { setNotice("Choose a JSON file no larger than 768 KiB.", "error"); return; }
  let document;
  try { document = JSON.parse(await selected.text()); }
  catch { setNotice("The selected file is not valid JSON.", "error"); return; }
  if (document?.schema_version !== 1 || !document.codeplug) {
    setNotice("This is not a supported version 1 codeplug or StationDocument.", "error"); return;
  }
  const portable = Object.keys(document).every((key) => ["schema_version", "codeplug"].includes(key));
  if (portable) document = { ...clone(draft.document), codeplug: document.codeplug };
  if (!await confirmAction("Replace local draft?", portable
    ? "Replace the local codeplug draft, preserving subscriber identity, hardware, legacy seeds, and shared history? Save and Apply remain separate."
    : "Replace all local draft radio settings, including subscriber identity and hardware? Shared history is not included. Save and Apply remain separate.", "Open into draft", true)) return;
  await operation(async () => {
    const validation = await api.request("config.validate", { document });
    if (!validation.valid) {
      draft.validation = validation; state.serverErrors = validation.errors || [];
      setNotice("File rejected by station validation. Your existing draft is preserved.", "error"); render(); return;
    }
    draft.document = clone(document); changed(); state.rawValues.clear(); state.fieldErrors.clear();
    location.hash = "programming"; render();
    setNotice("File opened into local draft only. Validate and review before saving a station revision.", "warning");
  });
}

function download(content, name, mime) {
  const url = URL.createObjectURL(new Blob([content], { type: mime }));
  const link = el("a", { href: url, download: name });
  document.body.append(link); link.click(); link.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
function downloadJson(value, name) { download(JSON.stringify(value, null, 2) + "\n", name, "application/json"); }

function renderHistory() {
  const result = el("div", {}, heading("Messages & calls", "Shared station-owned records, independent of which frontend is connected."));
  result.append(notice("History is not a live RF control surface. Admission or queuing is not proof of transmission, delivery, or reading."));
  result.append(el("div", { className: "tabs", "aria-label": "History type" },
    ["messages", "calls"].map((kind) => button(labelize(kind), () => {
      if (state.historyKind === kind) return;
      state.historyKind = kind; state.history = null; state.historyCursor = null; state.historyInvalid = false; render();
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
      "Immutable station ordering; wall time is shown only with clock-quality evidence.", body));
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
  const payload = body?.payload || [];
  const previewBytes = payload.slice(0, 2048);
  const hex = previewBytes.map((byte) => byte.toString(16).padStart(2, "0")).join(" ");
  const item = el("article", { className: "history-item" },
    el("div", { className: "history-item-header" },
      el("div", {}, el("h3", {}, `${labelize(record.direction)} ${body?.group ? "group " : ""}SDS`),
        el("div", { className: "history-meta" },
          el("span", {}, `Peer ${body?.peer ?? "unknown"}`),
          el("span", {}, `Destination ${body?.destination ?? "unknown"}`),
          el("span", {}, `Station order ${record.sequence}`))),
      el("span", { className: `badge ${record.outbox?.state === "unknown" ? "warning" : ""}` },
        record.outbox ? outboxLabels[record.outbox.state] || `Unrecognized outcome: ${record.outbox.state}` : record.is_read ? "Read locally" : "Unread")),
    el("p", { className: "help" }, timeLabel(body?.observed)));
  if (body) {
    item.append(el("p", { className: "help" }, `PID ${body.pid ?? "unknown"} · ${body.bit_length} valid bits · network ${body.mcc ?? "?"}/${body.mnc ?? "?"}`),
      el("details", {}, el("summary", {}, "Raw SDS payload"),
        el("pre", { className: "json-view" }, hex || "Empty payload"),
        payload.length > previewBytes.length ? el("p", { className: "help" }, "Preview limited to 2048 bytes. Export the record for the complete original bytes and valid bit length.") : null));
  } else item.append(el("p", { className: "help" }, "Message body unavailable; no text or addressing has been reconstructed."));
  item.append(el("p", { className: "help" }, "Read/unread is shared local operator state, not a transmitted remote read receipt."),
    recordActions(record, "message"));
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
    state.historyStale = false; state.historyInvalid = false;
  } catch (error) {
    if (["resync_required", "cursor_expired", "cursor_reset"].includes(error.code)) state.historyInvalid = true;
    showError(error);
  } finally { state.historyLoading = false; render(); }
}
async function checkHistoryChanges() {
  await operation(async () => {
    try {
      const changes = await api.request("history.changes", { cursor: clone(state.historyCursor), limit: 100 });
      state.historyCursor = changes.next;
      state.historyStale = state.historyStale || changes.entries.length > 0 || changes.has_more;
      render();
      if (!state.historyStale) setNotice("No durable history changes since this view's cursor.");
    } catch (error) {
      if (["resync_required", "cursor_expired", "cursor_reset"].includes(error.code)) { state.historyInvalid = true; render(); }
      throw error;
    }
  });
}

function renderMaintenance() {
  const result = el("div", {}, heading("Maintenance", "Inspect supported operations before import, backup, or recovery."));
  const grid = el("div", { className: "maintenance-grid" });
  grid.append(surface("Host configuration", "One authority for listener, authentication, and database location.", el("div", { className: "surface-body" },
    el("p", {}, "Host TOML settings are managed locally by the device administrator. Radio Apply does not edit listener addresses, origins, TLS, credentials, logging, or the database location."),
    el("p", { className: "help" }, "There is no raw filesystem editor or second SQLite settings authority in this browser."))));
  const exportBody = el("div", { className: "surface-body" },
    el("p", {}, "Download the complete typed saved revision or local draft. Full radio documents contain device-local identity and hardware configuration; handle them as sensitive programming data, not a portable codeplug."),
    el("div", { className: "actions" },
      button("Export portable codeplug", () => operation(async () => {
        const saved = await api.request("config.read");
        downloadJson({ schema_version: saved.document.schema_version, codeplug: saved.document.codeplug }, "magentastation-codeplug.json");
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
      button("Export local draft", () => downloadJson(draft.document, "magentastation-local-draft.json"), { disabled: !draft.document })));
  const file = el("input", { type: "file", accept: ".json,application/json", className: "file-input", id: "aggregate-import" });
  exportBody.append(el("div", { className: "subsection" }, el("label", { for: "aggregate-import" }, "Load portable codeplug or full station JSON into the local draft"),
    file, el("p", { className: "help" }, "Portable codeplug files preserve this station's subscriber, hardware, and legacy seeds. Full station files replace those draft domains too. Neither replaces shared history or takes effect without Save and Apply."),
    el("div", { className: "actions" }, button("Load into draft", () => importJsonFile(file.files[0]), { "data-online": true }))));
  const legacyFile = el("input", { id: "legacy-import", type: "file", accept: ".toml,text/plain,application/toml", className: "file-input" });
  exportBody.append(el("div", { className: "subsection" },
    el("label", { for: "legacy-import" }, "Stage a legacy TOML import"),
    legacyFile,
    el("p", { className: "help" }, "The station converts legacy radio settings into the typed model and reports migration warnings. Host credentials and listener settings are not imported."),
    el("div", { className: "actions" }, button("Validate legacy import", () => operation(async () => {
      if (!draft.document) throw new StationError("invalid_request", "Load a saved revision before staging an import.");
      const file = legacyFile.files[0];
      if (!file || file.size > 768 * 1024) throw new StationError("invalid_request", "Choose a TOML file no larger than 768 KiB.");
      if (!await confirmAction("Stage legacy import?", "Replace your local radio draft with the station-converted legacy document? Review subscriber/hardware changes, migration warnings, and restart impact before saving.", "Stage import")) return;
      const imported = await api.request("maintenance.import", { format: "legacy_toml", document: await file.text(), base_revision: clone(draft.base) });
      if (!imported.document) throw new StationError("protocol", "The station did not return the typed imported document for review.");
      draft.document = clone(imported.document); changed();
      state.fieldErrors.clear(); state.rawValues.clear();
      if (!draft.staged(imported, draft.generation)) throw new StationError("conflict", "The import base no longer matches this draft.");
      state.serverErrors = imported.validation.errors || [];
      location.hash = "programming"; render();
      setNotice((imported.import_warnings || []).join(" ") || "Legacy import staged locally for review. Not saved or applied.", "warning");
    }, { draftWrite: true }), { "data-online": true }))));
  grid.append(surface("Configuration import & export", "Readable snapshots are not another live settings store or a database backup.", exportBody));
  grid.append(renderBackups());
  grid.append(surface("Engine maintenance", "Starts use the explicit boot-selected revision, never an unapplied saved head.", el("div", { className: "surface-body" },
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
  grid.append(surface("Diagnostics", "These are actual station responses, not browser measurements.", el("div", { className: "surface-body" },
    el("div", { className: "actions" },
      button("Refresh diagnostics", () => operation(async () => { await refreshStation(); render(); }), { "data-online": true }),
      button("Download diagnostics", () => downloadJson({ status: state.status, health: state.health }, "magentastation-diagnostics.json"), { disabled: !state.status && !state.health })),
    el("details", { className: "subsection" }, el("summary", {}, "Station status and capabilities"),
      el("pre", { className: "json-view" }, JSON.stringify(state.status, null, 2))),
    el("details", { className: "subsection" }, el("summary", {}, "Health and observation evidence"),
      el("pre", { className: "json-view" }, JSON.stringify(state.health, null, 2))))));
  grid.append(renderRecovery());
  result.append(grid); return result;
}

function renderBackups() {
  const body = el("div", { className: "surface-body" },
    el("p", {}, "Full station backups include shared history, outbox, read state, and portable preferences. They remain on the device under host-managed backup policy; this page never accepts filesystem paths."),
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
          if (!await confirmAction("Restore full station backup?", `Restore device backup ${backup.id}? All configuration, messages, call history, outbox, and preferences roll back to the backup point. Old sync cursors become invalid. Restored pending sends require explicit resolution, not automatic retry. The engine must be safely stopped and will not start automatically. Unsaved drafts remain local and must not be blindly saved into the restored store.`, "Restore full backup", true)) return;
          await api.request("maintenance.restore", { id: backup.id, allow_disruption: false });
          draft.stage = null; draft.conflict = !!draft.document;
          state.historyInvalid = true; state.historyStale = true;
          await refreshStation(); render();
          setNotice("Backup restored. Engine start is a separate operation. Reset history and deliberately reload programming before editing the recovered station.", "warning");
        }), { className: "danger", "data-online": true }))));
    }
  }
  return surface("Backup & restore", "A configuration export is not a full database backup.", body);
}
function renderRecovery() {
  const body = el("div", { className: "surface-body" },
    el("p", {}, "A missing, corrupt, or mismatched store must inhibit radio startup. Preserve the existing database and external binding. No recovery action below runs automatically."),
    facts([["Store state", state.status?.storage?.state, state.status?.storage?.reason]]));
  if (state.status?.storage?.state !== "ready") {
    body.append(notice("Use initialization only for an intentional first installation with an explicit programming document, never to hide loss of an existing database. Recovery operations are enforced by the host.", "warning"));
    const file = el("input", { id: "initialize-document", type: "file", accept: ".json,application/json", className: "file-input" });
    body.append(el("label", { for: "initialize-document" }, "Explicit initial station document (JSON)"), file,
      el("div", { className: "actions" }, button("Initialize from document", () => operation(async () => {
        const selected = file.files[0];
        if (!selected || selected.size > 768 * 1024) throw new StationError("invalid_request", "Choose a complete station JSON document no larger than 768 KiB.");
        let document;
        try { document = JSON.parse(await selected.text()); }
        catch { throw new StationError("invalid_request", "The selected file is not valid JSON."); }
        if (!await confirmAction("Initialize a new station store?", "Create a new bound store from this explicit document only if this is an intentional new installation. Do not initialize over a missing or lost existing store; restore or adopt it instead. No engine starts automatically.", "Initialize new store", true)) return;
        await api.request("store.initialize", { document });
        await refreshStation(); render();
        setNotice("The station reports initialization complete. Review saved and boot-selected programming; engine start is separate.", "success");
      }), { className: "danger", "data-online": true })));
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
  return surface("Database recovery", "Explicit initialization, adoption, and interrupted-setup recovery.", body);
}

function render() {
  $(".workspace").dataset.area = state.locked ? "locked" : state.area;
  $("#program-tree").replaceChildren(...(!state.locked && state.area === "programming" ? [renderTree()] : []));
  if (state.locked) return;
  fieldId = 0;
  $("#content").setAttribute("aria-busy", String(state.loading));
  const pages = { overview: renderOverview, programming: renderProgramming, history: renderHistory, maintenance: renderMaintenance };
  $("#content").replaceChildren(pages[state.area]());
  for (const item of $("#main-nav").querySelectorAll("a")) {
    if (item.hash === `#${state.area}`) item.setAttribute("aria-current", "page");
    else item.removeAttribute("aria-current");
  }
  updateActions();
}
function route() {
  const hash = location.hash.slice(1);
  state.area = ["overview", "programming", "history", "maintenance"].includes(hash) ? hash : "programming";
  render();
}

api.addEventListener("connection", ({ detail }) => {
  state.connected = detail.state === "connected";
  $("#connection").dataset.state = detail.state;
  $("#connection").textContent = detail.state === "connected" ? "Connected · management" : detail.state === "connecting" ? "Connecting…" : "Offline";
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
api.addEventListener("event", ({ detail }) => scheduleRefresh(detail.event));
api.addEventListener("resync", () => {
  state.historyStale = true;
  setNotice("A live event sequence gap was detected. Refreshing authoritative status; history needs an explicit refresh.", "warning");
  scheduleRefresh();
});
api.addEventListener("fault", ({ detail }) => {
  if (!state.locked) showError(detail);
});
$("#auth-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const credential = $("#credential").value;
  $("#credential").value = "";
  $("#connect").disabled = true;
  $("#auth-error").hidden = true;
  try {
    await api.connect(credential);
    state.locked = false; state.connected = true; state.loading = true;
    $("#auth").hidden = true; $("#station").hidden = false; $("#disconnect").hidden = false;
    $("#disconnect").textContent = "Lock";
    setNotice(); route();
    await refreshStation();
    state.loading = false; render();
    $("#main").focus();
  } catch (error) {
    api.close(); state.connected = false;
    $("#connection").textContent = "Not connected";
    $("#auth-error").textContent = explainError(error); $("#auth-error").hidden = false;
    $("#credential").focus();
  } finally { $("#connect").disabled = false; }
});
$("#disconnect").addEventListener("click", () => {
  api.close(); state.connected = false; state.locked = true; draft.stage = null;
  $("#auth").hidden = false; $("#station").hidden = true; $("#disconnect").hidden = true;
  $("#connection").textContent = "Locked"; $("#connection").dataset.state = "offline";
  render();
  $("#credential").focus();
});
window.addEventListener("hashchange", route);
window.addEventListener("beforeunload", (event) => {
  if (!draft.dirty && !state.fieldErrors.size) return;
  event.preventDefault(); event.returnValue = "";
});
setInterval(() => {
  const age = $("#snapshot-age");
  if (age && state.statusObservedAt) age.textContent = `Status snapshot received ${Math.max(0, Math.floor((Date.now() - state.statusObservedAt) / 1000))} seconds ago. ${state.connected ? "Refresh for a new observation." : "Offline; this is not current health."}`;
}, 1000);
route();

import { StationApi, StationError, explainError } from "./api.js";
import {
  Draft, clone, domains, getPath, setPath, recordFields, singletonFields,
  newRecord, ordered, referencesTo, parseField, sameRevision, revisionLabel, revisionDetail,
} from "./model.js";

const $ = (selector) => document.querySelector(selector);
const api = new StationApi();
const draft = new Draft();
const state = {
  area: "overview", domain: "networks", connected: false, locked: true,
  status: null, health: null, saved: null, loading: false, busy: false,
  fieldErrors: new Map(), rawValues: new Map(), serverErrors: [],
  historyKind: "messages", history: null, historyCursor: null,
  historyLoading: false, historyStale: false, backups: null,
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
  if (error.code === "conflict") draft.conflict = true;
  if (["conflict", "timeout", "disconnected"].includes(error.code)) draft.stage = null;
  if (error.details?.validation) {
    draft.validation = error.details.validation;
    state.serverErrors = error.details.validation.errors || [];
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
function measurement(value, unit, format = (n) => n) {
  return value?.value !== null && value?.value !== undefined
    ? [format(value.value) + unit, value.age_ms === null ? "Observation age unavailable" : `Observed ${value.age_ms} ms ago`]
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
async function operation(work) {
  if (state.busy) return;
  state.busy = true;
  setNotice();
  updateActions();
  try { await work(); }
  catch (error) { showError(error); }
  finally { state.busy = false; updateActions(); }
}
function updateActions() {
  for (const control of document.querySelectorAll("#content input, #content select, #content textarea")) {
    control.disabled = state.busy;
  }
  for (const control of document.querySelectorAll("[data-online]")) control.disabled = !state.connected || state.busy;
  for (const control of document.querySelectorAll("[data-save]")) {
    control.disabled = !state.connected || state.busy || !draft.stage || draft.conflict || state.fieldErrors.size > 0;
  }
  for (const control of document.querySelectorAll("[data-stage]")) {
    control.disabled = !state.connected || state.busy || !draft.dirty || draft.conflict || state.fieldErrors.size > 0;
  }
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
    api.request("host.status").then((value) => { state.status = value; }),
    api.request("host.health").then((value) => { state.health = value; }),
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
    else updateActions();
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
  if (state.loading) { result.append(loading("Reading station status…")); return result; }
  if (!state.connected) result.append(notice("Offline. Values below are the last observation, not current health. Your draft remains in this page.", "warning"));
  const pending = state.saved && !sameRevision(state.saved.revision, state.saved.active?.revision);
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
      ["Active revision", revisionLabel(state.saved?.active?.revision), state.saved?.active ? `Generation ${state.saved.active.engine_generation}; initialized at host time ${state.saved.active.initialized_ms} ms` : "No live acknowledgement reported"],
      ["Engine-loaded revision", revisionLabel(state.saved?.active?.engine_loaded_revision)],
      ["Applying target", state.saved?.applying ? revisionLabel(state.saved.applying.revision) : "None reported", state.saved?.applying?.state],
      ["Last known good", revisionLabel(state.saved?.last_good)],
    ]))));
  result.append(grid);
  return result;
}

function fieldControl(field, object, prefix = "") {
  const fullPath = prefix ? `${prefix}.${field.path}` : field.path;
  const id = `field-${++fieldId}`;
  const value = getPath(object, field.path);
  const wrapper = el("div", { className: `field ${["refs", "numbers", "map", "offsets"].includes(field.type) ? "full" : ""}` });
  const helpId = `${id}-help`;
  const errorId = `${id}-error`;
  const error = el("p", { id: errorId, className: "field-error", hidden: !state.fieldErrors.has(fullPath) }, state.fieldErrors.get(fullPath));
  const serverError = state.serverErrors.filter((item) => item.path === fullPath);
  const description = [field.help ? helpId : "", errorId].filter(Boolean).join(" ");
  const store = (next) => {
    setPath(object, field.path, next);
    state.fieldErrors.delete(fullPath);
    state.rawValues.delete(fullPath);
    error.hidden = true;
    changed();
  };
  const invalid = (message) => {
    state.fieldErrors.set(fullPath, message);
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
            state.rawValues.set(fullPath, raw);
            event.target.setAttribute("aria-invalid", "true");
            invalid(parsed.error);
          } else {
            event.target.removeAttribute("aria-invalid");
            store(parsed.value);
          }
        },
      });
      control.value = state.rawValues.has(fullPath) ? state.rawValues.get(fullPath)
        : field.type === "numbers" ? (value || []).join("\n") : value ?? "";
    }
    if (state.fieldErrors.has(fullPath) || serverError.length) control.setAttribute("aria-invalid", "true");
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
    rows.push(newRecord(domain.id, draft.document, variant)); changed(); render();
    const last = document.querySelector(".record:last-child input");
    last?.focus();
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
  for (const [position, row] of sorted.entries()) {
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
      rows.splice(index, 1); state.fieldErrors.clear(); state.rawValues.clear(); changed(); render();
    };
    const record = el("section", { className: "record", "aria-label": `${domain.singular} ${row.name || position + 1}` },
      el("div", { className: "record-heading" },
        el("div", {}, el("h3", {}, row.name || `New ${domain.singular}`), el("span", { className: "mono" }, row.id)),
        el("div", { className: "record-tools" },
          button("↑", () => move(-1), { disabled: position === 0, "aria-label": `Move ${row.name || domain.singular} up` }),
          button("↓", () => move(1), { disabled: position === sorted.length - 1, "aria-label": `Move ${row.name || domain.singular} down` }),
          button("Remove", remove, { className: "quiet", "aria-label": `Remove ${row.name || domain.singular}` }))),
      row.source ? el("p", { className: "help" }, row.source.kind === "range" ? "Carrier range" : "Explicit downlink list") : null,
      row.target ? el("p", { className: "help" }, row.target.kind === "external" ? "External number via gateway" : "Individual subscriber") : null,
      el("div", { className: "form-grid" }, recordFields(domain.id, row).map((field) => fieldControl(field, row, prefix))));
    body.append(record);
  }
  return surface(domain.title, domain.description, body, el("div", { className: "actions", style: "margin:0" }, addControls));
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
  });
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
  });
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
    [button("Reload saved", reloadDraft, { "data-online": true })]));
  if (!draft.document) {
    result.append(state.loading ? loading("Loading saved programming…") : notice("No saved programming is available. Inspect Maintenance for database status and explicit setup/recovery options.", "warning"));
    return result;
  }
  const strip = el("dl", { className: "revision-strip" });
  for (const [name, revision] of [["Saved", state.saved?.revision], ["Boot selected", state.saved?.boot_selected], ["Live active", state.saved?.active?.revision]]) {
    strip.append(el("div", {}, el("dt", {}, name), el("dd", {}, revisionNode(revision))));
  }
  result.append(strip);
  if (draft.conflict) result.append(notice("Conflict: another editor saved a new revision. Your local draft is preserved and cannot overwrite it. Export your draft, then reload saved and reapply your changes deliberately.", "error", [
    button("Export local draft", () => downloadJson(draft.document, "magentastation-local-draft.json")), button("Discard and reload saved", reloadDraft, { "data-online": true }),
  ]));
  if (!state.connected) result.append(notice("Offline editing. Your draft stays in memory; validation, saving, and Apply require an authenticated connection.", "warning"));
  const domainNav = el("nav", { className: "domain-nav", "aria-label": "Programming domains" },
    domains.map((domain) => button(domain.title, () => { state.domain = domain.id; render(); },
      { "aria-current": state.domain === domain.id ? "true" : "false" })));
  const domain = domains.find((item) => item.id === state.domain);
  const editor = el("div", { className: "domain-editor" }, domain.singular ? renderRecords(domain) : renderSingleton(domain));
  editor.append(el("div", { className: "editor-footer" },
    el("span", { id: "draft-status", className: "badge", role: "status" }),
    el("div", { className: "actions" }, button("Validate & review", stageDraft, { className: "primary", "data-stage": true }))),
    renderValidation());
  result.append(el("div", { className: "program-layout" }, domainNav, editor));
  if (state.saved && !sameRevision(state.saved.revision, state.saved.active?.revision)) {
    result.append(el("div", { className: "subsection" }, el("h2", {}, "Saved, not active"),
      el("p", { className: "help" }, "Apply selects the exact saved revision, not this page's unsaved draft. The server checks call-state safety; this browser never requests disruptive call interruption."),
      el("div", { className: "actions" }, button("Apply saved revision", applySaved, { "data-online": true }))));
  }
  return result;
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
      state.historyKind = kind; state.history = null; state.historyCursor = null; render(); loadHistory();
    }, { "aria-pressed": state.historyKind === kind ? "true" : "false" }))));
  if (state.historyStale) result.append(notice("The station has new or changed history. Refresh to read the current shared records.", "warning"));
  result.append(button("Refresh history", () => loadHistory(true), { "data-online": true }));
  if (state.historyLoading) result.append(loading("Reading station history…"));
  else if (!state.history) result.append(empty("History not loaded", "Refresh to request records from the station. No browser-local message database is used."));
  return result;
}
async function loadHistory() {
  setNotice("The station history contract is being integrated. No local or simulated history is displayed.", "warning");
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
      button("Export saved JSON", () => operation(async () => {
        const saved = await api.request("config.read"); downloadJson(saved.document, "magentastation-saved.json");
      }), { "data-online": true }),
      button("Export local draft", () => downloadJson(draft.document, "magentastation-local-draft.json"), { disabled: !draft.document })));
  const file = el("input", { type: "file", accept: ".json,application/json", className: "file-input", id: "aggregate-import" });
  exportBody.append(el("div", { className: "subsection" }, el("label", { for: "aggregate-import" }, "Load a full typed JSON document into the local draft"),
    file, el("p", { className: "help" }, "This does not save, select a startup revision, apply, or replace station history. Validate and review every imported field."),
    el("div", { className: "actions" }, button("Load into draft", async () => {
      if (!draft.document) { setNotice("Load a saved revision before importing a full draft.", "error"); return; }
      const selected = file.files[0];
      if (!selected) { setNotice("Choose a JSON file first.", "error"); return; }
      if (selected.size > 900000) { setNotice("The import is too large for the bounded management message.", "error"); return; }
      let document;
      try { document = JSON.parse(await selected.text()); }
      catch { setNotice("The selected file is not valid JSON.", "error"); return; }
      if (document?.schema_version !== 1 || !document.codeplug || !document.subscriber || !document.device || !document.legacy_seeds) {
        setNotice("This is not a supported complete StationDocument version 1.", "error"); return;
      }
      if (!await confirmAction("Replace local draft?", "Replace all local draft radio settings with this file? Subscriber identity and hardware settings may change. The station is not modified until validation and Save.", "Replace local draft", true)) return;
      await operation(async () => {
        const validation = await api.request("config.validate", { document });
        if (!validation.valid) {
          draft.validation = validation;
          setNotice("Import rejected by station validation. The existing draft is preserved.", "error"); return;
        }
        draft.document = clone(document); changed(); state.rawValues.clear(); state.fieldErrors.clear();
        location.hash = "programming"; render();
        setNotice("Imported into local draft only. Validate and review before saving.", "warning");
      });
    }, { "data-online": true }))));
  grid.append(surface("Configuration import & export", "Readable snapshots are not another live settings store or a database backup.", exportBody));
  grid.append(surface("Diagnostics", "These are actual station responses, not browser measurements.", el("div", { className: "surface-body" },
    el("div", { className: "actions" },
      button("Refresh diagnostics", () => operation(async () => { await refreshStation(); render(); }), { "data-online": true }),
      button("Download diagnostics", () => downloadJson({ status: state.status, health: state.health }, "magentastation-diagnostics.json"), { disabled: !state.status && !state.health })),
    el("details", { className: "subsection" }, el("summary", {}, "Station status and capabilities"),
      el("pre", { className: "json-view" }, JSON.stringify(state.status, null, 2))),
    el("details", { className: "subsection" }, el("summary", {}, "Health and observation evidence"),
      el("pre", { className: "json-view" }, JSON.stringify(state.health, null, 2))))));
  grid.append(surface("Database recovery", "Never initialize an empty replacement for a lost database.", el("div", { className: "surface-body" },
    el("p", {}, "If the configured store is missing, corrupt, or mismatched, the radio must remain inhibited. Keep the existing database and expected-store binding for diagnosis. Initialization, adoption, and restore require explicit supported station operations."),
    facts([["Store state", state.status?.storage?.state, state.status?.storage?.reason]]))));
  result.append(grid); return result;
}

function render() {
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
  state.area = ["overview", "programming", "history", "maintenance"].includes(hash) ? hash : "overview";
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
  $("#credential").focus();
});
window.addEventListener("hashchange", route);
window.addEventListener("beforeunload", (event) => {
  if (!draft.dirty && !state.fieldErrors.size) return;
  event.preventDefault(); event.returnValue = "";
});
route();

export const clone = (value) => structuredClone(value);
export const DOCUMENT_VERSION = 2;
export function randomUuid(crypto = globalThis.crypto) {
  if (typeof crypto?.randomUUID === "function") return crypto.randomUUID();
  if (typeof crypto?.getRandomValues !== "function") {
    throw new Error("Secure random number generation is unavailable in this browser.");
  }
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  const hex = [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}
const canonical = (value) => JSON.stringify(value, (_key, item) => item && typeof item === "object" && !Array.isArray(item)
  ? Object.fromEntries(Object.keys(item).sort().map((key) => [key, item[key]])) : item);
export const sameDocument = (a, b) => canonical(a) === canonical(b);
export const sameRevision = (a, b) => !!a && !!b &&
  a.store_id === b.store_id && a.recovery_epoch === b.recovery_epoch && a.revision_id === b.revision_id;
export const revisionLabel = (revision) => revision ? String(revision.revision_id) : "Unavailable";
export const revisionDetail = (revision) => revision
  ? `Store ${revision.store_id} · recovery ${revision.recovery_epoch}` : "No acknowledged revision reported";
export const getPath = (object, path) => path.split(".").reduce((value, key) => value?.[key], object);
export function setPath(object, path, value) {
  const keys = path.split(".");
  const key = keys.pop();
  const parent = keys.reduce((item, name) => item[name], object);
  parent[key] = value;
}

export class Draft {
  load(result) {
    if (!result.document || result.document.schema_version !== DOCUMENT_VERSION || !result.revision) {
      throw new Error("This editor requires station document version 2. Older documents need explicit migration; no settings were replaced.");
    }
    this.document = clone(result.document);
    this.original = clone(result.document);
    this.base = clone(result.revision);
    this.stage = null;
    this.validation = null;
    this.conflict = false;
    this.generation = (this.generation || 0) + 1;
  }
  get dirty() { return !!this.document && !sameDocument(this.document, this.original); }
  changed() {
    this.stage = null;
    this.validation = null;
    this.generation += 1;
  }
  staged(result, generation) {
    if (generation !== this.generation || !sameRevision(result.base_revision, this.base)) return false;
    this.validation = result.validation;
    this.stage = result.validation?.valid ? result : null;
    return true;
  }
}

export const domains = [
  { id: "networks", title: "Networks & home", singular: "network", description: "Set allowed networks and choose the home network." },
  { id: "frequency_lists", title: "Frequencies", singular: "frequency list", description: "Set the frequencies or carrier ranges to search." },
  { id: "folders", title: "Folders", singular: "folder", description: "Organize talkgroups without tying them to an RF frequency." },
  { id: "talkgroups", title: "Talkgroups", singular: "talkgroup", description: "Organize groups in folders and edit their names and GSSIs." },
  { id: "scanlists", title: "Scanlists", singular: "scanlist", description: "Choose the groups in each scanlist. Enable startup lists in Startup policy." },
  { id: "contacts", title: "Contacts", description: "The station's shared address book. Saved separately from radio settings." },
  { id: "gateways", title: "Gateways", singular: "gateway", description: "Set gateways and dial prefixes for external phone numbers." },
  { id: "startup", title: "Startup policy", description: "Choose the power-on home selection or last valid setting. Current calls and PTT are never restored." },
  { id: "subscriber", title: "Subscriber", description: "This station's radio identity. Portable codeplugs do not include it." },
  { id: "device", title: "Hardware setup", description: "Read-only host-managed hardware. Not part of the codeplug document." },
  { id: "advanced", title: "Advanced", description: "Home-display policy and preserved legacy diagnostics. Duplex settings belong to each network." },
];

const text = (path, label, extra = {}) => ({ path, label, type: "text", ...extra });
const number = (path, label, min, max, extra = {}) => ({ path, label, type: "number", min, max, ...extra });
const refs = (path, label, source, extra = {}) => ({ path, label, type: "refs", source, ...extra });
const ref = (path, label, source, extra = {}) => ({ path, label, type: "ref", source, ...extra });
const check = (path, label) => ({ path, label, type: "boolean" });
const nameFields = [text("name", "Name", { required: true })];

export function recordFields(domain, row) {
  switch (domain) {
    case "networks": return [
      text("name", "Network name", { nullable: true }),
      number("mcc", "MCC", 0, 1023), number("mnc", "MNC", 0, 16383),
      number("priority_hint", "Priority hint", 0, 4294967295, { help: "Stored only; does not rank network selection." }),
      { path: "duplex", label: `Duplex overrides for MCC ${row.mcc} / MNC ${row.mnc}`, type: "map", keyKind: "duplex", min: 0, max: 4294967295,
        help: "Applies only when this network is serving. Unlisted indices use the standard band defaults." },
    ];
    case "folders": return nameFields;
    case "talkgroups": return [
      ...nameFields, number("gssi", "GSSI", 1, 16777215),
      number("class_of_usage_hint", "Class-of-usage hint", 0, 7, { nullable: true, help: "Stored for compatibility; does not control group attachment." }),
    ];
    case "scanlists": return [...nameFields, refs("talkgroups", "Member talkgroups", "talkgroups", {
      ordered: true, help: "Order matters: a home scanlist starts with its first member unless you choose a home talkgroup.",
    })];
    case "gateways": return [
      ...nameFields, number("gateway_issi", "Gateway ISSI", 1, 16777215),
      text("prefix", "Dial prefix", { nullable: true, help: "Optional digits prepended to external contact numbers." }),
    ];
    case "contacts": return [
      ...nameFields, text("callsign", "Callsign", { nullable: true }),
      ...(row.target.kind === "issi" ? [number("target.issi", "Individual ISSI", 1, 16777215)] : [
        ref("target.gateway", "Gateway", "gateways"), text("target.number", "External number", { required: true }),
      ]),
    ];
    case "frequency_lists": return [
      ...nameFields,
      ...(row.source.kind === "list" ? [
        { path: "source.frequencies_hz", label: "Downlink frequencies (Hz)", type: "numbers", min: 1, max: 4294967295, help: "One frequency per line, in search order." },
      ] : [
        number("source.band", "Band (100 MHz units)", 0, 8),
        number("source.start_carrier", "First carrier", 0, 3999),
        number("source.stop_carrier", "Last carrier", 0, 3999),
        number("source.step", "Carrier step", 1, 3999),
        { path: "source.offsets_hz", label: "Offsets (Hz)", type: "offsets", help: "Choose the permitted offsets to probe for each carrier." },
      ]),
      number("dwell_ms_hint", "Dwell hint (ms)", 0, 4294967295, { help: "Stored for compatibility; does not change the radio's search timing." }),
    ];
    default: return [];
  }
}

export function singletonFields(domain, document) {
  if (domain === "startup") {
    const root = `codeplug.startup.choice.${document.codeplug.startup.choice.mode === "last_valid" ? "fallback" : "home"}`;
    return [
    ref(`${root}.folder`, "Home folder", "folders", { nullable: true, emptyLabel: "No folder scope" }),
    ref(`${root}.scanlist`, "Home scanlist", "scanlists", { nullable: true, emptyLabel: "No startup scanlist", help: "At startup, request attachment to all groups in this scanlist." }),
    ref(`${root}.talkgroup`, "Home talkgroup", "talkgroups", { nullable: true, emptyLabel: "First in the chosen scope, otherwise none",
      help: "Must belong to the chosen folder and scanlist. This requests a group; the network still has to accept attachment." }),
    refs("codeplug.startup.attach_talkgroups", "Attach these talkgroups at startup", "talkgroups"),
    refs("codeplug.startup.enabled_scanlists", "Enable these scanlists at startup", "scanlists"),
    { path: "codeplug.startup.raw_attach_groups", label: "Legacy raw startup GSSIs", type: "numbers", min: 0, max: 16777215, help: "Kept for older files. Prefer selecting programmed talkgroups above." },
  ]; }
  if (domain === "subscriber") return [
    number("subscriber.issi", "Own ISSI", 1, 16777215),
    number("subscriber.subscriber_class", "Subscriber class", 1, 16),
    number("subscriber.registration.class_of_ms", "Class of MS (integer bit field)", 0, 16777215, { help: "Only station-supported capability advertisements are accepted." }),
    check("subscriber.registration.initial_class_of_ms", "Include class of MS in initial registration"),
    check("subscriber.registration.initial_ssi", "Include SSI in initial registration"),
    check("subscriber.registration.initial_mni", "Include MNI in initial registration"),
    check("subscriber.registration.initial_groups", "Include groups in initial registration"),
    check("subscriber.registration.request_to_append_la", "Request appended location area"),
    number("subscriber.registration.energy_saving_mode", "Energy-saving mode", 0, 7, { nullable: true, help: "Blank uses the supported registration default. Unsupported values are rejected." }),
  ];
  if (domain === "advanced") return [
    ...(document.codeplug.features.home_display ? [
      check("codeplug.features.home_display.enabled", "Enable home display"),
      number("codeplug.features.home_display.pid", "Home-display PID", 0, 255),
    ] : []),
  ];
  return [];
}

export function newRecord(domain, document, variant = null) {
  const rows = document.codeplug[domain];
  if (!Array.isArray(rows)) throw new Error("This is not a versioned codeplug record.");
  const order = rows.reduce((max, row) => Math.max(max, row.order), 0);
  const id = `${domain.replaceAll("_", "-")}-${randomUuid()}`;
  const base = { id, name: "", order: Math.min(4294967295, order + 10) };
  switch (domain) {
    case "networks": return { ...base, name: null, mcc: 0, mnc: 0, priority_hint: 0, duplex: {} };
    case "folders": return base;
    case "talkgroups": return { ...base, gssi: 1, folder: null, class_of_usage_hint: null };
    case "scanlists": return { ...base, talkgroups: [] };
    case "gateways": return { ...base, gateway_issi: 1, prefix: null };
    case "frequency_lists": return { ...base, dwell_ms_hint: 1000, source: variant === "range"
      ? { kind: "range", band: 4, start_carrier: 0, stop_carrier: 0, step: 1, offsets_hz: [0] }
      : { kind: "list", frequencies_hz: [] } };
    default: throw new Error("This domain does not contain records.");
  }
}

export const ordered = (rows) => [...rows].sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));

export function startupHome(document) {
  const choice = document.codeplug.startup.choice;
  return choice.mode === "last_valid" ? choice.fallback : choice.home;
}

export function setStartupMode(document, mode) {
  if (!["programmed", "last_valid"].includes(mode)) throw new Error("Unsupported startup mode.");
  const selection = clone(startupHome(document));
  document.codeplug.startup.choice = mode === "last_valid"
    ? { mode, fallback: selection } : { mode, home: selection };
}

export function referenceOptions(document, field) {
  let rows = ordered(document.codeplug[field.source]);
  if (field.source === "talkgroups" && field.path.startsWith("codeplug.startup.choice.")) {
    const home = startupHome(document);
    const scanlist = home.scanlist === null ? null : document.codeplug.scanlists.find((list) => list.id === home.scanlist);
    rows = rows.filter((group) => (home.folder === null || group.folder === home.folder) &&
      (home.scanlist === null || scanlist?.talkgroups.includes(group.id)));
  }
  return rows;
}

export function folderMembers(document, folderId = undefined) {
  return ordered(document.codeplug.talkgroups.filter((group) => folderId === undefined || group.folder === folderId));
}

export function moveTalkgroups(document, ids, folderId) {
  if (folderId !== null && !document.codeplug.folders.some((folder) => folder.id === folderId)) {
    throw new Error("The destination folder no longer exists.");
  }
  const selected = new Set(ids);
  if (selected.size !== ids.length || ids.some((id) => !document.codeplug.talkgroups.some((group) => group.id === id))) {
    throw new Error("The talkgroup selection changed. Select the groups again.");
  }
  const moving = folderMembers(document).filter((group) => selected.has(group.id) && group.folder !== folderId);
  const existing = folderMembers(document, folderId);
  for (const group of moving) group.folder = folderId;
  [...existing, ...moving].forEach((group, index) => { group.order = index * 10; });
}

export function reorderTalkgroups(document, folderId, ids, direction) {
  if (folderId === undefined) throw new Error("Open a folder or Unfiled before reordering.");
  if (![1, -1].includes(direction)) throw new Error("Invalid reorder direction.");
  const rows = folderMembers(document, folderId);
  const selected = new Set(ids);
  if (ids.some((id) => !rows.some((group) => group.id === id))) throw new Error("Reorder only groups in the current folder.");
  const indices = rows.map((group, index) => selected.has(group.id) ? index : -1).filter((index) => index >= 0);
  if (direction > 0) indices.reverse();
  for (const index of indices) {
    const next = index + direction;
    if (next < 0 || next >= rows.length || selected.has(rows[next].id)) continue;
    [rows[index], rows[next]] = [rows[next], rows[index]];
  }
  rows.forEach((group, index) => { group.order = index * 10; });
}

export function placeTalkgroups(document, ids, folderId, beforeId = null) {
  if (folderId === undefined) throw new Error("Open a folder or Unfiled before reordering.");
  if (folderId !== null && !document.codeplug.folders.some((folder) => folder.id === folderId)) {
    throw new Error("The destination folder no longer exists.");
  }
  const selected = new Set(ids);
  const moving = folderMembers(document).filter((group) => selected.has(group.id));
  if (selected.size !== ids.length || moving.length !== selected.size) {
    throw new Error("The talkgroup selection changed. Select the groups again.");
  }
  if (!moving.length || selected.has(beforeId)) return false;
  const previous = folderMembers(document, folderId);
  const remaining = previous.filter((group) => !selected.has(group.id));
  const index = beforeId === null ? remaining.length : remaining.findIndex((group) => group.id === beforeId);
  if (index < 0) throw new Error("The drop destination changed. Try again.");
  const next = [...remaining.slice(0, index), ...moving, ...remaining.slice(index)];
  if (previous.length === next.length && previous.every((group, position) => group.id === next[position].id)) return false;
  for (const group of moving) group.folder = folderId;
  next.forEach((group, position) => { group.order = position * 10; });
  return true;
}

export function removeFolderKeepingTalkgroups(document, folderId) {
  const index = document.codeplug.folders.findIndex((folder) => folder.id === folderId);
  if (index < 0) throw new Error("The folder no longer exists.");
  if (startupHome(document).folder === folderId) throw new Error("This folder is used by the startup home or fallback. Change that selection explicitly first.");
  moveTalkgroups(document, folderMembers(document, folderId).map((group) => group.id), null);
  document.codeplug.folders.splice(index, 1);
}

export function referencesTo(document, domain, id) {
  const cp = document.codeplug;
  const references = [];
  const add = (condition, name) => { if (condition) references.push(name); };
  if (domain === "networks") add(cp.home_network === id, "Home network");
  if (domain === "folders") for (const group of cp.talkgroups) add(group.folder === id, `Talkgroup ${group.name || group.id}`);
  if (domain === "talkgroups") {
    for (const list of cp.scanlists) add(list.talkgroups.includes(id), `Scanlist ${list.name || list.id}`);
    add(cp.startup.attach_talkgroups.includes(id), "Startup talkgroups");
  }
  if (domain === "scanlists") add(cp.startup.enabled_scanlists.includes(id), "Startup scanlists");
  if (domain === "frequency_lists") add(cp.acquisition.includes(id), "Acquisition order");
  const home = startupHome(document);
  const startupLabel = cp.startup.choice.mode === "last_valid" ? "Startup fallback" : "Startup home";
  if (domain === "folders") add(home.folder === id, startupLabel);
  if (domain === "talkgroups") add(home.talkgroup === id, startupLabel);
  if (domain === "scanlists") add(home.scanlist === id, startupLabel);
  return references;
}

export function parseField(field, value) {
  if (field.type === "number") {
    if (value === "" && field.nullable) return { value: null };
    if (value.trim() === "") return { error: "Enter a number." };
    const number = Number(value);
    if (!Number.isFinite(number) || (!field.decimal && !Number.isSafeInteger(number))) {
      return { error: field.decimal ? "Enter a finite number." : "Enter a whole number." };
    }
    if (number < field.min || number > field.max) return { error: `Use a value from ${field.min} to ${field.max}.` };
    return { value: number };
  }
  if (field.type === "numbers") {
    const values = value.trim() ? value.trim().split(/[\s,]+/).map(Number) : [];
    if (values.some((n) => !Number.isSafeInteger(n) || n < field.min || n > field.max)) {
      return { error: `Enter whole numbers from ${field.min} to ${field.max}, separated by spaces, commas, or lines.` };
    }
    return { value: values };
  }
  if (field.required && !value.trim()) return { error: "Enter a value." };
  return { value: value === "" && field.nullable ? null : value };
}

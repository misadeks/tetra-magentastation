import { clone, sameDocument, sameRevision, getPath, setPath, parseField, recordFields } from "./model.js";
import { explainError } from "./api.js";

const sameScope = (left, right) => !!left && !!right &&
  left.store_id === right.store_id && left.recovery_epoch === right.recovery_epoch;

export class AddressBook {
  constructor(api, ui) {
    this.api = api;
    this.ui = ui;
    this.records = new Map();
    this.edits = new Map();
    this.scope = null;
    this.next = null;
    this.loaded = false;
    this.loading = false;
    this.refreshNeeded = true;
    this.scopeChanged = false;
    this.selected = null;
    this.search = "";
    this.routes = [];
    this.routeRevision = null;
    this.routeReason = null;
    this.error = null;
    this.imports = [];
    this.importing = false;
  }

  dirty(entry) {
    return !!entry && (!entry.original || !sameDocument(entry.draft, entry.original) || entry.raw.size > 0);
  }
  hasUnsaved() {
    return [...this.edits.values()].some((entry) => this.dirty(entry) || entry.uncertain) ||
      this.imports.some((item) => item.state !== "saved");
  }
  notify(message, type = "") {
    if (this.ui.active()) this.ui.notify(message, type);
  }
  redraw() {
    if (!this.ui.active()) return;
    const focused = document.querySelector("#contact-form")?.contains(document.activeElement) ? document.activeElement : null;
    const caret = focused?.type === "text" ? [focused.selectionStart, focused.selectionEnd] : null;
    const id = focused?.id;
    this.ui.render();
    const replacement = id ? document.getElementById(id) : null;
    replacement?.focus({ preventScroll: true });
    if (replacement && caret) replacement.setSelectionRange(...caret);
  }
  canSave(entry) {
    return this.api.connected && !this.ui.busy() && !this.loading && !!entry && !entry.saving && !entry.conflict &&
      !entry.uncertain && !this.scopeChanged && sameScope(entry.scope, this.scope) &&
      this.dirty(entry) && entry.errors.size === 0;
  }
  syncControls() {
    const entry = this.edits.get(this.selected);
    for (const control of document.querySelectorAll("[data-contact-save]")) control.disabled = !this.canSave(entry);
    for (const control of document.querySelectorAll("[data-contact-online]")) control.disabled = !this.api.connected || this.ui.busy() || !!entry?.saving;
    for (const control of document.querySelectorAll("#contact-form input, #contact-form select")) control.disabled = !!entry?.saving || this.ui.busy();
    for (const control of document.querySelectorAll("[data-contact-import]")) {
      control.disabled = this.importing || !this.api.connected || this.scopeChanged || !this.scope || !this.imports.some((item) => item.state === "pending" || item.state === "error");
    }
    const label = document.querySelector("#contact-edit-state");
    if (label && entry) label.textContent = entry.saving ? "Working…" : entry.uncertain ? "Save not confirmed"
      : entry.conflict ? "Changed on the station" : this.dirty(entry) ? "Unsaved contact" : "Contact saved";
  }
  onReconnect() {
    this.refreshNeeded = true;
    if (this.ui.active()) void this.load();
  }
  onChange(payload) {
    if (this.scope && payload?.scope && !sameScope(this.scope, payload.scope)) {
      this.scopeChanged = true;
      this.refreshNeeded = true;
      this.redraw();
      return;
    }
    if (payload?.deleted) {
      this.records.delete(payload.id);
      const entry = this.edits.get(payload.id);
      if (entry) { entry.conflict = true; entry.remoteDeleted = true; }
    }
    this.refreshNeeded = true;
    if (this.ui.active() && !this.loading && ![...this.edits.values()].some((entry) => entry.saving)) void this.load();
  }
  programChanged(force = false) {
    if (force || !sameRevision(this.ui.program(), this.routeRevision)) {
      this.refreshNeeded = true;
      if (this.ui.active() && !this.loading) void this.load();
    }
  }
  queueImport(contacts, source = "Imported file") {
    for (const contact of contacts || []) this.imports.push({ key: crypto.randomUUID(), contact: clone(contact), source, state: "pending", error: null });
  }
  async load({ more = false, resetScope = false } = {}) {
    if (!this.api.connected || this.loading || this.importing || this.scopeChanged && !resetScope) return;
    this.loading = true;
    this.refreshNeeded = false;
    this.error = null;
    const focused = document.querySelector("#contact-form")?.contains(document.activeElement);
    if (!this.selected) this.redraw();
    try {
      const args = { limit: 100 };
      if (this.scope && !resetScope) args.scope = clone(this.scope);
      if (more && this.next) args.after = this.next;
      const revision = this.ui.program();
      const [page, program] = await Promise.all([
        this.api.request("contacts.list", args),
        revision ? this.api.request("config.read", { revision: clone(revision) }).then(
          (result) => ({ result }), (error) => ({ error })) : Promise.resolve(null),
      ]);
      if (this.scopeChanged && !resetScope) return;
      const scopeChanged = this.scope && !sameScope(this.scope, page.scope);
      this.scope = clone(page.scope);
      this.scopeChanged = false;
      this.routes = program?.result?.document?.codeplug?.gateways || [];
      this.routeRevision = revision ? clone(revision) : null;
      this.routeReason = program?.error ? `Gateway list unavailable: ${explainError(program.error)}`
        : program ? null : "No running or boot-selected program is available.";
      if (!more || scopeChanged) this.records.clear();
      for (const record of page.contacts) this.records.set(record.contact.id, record);
      this.next = page.next;
      this.loaded = true;
      if (scopeChanged) for (const entry of this.edits.values()) entry.conflict = true;
      const entry = this.edits.get(this.selected);
      if (entry && entry.version > 0 && !scopeChanged && !entry.saving) {
        const record = await this.api.request("contacts.get", { id: entry.draft.id });
        this.records.set(record.contact.id, record);
        if (entry.uncertain && entry.sent && sameScope(entry.scope, this.scope) && sameDocument(record.contact, entry.sent)) {
          entry.version = record.version; entry.original = clone(record.contact);
          entry.uncertain = false; entry.sent = null; entry.conflict = false;
        } else if (record.version !== entry.version) {
          if (this.dirty(entry) || focused) entry.conflict = true;
          else this.edits.set(record.contact.id, this.makeEntry(record));
        }
      } else if (entry?.uncertain && entry.version === 0) {
        try {
          const record = await this.api.request("contacts.get", { id: entry.draft.id });
          if (sameScope(entry.scope, this.scope) && sameDocument(record.contact, entry.sent)) {
            entry.version = record.version; entry.original = clone(record.contact); entry.uncertain = false; entry.sent = null;
            this.records.set(record.contact.id, record);
          } else entry.conflict = true;
        } catch (error) { this.error = explainError(error); }
      }
    } catch (error) {
      this.error = explainError(error);
      if (["conflict", "resync_required", "cursor_reset"].includes(error.code)) this.scopeChanged = true;
    } finally { this.loading = false; this.redraw(); }
  }
  makeEntry(record) {
    return {
      draft: clone(record.contact), original: clone(record.contact), version: record.version,
      scope: clone(this.scope), raw: new Map(), errors: new Map(), conflict: false, saving: false, uncertain: false, sent: null,
    };
  }
  open(id) {
    if (!this.edits.has(id)) {
      const record = this.records.get(id);
      if (!record) return;
      this.edits.set(id, this.makeEntry(record));
    }
    this.selected = id;
    this.redraw();
  }
  newContact(copy = null) {
    if (!this.scope || this.scopeChanged) { this.notify("Load the current address book first.", "error"); return; }
    if ([...this.edits.values()].filter((entry) => this.dirty(entry)).length >= 12) {
      this.notify("Save or discard one of the open contact drafts first.", "error"); return;
    }
    const contact = copy ? clone(copy) : { name: "", callsign: null, target: { kind: "issi", issi: 0 } };
    contact.id = `contact-${crypto.randomUUID()}`;
    const entry = this.makeEntry({ contact, version: 0 });
    entry.original = null;
    if (!copy) entry.raw.set("target.issi", "");
    this.edits.set(contact.id, entry); this.selected = contact.id; this.redraw();
    document.querySelector("#contact-name")?.focus({ preventScroll: true });
  }
  validate(entry) {
    entry.errors.clear();
    for (const field of recordFields("contacts", entry.draft)) {
      if (field.type === "ref") {
        if (!this.routes.some((gateway) => gateway.id === getPath(entry.draft, field.path))) entry.errors.set(field.path, "Choose a gateway in the running radio setup.");
      } else {
        const raw = entry.raw.has(field.path) ? entry.raw.get(field.path) : getPath(entry.draft, field.path) ?? "";
        const parsed = parseField(field, String(raw));
        if (parsed.error) entry.errors.set(field.path, parsed.error);
      }
    }
    if (entry.draft.target.kind === "external" && !/^[0-9*#+]+$/.test(entry.draft.target.number)) entry.errors.set("target.number", "Use digits, +, * or #.");
    return entry.errors.size === 0;
  }
  async save() {
    const entry = this.edits.get(this.selected);
    if (!entry || !this.api.connected || this.ui.busy() || this.loading || entry.saving || entry.uncertain || this.scopeChanged || entry.conflict || !sameScope(entry.scope, this.scope)) return;
    if (!this.validate(entry)) { this.redraw(); return; }
    entry.saving = true; entry.sent = clone(entry.draft); this.syncControls();
    try {
      const record = await this.api.request("contacts.save", { scope: clone(entry.scope), expected_version: entry.version, contact: clone(entry.sent) });
      this.records.set(record.contact.id, record);
      this.edits.set(record.contact.id, this.makeEntry(record));
      this.notify("Contact saved.", "success");
    } catch (error) {
      if (error.code === "conflict") entry.conflict = true;
      if (["timeout", "disconnected"].includes(error.code)) entry.uncertain = true;
      this.notify(error.code === "conflict" ? "This contact changed on the station. Your edits are still here. Reload it or copy your edits to a new contact." : explainError(error), "error");
    } finally { entry.saving = false; this.redraw(); }
  }
  async reloadSelected() {
    const entry = this.edits.get(this.selected);
    if (!entry || entry.saving) return;
    if (this.dirty(entry) && !await this.ui.confirm("Discard contact edits?", "Reload this contact from the station and discard your unsaved edits?", "Reload contact", true)) return;
    entry.saving = true; this.syncControls();
    try {
      await this.load({ resetScope: this.scopeChanged });
      if (this.scopeChanged) return;
      const record = await this.api.request("contacts.get", { id: entry.draft.id });
      this.records.set(record.contact.id, record); this.edits.set(record.contact.id, this.makeEntry(record));
      this.redraw();
    } catch (error) { this.notify(explainError(error), "error"); }
    finally { entry.saving = false; this.redraw(); }
  }
  async remove() {
    const entry = this.edits.get(this.selected);
    if (!entry || entry.saving) return;
    if (!entry.version) { this.edits.delete(entry.draft.id); this.selected = null; this.redraw(); return; }
    if (!await this.ui.confirm("Delete contact?", "Delete this contact from the station's address book for every app? Unsaved edits to it will not be saved.", "Delete contact", true)) return;
    entry.saving = true; this.syncControls();
    try {
      await this.api.request("contacts.delete", { scope: clone(entry.scope), id: entry.draft.id, expected_version: entry.version });
      this.records.delete(entry.draft.id); this.edits.delete(entry.draft.id); this.selected = null;
      this.notify("Contact deleted.", "success");
    } catch (error) { if (error.code === "conflict") entry.conflict = true; this.notify(explainError(error), "error"); }
    finally { entry.saving = false; this.redraw(); }
  }
  field(field, entry) {
    const { el } = this.ui;
    const id = `contact-${field.path.replaceAll(".", "-")}`;
    const value = getPath(entry.draft, field.path);
    const wrapper = el("div", { className: "field" });
    const error = el("p", { id: `${id}-error`, className: "field-error", hidden: !entry.errors.has(field.path) }, entry.errors.get(field.path));
    let control;
    if (field.type === "ref") {
      control = el("select", { id, "aria-describedby": `${id}-error`, onChange: (event) => {
        setPath(entry.draft, field.path, event.target.value); entry.errors.delete(field.path); error.hidden = true; event.target.removeAttribute("aria-invalid"); this.syncControls();
      } }, el("option", { value: "" }, "Choose a gateway…"),
      this.routes.map((gateway) => el("option", { value: gateway.id }, `${gateway.name} · ISSI ${gateway.gateway_issi}`)));
      if (value && !this.routes.some((gateway) => gateway.id === value)) control.append(el("option", { value }, `Unavailable gateway: ${value}`));
      control.value = value || "";
    } else {
      control = el("input", { id, type: field.type === "number" ? "number" : "text", min: field.min, max: field.max,
        step: field.type === "number" ? "1" : null, "aria-describedby": `${id}-error`, spellcheck: "false",
        onInput: (event) => {
          const parsed = parseField(field, event.target.value);
          if (parsed.error) {
            entry.raw.set(field.path, event.target.value); entry.errors.set(field.path, parsed.error);
            error.textContent = parsed.error; error.hidden = false; event.target.setAttribute("aria-invalid", "true");
          } else {
            entry.raw.delete(field.path); entry.errors.delete(field.path); setPath(entry.draft, field.path, parsed.value);
            error.hidden = true; event.target.removeAttribute("aria-invalid");
          }
          this.syncControls();
        } });
      control.value = entry.raw.has(field.path) ? entry.raw.get(field.path) : value ?? "";
    }
    if (entry.errors.has(field.path)) control.setAttribute("aria-invalid", "true");
    wrapper.append(el("label", { for: id }, field.label), control, error);
    return wrapper;
  }
  render() {
    const { el, button, heading, notice, empty } = this.ui;
    if (this.refreshNeeded && !this.loading && !this.scopeChanged && this.api.connected) queueMicrotask(() => { if (this.refreshNeeded) void this.load(); });
    const entry = this.edits.get(this.selected);
    const root = el("div", { className: "contacts-page" });
    if (entry) {
      root.append(button("← Back to contacts", () => { this.selected = null; this.redraw(); }, { className: "back" }),
        heading(entry.draft.name || "New contact", "Save changes here, separately from radio programming.", [
          el("span", { id: "contact-edit-state", className: "draft-state", role: "status" }),
          button("Save contact", () => this.save(), { className: "primary", "data-contact-save": true }),
        ]));
      if (entry.conflict || this.scopeChanged) root.append(notice("This contact or the station data changed. Your edits are still here; they have not overwritten anything.", "warning", [
        button("Reload contact", () => this.reloadSelected(), { "data-contact-online": true }),
        button("Copy to new contact", () => this.newContact(entry.draft)),
      ]));
      if (entry.uncertain) root.append(notice("The save is not confirmed. Refresh before trying again; it will not be sent again automatically.", "warning", [
        button("Check saved contact", () => this.load(), { "data-contact-online": true }),
      ]));
      const record = this.records.get(entry.draft.id);
      if (record?.route_error) root.append(notice(`Saved contact unavailable: ${record.route_error.message}`, "warning"));
      const type = el("select", { id: "contact-kind", onChange: (event) => {
        entry.draft.target = event.target.value === "external" ? { kind: "external", gateway: "", number: "" } : { kind: "issi", issi: 0 };
        for (const key of entry.raw.keys()) if (key.startsWith("target.")) entry.raw.delete(key);
        entry.errors.clear(); if (event.target.value === "issi") entry.raw.set("target.issi", ""); this.redraw();
      } }, el("option", { value: "issi" }, "Individual ISSI"), el("option", { value: "external" }, "External number"));
      type.value = entry.draft.target.kind;
      const fields = recordFields("contacts", entry.draft);
      root.append(el("section", { className: "surface contact-form-surface" }, el("div", { id: "contact-form", className: "surface-body form-grid" },
        fields.filter((field) => !field.path.startsWith("target.")).map((field) => this.field(field, entry)),
        el("div", { className: "field full" }, el("label", { for: "contact-kind" }, "Contact type"), type),
        fields.filter((field) => field.path.startsWith("target.")).map((field) => this.field(field, entry)),
        entry.draft.target.kind === "external" ? el("p", { className: "help full" }, this.routeReason || "Uses gateways in the running setup, or the boot-selected setup while the radio is off.") : null)),
      el("div", { className: "actions" },
        button(entry.version ? "Delete contact" : "Discard new contact", () => this.remove(), { className: "danger", "data-contact-online": true }),
        entry.version ? button("Reload contact", () => this.reloadSelected(), { "data-contact-online": true }) : null,
        button("Download contact copy", () => {
          if (entry.raw.size || entry.errors.size) { this.notify("Correct invalid contact fields before downloading.", "error"); return; }
          this.ui.download(entry.draft, "contact-draft.json");
        })));
    } else {
      root.append(heading("Contacts", "One address book shared by the apps using this station.", [
        button("New contact", () => this.newContact(), { className: "primary", disabled: !this.scope || this.scopeChanged }),
      ]));
      const search = el("input", { type: "search", placeholder: this.next ? "Find in loaded contacts…" : "Find a contact…", "aria-label": "Find contacts", onInput: (event) => {
        this.search = event.target.value; populate();
      } });
      search.value = this.search;
      const list = el("div", { className: "contact-list" });
      const count = el("p", { className: "help", role: "status" });
      const populate = () => {
        const all = new Map([...this.records].map(([id, record]) => [id, record.contact]));
        for (const [id, edit] of this.edits) if (this.dirty(edit) && !all.has(id)) all.set(id, edit.draft);
        const query = this.search.trim().toLocaleLowerCase();
        const matching = [...all.values()].filter((contact) => `${contact.name} ${contact.callsign || ""} ${contact.target.issi || contact.target.number || ""}`.toLocaleLowerCase().includes(query))
          .sort((a, b) => a.name.localeCompare(b.name) || a.id.localeCompare(b.id));
        count.textContent = `${this.records.size} ${this.records.size === 1 ? "contact" : "contacts"} loaded${this.next ? " · more available; search covers loaded contacts" : ""}`;
        list.replaceChildren(...matching.map((contact) => {
          const record = this.records.get(contact.id);
          const draft = this.edits.get(contact.id);
          return el("div", { className: "contact-list-row" },
            button(contact.name || "New contact", () => this.open(contact.id), { className: "contact-open" }),
            el("span", {}, contact.target.kind === "issi" ? `ISSI ${contact.target.issi || "not set"}` : contact.target.number),
            record?.route_error ? el("span", { className: "badge warning" }, "Gateway unavailable")
              : draft && this.dirty(draft) ? el("span", { className: "badge" }, "Unsaved") : null);
        }));
        if (!matching.length) list.append(empty(this.loading ? "Loading contacts…" : query ? "No matching contacts" : "No contacts yet",
          this.next ? "Load more contacts or clear the search." : query ? "Try another name or address." : "Create a contact, or open an older settings file in Maintenance to import its contacts.",
          !query ? [el("a", { href: "#maintenance" }, "Open settings import")] : []));
      };
      populate();
      root.append(el("div", { className: "contact-list-tools" }, search,
        button("Refresh contacts", () => this.load(), { "data-contact-online": true })), count,
        el("section", { className: "surface" }, list));
      if (this.next) root.append(el("div", { className: "actions" }, button("Load more contacts", () => this.load({ more: true }), { "data-contact-online": true })));
    }
    if (this.error) root.append(notice(this.error, "error"));
    if (this.scopeChanged) root.append(notice("The station data was restored or replaced. Reload the book; unsaved drafts will remain separate.", "warning", [
      button("Reload address book", () => this.load({ resetScope: true }), { "data-contact-online": true }),
    ]));
    if (this.imports.length) root.append(this.renderImports());
    queueMicrotask(() => this.syncControls());
    return root;
  }
  renderImports() {
    const { el, button } = this.ui;
    const pending = this.imports.filter((item) => item.state !== "saved");
    return el("details", { className: "contact-imports", open: pending.length > 0 },
      el("summary", {}, `Contacts from files: ${pending.length} waiting`),
      el("p", { className: "help" }, "Import adds new contacts only. Existing contacts are never overwritten. External numbers need a gateway in the active radio setup."),
      el("ul", {}, this.imports.map((item) => el("li", {},
        el("strong", {}, item.contact.name), ` · ${item.state === "saved" ? "Saved" : item.error || item.source}`,
        item.state === "uncertain" ? button("Check saved copy", () => this.checkImport(item), { disabled: this.importing || !this.api.connected }) : null,
        item.state === "error" ? button("Edit as new contact", () => this.newContact(item.contact), { disabled: this.importing }) : null))),
      el("div", { className: "actions" },
        button(this.importing ? "Importing…" : "Add new contacts", () => this.importContacts(), { className: "primary", "data-contact-import": true, disabled: this.importing || !pending.length || !this.scope || this.scopeChanged || !this.api.connected }),
        button("Clear import list", () => { if (!this.importing) { this.imports = []; this.redraw(); } }, { disabled: this.importing })));
  }
  async importContacts() {
    if (this.importing || !this.scope || this.scopeChanged || !this.api.connected) return;
    this.importing = true; this.redraw();
    const scope = clone(this.scope);
    let added = 0;
    for (const item of this.imports.filter((row) => row.state !== "saved" && row.state !== "uncertain")) {
      item.scope = clone(scope);
      try {
        const record = await this.api.request("contacts.save", { scope, expected_version: 0, contact: clone(item.contact) });
        this.records.set(record.contact.id, record); item.state = "saved"; item.error = null; added++;
      } catch (error) {
        item.state = ["timeout", "disconnected"].includes(error.code) ? "uncertain" : "error";
        item.error = error.code === "conflict" ? "Already exists or the book changed; not overwritten." : explainError(error);
        if (["timeout", "disconnected", "store_unavailable", "unauthorized", "forbidden"].includes(error.code)) break;
      }
    }
    this.importing = false; this.redraw();
    const remaining = this.imports.filter((item) => item.state !== "saved").length;
    this.notify(`${added} ${added === 1 ? "contact" : "contacts"} added. ${remaining} still need attention.`, remaining ? added ? "warning" : "error" : "success");
  }
  async checkImport(item) {
    try {
      await this.api.request("contacts.list", { scope: clone(item.scope), limit: 1 });
      const record = await this.api.request("contacts.get", { id: item.contact.id });
      if (sameDocument(record.contact, item.contact)) {
        item.state = "saved"; item.error = null; this.records.set(record.contact.id, record);
      } else {
        item.state = "error"; item.error = "A contact with this ID has different details. It was not overwritten.";
      }
    } catch (error) { item.error = explainError(error); }
    this.redraw();
  }
}

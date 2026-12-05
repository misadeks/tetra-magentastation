import test from "node:test";
import assert from "node:assert/strict";
import { AddressBook } from "../contacts.js";
import { StationError } from "../api.js";
import { fixtureContacts, fixtureDocument, token } from "./station-fixture.js";

globalThis.document = { querySelector: () => null, querySelectorAll: () => [] };
const scope = { store_id: "book", recovery_epoch: "epoch" };
function setup(handler) {
  const requests = [];
  const api = { connected: true, request: async (op, args) => { requests.push({ op, args }); return handler(op, args); } };
  const book = new AddressBook(api, { active: () => false, busy: () => false, program: () => token(1) });
  book.scope = structuredClone(scope);
  book.loaded = true;
  const record = fixtureContacts()[0];
  book.records.set(record.contact.id, structuredClone(record));
  book.open(record.contact.id);
  return { book, requests, entry: book.edits.get(record.contact.id) };
}
test("contact Save uses its own scope and row version, never radio Save or Apply", async () => {
  const { book, requests, entry } = setup((op, args) => ({ contact: args.contact, version: 2 }));
  entry.draft.name = "Changed name";
  await book.save();
  assert.deepEqual(requests.map((request) => request.op), ["contacts.save"]);
  assert.deepEqual(requests[0].args, { scope, expected_version: 1, contact: entry.draft });
  assert.equal(book.hasUnsaved(), false);
});
test("a contact conflict preserves the draft and original version without replay", async () => {
  const { book, requests, entry } = setup(() => { throw new StationError("conflict", "Version changed"); });
  entry.draft.name = "Keep these edits";
  await book.save();
  assert.equal(entry.conflict, true);
  assert.equal(entry.version, 1);
  assert.equal(entry.draft.name, "Keep these edits");
  await book.save();
  assert.equal(requests.length, 1);
});
test("full, read-only and I/O contact failures retain unsaved edits", async () => {
  for (const code of ["storage_full", "read_only", "io"]) {
    const { book, entry, requests } = setup(() => { throw new StationError(code, "Cannot commit"); });
    entry.draft.name = "Not saved";
    await book.save();
    assert.equal(book.dirty(entry), true);
    assert.equal(entry.original.name, "Test contact");
    assert.equal(entry.version, 1);
    assert.equal(entry.saving, false);
    assert.equal(requests.length, 1);
  }
});
test("restored-book notices fence old drafts even after reading the new book", async () => {
  const newer = { ...scope, recovery_epoch: "restored" };
  const { book, entry, requests } = setup((op) => {
    if (op === "config.read") return { document: fixtureDocument() };
    if (op === "contacts.list") return { scope: newer, contacts: fixtureContacts(), next: null };
    throw new Error(`Unexpected ${op}`);
  });
  entry.draft.name = "Preserved across restore";
  book.onChange({ scope: newer, id: "contact", version: 2 });
  assert.equal(book.scopeChanged, true);
  await book.load({ resetScope: true });
  assert.equal(entry.conflict, true);
  assert.deepEqual(entry.scope, scope);
  assert.deepEqual(book.scope, newer);
  await book.save();
  assert.equal(requests.some((request) => request.op === "contacts.save"), false);
  assert.equal(entry.draft.name, "Preserved across restore");
});
test("uncertain contact saves are read back, not automatically repeated", async () => {
  let written;
  const { book, entry, requests } = setup((op, args) => {
    if (op === "contacts.save") { written = structuredClone(args.contact); throw new StationError("disconnected", "Lost acknowledgement"); }
    if (op === "contacts.list") return { scope, contacts: [{ contact: written, version: 2 }], next: null };
    if (op === "contacts.get") return { contact: written, version: 2 };
    if (op === "config.read") return { document: fixtureDocument() };
    throw new Error(`Unexpected ${op}`);
  });
  entry.draft.name = "Saved before disconnect";
  await book.save();
  assert.equal(entry.uncertain, true);
  await book.save();
  assert.equal(requests.filter((request) => request.op === "contacts.save").length, 1);
  await book.load();
  assert.equal(entry.uncertain, false);
  assert.equal(book.dirty(entry), false);
  assert.equal(requests.filter((request) => request.op === "contacts.save").length, 1);
});
test("contact imports create rows explicitly and preserve per-row conflicts", async () => {
  const { book, requests } = setup((op, args) => {
    if (args.contact.id === "contact") throw new StationError("conflict", "Already exists");
    return { contact: args.contact, version: 1 };
  });
  const contacts = fixtureContacts().slice(0, 2).map((record) => record.contact);
  book.queueImport(contacts);
  assert.equal(requests.length, 0);
  await book.importContacts();
  assert.equal(book.imports[0].state, "error");
  assert.equal(book.imports[1].state, "saved");
  assert.deepEqual(requests.map((request) => [request.op, request.args.expected_version]), [["contacts.save", 0], ["contacts.save", 0]]);
  assert.equal(book.hasUnsaved(), true);
});

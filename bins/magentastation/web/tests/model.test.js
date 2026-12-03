import test from "node:test";
import assert from "node:assert/strict";
import { Draft, clone, sameRevision, newRecord, referencesTo, parseField, ordered } from "../model.js";
import { fixtureDocument, token } from "./station-fixture.js";

test("a draft preserves pending saved programming and invalidates staged plans on edit", () => {
  const saved = fixtureDocument();
  saved.subscriber.issi = 200002;
  const draft = new Draft();
  draft.load({ revision: token(2), document: saved });
  draft.document.codeplug.contacts[0].name = "Edited contact";
  draft.changed();
  const generation = draft.generation;
  assert.equal(draft.document.subscriber.issi, 200002);
  assert.equal(saved.codeplug.contacts[0].name, "Test contact");
  assert.equal(draft.dirty, true);
  assert.equal(draft.staged({ stage_id: "s1", base_revision: token(2), validation: { valid: true } }, generation), true);
  draft.changed();
  assert.equal(draft.stage, null);
  assert.equal(draft.staged({ stage_id: "stale", base_revision: token(2) }, generation), false);
  assert.equal(draft.staged({ stage_id: "wrong-base", base_revision: token(1) }, draft.generation), false);
});

test("an invalid server validation result cannot enable Save", () => {
  const draft = new Draft();
  draft.load({ revision: token(1), document: fixtureDocument() });
  const result = { stage_id: "invalid-stage", base_revision: token(1), validation: { valid: false, errors: [{ path: "subscriber.issi", message: "Invalid" }] } };
  assert.equal(draft.staged(result, draft.generation), true);
  assert.equal(draft.stage, null);
  assert.equal(draft.validation.valid, false);
});

test("revision identity includes store and recovery epoch, not just revision counter", () => {
  assert.equal(sameRevision(token(1), clone(token(1))), true);
  assert.equal(sameRevision(token(1), { ...token(1), store_id: "other" }), false);
  assert.equal(sameRevision(token(1), { ...token(1), recovery_epoch: "restored" }), false);
});

test("reference checks prevent hidden cascade deletion and keep stable IDs independent of names", () => {
  const document = fixtureDocument();
  assert.deepEqual(referencesTo(document, "networks", "home"), ["Home network"]);
  assert.deepEqual(referencesTo(document, "folders", "work"), ["Talkgroup Test group"]);
  assert.deepEqual(referencesTo(document, "talkgroups", "group"), ["Scanlist Test scan"]);
  assert.deepEqual(referencesTo(document, "gateways", "gateway"), []);
  document.codeplug.contacts[0].target = { kind: "external", gateway: "gateway", number: "12" };
  assert.deepEqual(referencesTo(document, "gateways", "gateway"), ["Contact Test contact"]);
  const contact = newRecord("contacts", document, "external");
  assert.equal(contact.target.gateway, "gateway");
  const id = contact.id;
  contact.name = "Renamed";
  assert.equal(contact.id, id);
});

test("numeric controls reject blank required values, fractions, overflow and malformed lists", () => {
  const field = { type: "number", min: 1, max: 16777215 };
  for (const raw of ["", " ", "1.5", "NaN", "Infinity", "16777216", "-1"]) {
    assert.ok(parseField(field, raw).error, raw);
  }
  assert.equal(parseField(field, "16777215").value, 16777215);
  assert.equal(parseField({ ...field, nullable: true }, "").value, null);
  const list = { type: "numbers", min: 1, max: 4294967295 };
  assert.deepEqual(parseField(list, "439825000\n439850000").value, [439825000, 439850000]);
  assert.ok(parseField(list, "100,wrong").error);
});

test("ordering ties use stable IDs instead of mutable display names", () => {
  const rows = [{ id: "b", name: "A", order: 10 }, { id: "a", name: "Z", order: 10 }];
  assert.deepEqual(ordered(rows).map((row) => row.id), ["a", "b"]);
  assert.deepEqual(rows.map((row) => row.id), ["b", "a"]);
});

import test from "node:test";
import assert from "node:assert/strict";
import {
  Draft, clone, sameRevision, newRecord, referencesTo, parseField, ordered, sameDocument,
  folderMembers, moveTalkgroups, placeTalkgroups, reorderTalkgroups, removeFolderKeepingTalkgroups, recordFields,
  DOCUMENT_VERSION, singletonFields, startupHome, setStartupMode, referenceOptions, randomUuid,
} from "../model.js";
import { fixtureDocument, token } from "./station-fixture.js";

test("a draft preserves pending saved programming and invalidates staged plans on edit", () => {
  const saved = fixtureDocument();
  saved.subscriber.issi = 200002;
  const draft = new Draft();
  draft.load({ revision: token(2), document: saved });
  draft.document.codeplug.networks[0].name = "Edited network";
  draft.changed();
  const generation = draft.generation;
  assert.equal(draft.document.subscriber.issi, 200002);
  assert.equal(saved.codeplug.networks[0].name, "Test network");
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

test("UUIDs use native crypto or correctly masked secure random bytes over HTTP", () => {
  const native = { randomUUID() { assert.equal(this, native); return "native-uuid"; } };
  assert.equal(randomUuid(native), "native-uuid");
  let draws = 0;
  const fallback = {
    getRandomValues(bytes) {
      assert.equal(this, fallback);
      assert.ok(bytes instanceof Uint8Array);
      assert.equal(bytes.length, 16);
      bytes.forEach((_value, index) => { bytes[index] = index + draws; });
      draws += 1;
      return bytes;
    },
  };
  const first = randomUuid(fallback);
  assert.equal(first, "00010203-0405-4607-8809-0a0b0c0d0e0f");
  assert.notEqual(randomUuid(fallback), first);
  assert.equal(draws, 2);
  assert.throws(() => randomUuid({}), /Secure random number generation is unavailable/);
  assert.throws(() => randomUuid(null), /Secure random number generation is unavailable/);
});

test("reference checks prevent hidden cascade deletion and keep stable IDs independent of names", () => {
  const document = fixtureDocument();
  assert.deepEqual(referencesTo(document, "networks", "home"), ["Home network"]);
  assert.deepEqual(referencesTo(document, "folders", "work"), ["Talkgroup Test group"]);
  assert.deepEqual(referencesTo(document, "talkgroups", "group"), ["Scanlist Test scan"]);
  assert.deepEqual(referencesTo(document, "gateways", "gateway"), []);
  assert.equal(Object.hasOwn(document.codeplug, "contacts"), false);
  assert.throws(() => newRecord("contacts", document), /not a versioned/);
  const gateway = newRecord("gateways", document);
  const id = gateway.id;
  gateway.name = "Renamed";
  assert.equal(gateway.id, id);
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

test("folder-first moves keep canonical groups and all scanlist/startup references", () => {
  const document = fixtureDocument();
  document.codeplug.folders.push({ id: "other", name: "Other", order: 10 });
  const original = document.codeplug.talkgroups[0];
  const existing = { ...clone(original), id: "other-group", name: "Other", gssi: 102, folder: "other", order: 80 };
  document.codeplug.talkgroups.push(existing);
  document.codeplug.startup.attach_talkgroups = [original.id];
  moveTalkgroups(document, [original.id, existing.id], "other");
  assert.equal(document.codeplug.talkgroups.length, 2);
  assert.equal(document.codeplug.talkgroups[0], original);
  assert.deepEqual(folderMembers(document, "other").map((group) => group.id), ["other-group", "group"]);
  assert.deepEqual(document.codeplug.scanlists[0].talkgroups, ["group"]);
  assert.deepEqual(document.codeplug.startup.attach_talkgroups, ["group"]);
  assert.equal(original.gssi, 101);
  const before = clone(document);
  assert.throws(() => moveTalkgroups(document, [original.id], "missing"), /no longer exists/);
  assert.deepEqual(document, before);
  assert.equal(recordFields("talkgroups", original).some((field) => field.path === "folder"), false);
});

test("bulk reorder is scoped to the open folder and preserves selection order", () => {
  const document = fixtureDocument();
  document.codeplug.talkgroups.push(
    { ...clone(document.codeplug.talkgroups[0]), id: "two", gssi: 102, order: 10 },
    { ...clone(document.codeplug.talkgroups[0]), id: "three", gssi: 103, order: 20 },
    { ...clone(document.codeplug.talkgroups[0]), id: "unfiled", gssi: 104, folder: null, order: 123 },
  );
  reorderTalkgroups(document, "work", ["group", "two"], 1);
  assert.deepEqual(folderMembers(document, "work").map((group) => group.id), ["three", "group", "two"]);
  assert.equal(document.codeplug.talkgroups.find((group) => group.id === "unfiled").order, 123);
  assert.throws(() => reorderTalkgroups(document, undefined, ["group"], -1), /Open a folder/);
});

test("removing a folder explicitly keeps all talkgroups in Unfiled without deleting references", () => {
  const document = fixtureDocument();
  const id = document.codeplug.talkgroups[0].id;
  removeFolderKeepingTalkgroups(document, "work");
  assert.equal(document.codeplug.folders.length, 0);
  assert.equal(document.codeplug.talkgroups.length, 1);
  assert.equal(document.codeplug.talkgroups[0].folder, null);
  assert.equal(document.codeplug.talkgroups[0].id, id);
  assert.deepEqual(document.codeplug.scanlists[0].talkgroups, [id]);
});

test("dropping talkgroups reorders their folder and preserves group references", () => {
  const document = fixtureDocument();
  const original = document.codeplug.talkgroups[0];
  document.codeplug.talkgroups.push(
    { ...clone(original), id: "two", gssi: 102, order: 10 },
    { ...clone(original), id: "three", gssi: 103, order: 20 },
  );
  assert.equal(placeTalkgroups(document, ["three"], "work", "group"), true);
  assert.deepEqual(folderMembers(document, "work").map((row) => row.id), ["three", "group", "two"]);
  assert.equal(placeTalkgroups(document, ["three", "group"], "work"), true);
  assert.deepEqual(folderMembers(document, "work").map((row) => row.id), ["two", "three", "group"]);
  assert.deepEqual(document.codeplug.scanlists[0].talkgroups, ["group"]);
  assert.equal(document.codeplug.talkgroups[0], original);
  assert.equal(placeTalkgroups(document, ["group"], "work", "group"), false);
});

test("dropping across folders inserts before the target and rejects stale drops atomically", () => {
  const document = fixtureDocument();
  const original = document.codeplug.talkgroups[0];
  document.codeplug.folders.push({ id: "other", name: "Other", order: 10 });
  document.codeplug.talkgroups.push({ ...clone(original), id: "target", gssi: 102, folder: "other" });
  assert.equal(placeTalkgroups(document, ["group"], "other", "target"), true);
  assert.deepEqual(folderMembers(document, "other").map((row) => row.id), ["group", "target"]);
  const before = clone(document);
  for (const [ids, folder, target] of [
    [["group"], undefined, null], [["group"], "missing", null],
    [["group", "group"], "other", null], [["missing"], "other", null], [["group"], "work", "target"],
  ]) {
    assert.throws(() => placeTalkgroups(document, ids, folder, target));
    assert.deepEqual(document, before);
  }
  assert.equal(placeTalkgroups(document, ["group"], null), true);
  assert.equal(document.codeplug.talkgroups[0].folder, null);
});

test("document equality ignores object key order, not ordered list changes", () => {
  assert.equal(sameDocument({ a: 1, b: [2, 3] }, { b: [2, 3], a: 1 }), true);
  assert.equal(sameDocument({ b: [2, 3] }, { b: [3, 2] }), false);
});

test("v2 has network-scoped duplex and no editable host hardware or global table", () => {
  const document = fixtureDocument();
  assert.equal(document.schema_version, DOCUMENT_VERSION);
  assert.equal(Object.hasOwn(document, "device"), false);
  assert.equal(Object.hasOwn(document.codeplug, "duplex"), false);
  const network = newRecord("networks", document);
  assert.deepEqual(network.duplex, {});
  const field = recordFields("networks", document.codeplug.networks[0]).find((item) => item.path === "duplex");
  assert.equal(field.keyKind, "duplex");
  assert.deepEqual(singletonFields("device", document), []);
  assert.equal(singletonFields("advanced", document).some((item) => item.path === "codeplug.duplex" || item.path.startsWith("legacy_seeds.")), false);
  const draft = new Draft();
  assert.throws(() => draft.load({ document: { ...document, schema_version: 1 }, revision: token(1) }), /explicit migration/);
});

test("HOME/LAST conversion preserves explicit fallback references and filters scope without inventing a group", () => {
  const document = fixtureDocument();
  document.codeplug.talkgroups.push({ ...clone(document.codeplug.talkgroups[0]), id: "other", name: "Other", gssi: 102, order: 10 });
  document.codeplug.startup.choice.home = { folder: "work", scanlist: "scan", talkgroup: null };
  const fields = singletonFields("startup", document);
  const talkgroup = fields.find((field) => field.path.endsWith(".talkgroup"));
  assert.deepEqual(referenceOptions(document, talkgroup).map((group) => group.id), ["group"]);
  assert.equal(startupHome(document).talkgroup, null, "materialization belongs to the backend");
  setStartupMode(document, "last_valid");
  assert.deepEqual(document.codeplug.startup.choice, { mode: "last_valid", fallback: { folder: "work", scanlist: "scan", talkgroup: null } });
  assert.equal(Object.hasOwn(document.codeplug.startup.choice, "home"), false);
  assert.deepEqual(referencesTo(document, "folders", "work"), ["Talkgroup Test group", "Talkgroup Other", "Startup fallback"]);
  assert.throws(() => removeFolderKeepingTalkgroups(document, "work"), /startup home or fallback/);
  assert.equal(document.codeplug.folders.length, 1);
  setStartupMode(document, "programmed");
  assert.deepEqual(startupHome(document), { folder: "work", scanlist: "scan", talkgroup: null });
});

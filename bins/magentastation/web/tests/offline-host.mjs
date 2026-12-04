import assert from "node:assert/strict";
import { StationApi } from "../api.js";
import { fixtureDocument } from "./station-fixture.js";
import { sameRevision } from "../model.js";

const address = process.env.MS_INTEGRATION_URL;
const credential = process.env.MS_TEST_TOKEN;
if (!address || !credential) throw new Error("Set MS_INTEGRATION_URL and MS_TEST_TOKEN for an isolated offline host.");
const url = new URL(address);
if (!["127.0.0.1", "localhost", "[::1]"].includes(url.hostname)) throw new Error("This test only permits a loopback disposable host.");
const api = new StationApi({ location: { href: address }, requestTimeout: 20000 });
async function ready(revision) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const status = await api.request("host.status");
    if (status.engine.state === "fault") throw new Error(`Offline engine failed: ${status.engine.reason}`);
    if (status.engine.state === "ready" && status.engine.active && (!revision || sameRevision(status.engine.active.revision, revision))) return status;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error("Offline engine did not acknowledge the selected revision.");
}
try {
  await api.connect(credential);
  const initialStatus = await api.request("host.status");
  assert.equal(initialStatus.hardware?.device?.backend || initialStatus.engine?.backend, "None", "Refusing an unverified or non-offline host hardware profile");
  let saved;
  try { saved = await api.request("config.read"); }
  catch (error) {
    if (error.code !== "store_unavailable" || process.env.MS_ALLOW_DISPOSABLE_INIT !== "1") throw error;
    const document = fixtureDocument();
    await api.request("store.initialize", { document });
    saved = await api.request("config.read");
  }
  assert.equal(saved.document.schema_version, 2, "This test requires the explicit v2 migration first");
  let status = await api.request("host.status");
  if (status.engine.backend && status.engine.backend !== "None") throw new Error("Refusing non-offline engine state.");
  if (status.engine.state === "stopped") await api.request("engine.start");
  status = await ready();
  const generation = status.engine.generation;
  const original = structuredClone(saved.document);
  assert.equal(Object.hasOwn(original.codeplug, "contacts"), false);
  const nativeImport = await api.request("maintenance.import", { format: "station_json", document: original, base_revision: saved.revision });
  assert.deepEqual(nativeImport.contacts, []);
  const oldCodeplug = structuredClone(original.codeplug);
  const importedContact = { id: `offline-import-${crypto.randomUUID()}`, name: "Offline import check", callsign: null, target: { kind: "issi", issi: 100002 } };
  oldCodeplug.contacts = [{ ...importedContact, order: 0 }];
  oldCodeplug.duplex = oldCodeplug.networks[0].duplex;
  for (const network of oldCodeplug.networks) delete network.duplex;
  delete oldCodeplug.startup.choice;
  const migrated = await api.request("maintenance.import", {
    format: "codeplug_v1_json", document: { schema_version: 1, codeplug: oldCodeplug }, base_revision: saved.revision,
  });
  assert.equal(migrated.document.schema_version, 2);
  assert.equal(Object.hasOwn(migrated.document.codeplug, "contacts"), false);
  assert.deepEqual(migrated.contacts, [importedContact]);
  await assert.rejects(api.request("contacts.get", { id: importedContact.id }), "Import must not save extracted contacts");
  const book = await api.request("contacts.list", { limit: 1 });
  const newContact = { ...importedContact, id: `offline-book-${crypto.randomUUID()}` };
  let created;
  let deleted = false;
  try {
    created = await api.request("contacts.save", { scope: book.scope, expected_version: 0, contact: newContact });
    assert.ok(Number.isSafeInteger(created.version) && created.version > 0);
    assert.deepEqual((await api.request("contacts.get", { id: newContact.id })).contact, newContact);
    const updated = await api.request("contacts.save", { scope: book.scope, expected_version: created.version, contact: { ...newContact, name: "Updated offline contact" } });
    assert.notEqual(updated.version, created.version);
    await assert.rejects(api.request("contacts.save", { scope: book.scope, expected_version: created.version, contact: newContact }), (error) => error.code === "conflict");
    const deletion = await api.request("contacts.delete", { scope: book.scope, id: newContact.id, expected_version: updated.version });
    deleted = true;
    assert.equal(deletion.deleted, true);
    await assert.rejects(api.request("contacts.save", { scope: book.scope, expected_version: created.version, contact: newContact }), (error) => error.code === "conflict");
    const recreated = await api.request("contacts.save", { scope: book.scope, expected_version: 0, contact: newContact });
    deleted = false;
    assert.notEqual(recreated.version, created.version);
    assert.notEqual(recreated.version, updated.version);
    await assert.rejects(api.request("contacts.save", { scope: book.scope, expected_version: created.version, contact: newContact }), (error) => error.code === "conflict");
    await api.request("contacts.delete", { scope: book.scope, id: newContact.id, expected_version: recreated.version });
    deleted = true;
    assert.ok(sameRevision((await api.request("config.read")).revision, saved.revision), "Contact writes must not create radio revisions");
  } finally {
    if (created && !deleted) {
      const current = await api.request("contacts.get", { id: newContact.id });
      await api.request("contacts.delete", { scope: book.scope, id: newContact.id, expected_version: current.version });
    }
  }
  const candidate = structuredClone(original);
  candidate.codeplug.networks[0].name = `${candidate.codeplug.networks[0].name || "Test"} (offline browser test)`;
  const stage = await api.request("config.stage", { document: candidate, base_revision: saved.revision });
  assert.equal(stage.validation.valid, true);
  assert.equal(stage.restart_required, false, "A label-only change against a live matching engine should not restart");
  const committed = await api.request("config.commit", { stage_id: stage.stage_id, expected_revision: saved.revision });
  const pending = await api.request("config.read");
  assert.ok(sameRevision(pending.revision, committed.revision));
  assert.ok(sameRevision(pending.boot_selected, saved.boot_selected), "Save must not select boot");
  assert.ok(sameRevision(pending.active.revision, saved.active?.revision || status.engine.active.revision), "Save must not activate");
  await assert.rejects(api.request("config.stage", { document: original, base_revision: saved.revision }), (error) => error.code === "conflict");
  await api.request("config.apply", { revision: committed.revision, allow_disruption: false });
  const active = await ready(committed.revision);
  assert.equal(active.engine.generation, generation);
  assert.equal(api.connected, true, "Management session must survive Apply");
  const restore = await api.request("config.stage", { document: original, base_revision: committed.revision });
  const restored = await api.request("config.commit", { stage_id: restore.stage_id, expected_revision: committed.revision });
  await api.request("config.apply", { revision: restored.revision, allow_disruption: false });
  await ready(restored.revision);
  assert.deepEqual((await api.request("config.read")).document, original);
  console.log("Real offline host: separate contact CRUD/CAS, explicit v1 contact extraction without saving, v2 import, radio stage/CAS save, saved/boot/active separation, metadata Apply, original settings restored.");
} finally {
  api.close();
}

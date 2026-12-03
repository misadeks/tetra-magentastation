// Synthetic test data only. Production code never imports this module.
export const token = (id = 1) => ({ store_id: "test-store", recovery_epoch: "test-epoch", revision_id: `test-revision-${id}` });
export function fixtureDocument() {
  return {
    schema_version: 1,
    subscriber: {
      issi: 100001, subscriber_class: 1,
      registration: { class_of_ms: 1572960, initial_class_of_ms: false, initial_ssi: false, initial_mni: false, initial_groups: false, request_to_append_la: false, energy_saving_mode: null },
    },
    device: { backend: "None", soapysdr: null },
    legacy_seeds: { initial_downlink_hz: null, initial_uplink_hz: null, cell: { main_carrier: 0, band: 0, offset_hz: 0, duplex_index: 0, custom_duplex_spacing: null, reverse_operation: false, location_area: 0, colour_code: 0 } },
    codeplug: {
      id: "test-codeplug", home_network: "home",
      networks: [{ id: "home", name: "Test network", order: 0, mcc: 901, mnc: 9999, priority_hint: 0 }],
      folders: [{ id: "work", name: "Test folder", order: 0 }],
      talkgroups: [{ id: "group", name: "Test group", order: 0, gssi: 101, folder: "work", class_of_usage_hint: null }],
      frequency_lists: [{ id: "primary", name: "Test frequencies", order: 0, dwell_ms_hint: 1000, source: { kind: "list", frequencies_hz: [439825000, 439850000] } }],
      acquisition: ["primary"],
      scanlists: [{ id: "scan", name: "Test scan", order: 0, talkgroups: ["group"] }],
      startup: { attach_talkgroups: [], raw_attach_groups: [], enabled_scanlists: [] },
      gateways: [{ id: "gateway", name: "Test gateway", order: 0, gateway_issi: 8000002, prefix: null }],
      contacts: [{ id: "contact", name: "Test contact", order: 0, callsign: null, target: { kind: "issi", issi: 100002 } }],
      duplex: {}, features: { home_display: { enabled: false, pid: 130 } }, legacy: { carrier_hints: [] },
    },
  };
}
export function fixtureStatus() {
  return {
    host_lifetime: "TEST_FIXTURE_NOT_RADIO",
    storage: { state: "ready", reason: null, heads: {} },
    engine: { state: "ready", generation: 1, reason: null, backend: "None", active: null, applying: null, runtime: null, calls: [], pending_originations: 0, restarts: 0 },
    controller: { held: true }, capabilities: {},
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

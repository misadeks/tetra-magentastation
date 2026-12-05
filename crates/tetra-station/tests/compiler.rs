use tetra_config::magentastation as legacy;
use tetra_station::model::*;
use tetra_station::{TargetProfile, compile, export_legacy, import_legacy};

fn offline() -> StationDocument {
    import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document
}

#[test]
fn documented_codeplug_json_is_a_valid_complete_programming_document() {
    let document: StationDocument = serde_json::from_str(include_str!("../../../example_config/codeplug.json")).unwrap();
    compile(&document, &TargetProfile::default()).unwrap();
}

#[test]
fn complete_example_migrates_all_supported_domains_without_authored_seed_invention() {
    let input = include_str!("../../../example_config/config-ms.toml");
    let previous = legacy::from_toml_str(input).unwrap();
    let migrated = import_legacy(input).unwrap();
    let new = &migrated.document;
    assert_eq!(new.subscriber.registration, previous.ms.as_ref().unwrap().registration);
    assert_eq!(migrated.contacts.len(), previous.codeplug.contacts.len());
    assert_eq!(new.codeplug.gateways.len(), previous.codeplug.gateways.len());
    assert_eq!(new.codeplug.legacy.carrier_hints.len(), previous.codeplug.carrier_overrides.len());
    assert!(new.legacy_seeds.initial_downlink_hz.is_none());
    assert!(new.legacy_seeds.initial_uplink_hz.is_none());
    let compiled = compile(new, &TargetProfile::default()).unwrap();
    assert_eq!(compiled.scan_candidates_hz, previous.codeplug.scan_candidate_frequencies());
    assert_eq!(compiled.initial_groups, previous.initial_groups().unwrap().as_slice());
    let now = tetra_station::materialize_engine(new, &TargetProfile::default(), migrated.host_device.as_ref().unwrap(), None)
        .unwrap()
        .stack_config()
        .unwrap();
    let hardware = now.phy_io.soapysdr.unwrap();
    let old = previous.phy_io.soapysdr.unwrap();
    assert_eq!(hardware.rx_gains, old.rx_gains);
    assert_eq!(hardware.tx_gains, old.tx_gains);
    assert_eq!(hardware.fs, old.fs);
    assert!(hardware.dl_freq_seeded);
    let exported = export_legacy(new).unwrap();
    let roundtrip = import_legacy(&exported.toml).unwrap();
    assert_eq!(roundtrip.document.codeplug.frequency_lists, new.codeplug.frequency_lists);
    assert!(!exported.warnings.is_empty());
}

#[test]
fn labels_and_stored_hints_do_not_change_engine_settings_but_acquisition_does() {
    let mut doc = import_legacy(include_str!("../../../example_config/config-ms.toml"))
        .unwrap()
        .document;
    let before = compile(&doc, &TargetProfile::default()).unwrap().engine_settings;
    for folder in &mut doc.codeplug.folders {
        folder.name.push_str(" renamed");
        folder.order += 10;
    }
    for group in &mut doc.codeplug.talkgroups {
        group.name.push_str(" renamed");
        group.class_of_usage_hint = Some(7);
    }
    for scanlist in &mut doc.codeplug.scanlists {
        scanlist.name.push_str(" renamed");
    }
    for list in &mut doc.codeplug.frequency_lists {
        list.name.push_str(" renamed");
        list.dwell_ms_hint += 1;
    }
    for network in &mut doc.codeplug.networks {
        network.priority_hint += 1;
        network.name = Some("Renamed".into());
    }
    for gateway in &mut doc.codeplug.gateways {
        gateway.name.push_str(" renamed");
    }
    assert_eq!(before, compile(&doc, &TargetProfile::default()).unwrap().engine_settings);
    let FrequencySource::List { frequencies_hz } = &mut doc.codeplug.frequency_lists[0].source else {
        panic!()
    };
    frequencies_hz.reverse();
    assert_ne!(before, compile(&doc, &TargetProfile::default()).unwrap().engine_settings);
}

#[test]
fn exact_target_limits_deduplicate_candidates_and_count_the_initial_group_union() {
    let mut doc = offline();
    doc.codeplug.frequency_lists = vec![FrequencyList {
        id: "f".into(),
        name: "Frequency".into(),
        order: 0,
        dwell_ms_hint: 1000,
        source: FrequencySource::List {
            frequencies_hz: (0..16).map(|i| 400_000_000 + i * 25_000).collect(),
        },
    }];
    doc.codeplug.acquisition = vec!["f".into()];
    assert_eq!(compile(&doc, &TargetProfile::handset()).unwrap().scan_candidates_hz.len(), 16);
    let FrequencySource::List { frequencies_hz } = &mut doc.codeplug.frequency_lists[0].source else {
        panic!()
    };
    frequencies_hz.push(400_000_000);
    assert!(compile(&doc, &TargetProfile::handset()).is_ok());
    let FrequencySource::List { frequencies_hz } = &mut doc.codeplug.frequency_lists[0].source else {
        panic!()
    };
    frequencies_hz.push(450_000_000);
    assert!(compile(&doc, &TargetProfile::handset()).is_err());
    doc.codeplug.frequency_lists[0].source = FrequencySource::Range {
        band: 4,
        start_carrier: 0,
        stop_carrier: 255,
        step: 1,
        offsets_hz: vec![0],
    };
    assert_eq!(compile(&doc, &TargetProfile::default()).unwrap().scan_candidates_hz.len(), 256);
    doc.codeplug.frequency_lists[0].source = FrequencySource::Range {
        band: 4,
        start_carrier: 0,
        stop_carrier: 256,
        step: 1,
        offsets_hz: vec![0],
    };
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    doc.codeplug.frequency_lists.clear();
    doc.codeplug.acquisition.clear();
    doc.codeplug.startup.raw_attach_groups = (1..=63).collect();
    assert_eq!(compile(&doc, &TargetProfile::default()).unwrap().initial_groups.len(), 63);
    doc.codeplug.talkgroups.push(Talkgroup {
        id: "g".into(),
        name: "Group".into(),
        order: 0,
        gssi: 63,
        folder: None,
        class_of_usage_hint: None,
    });
    doc.codeplug.scanlists.push(Scanlist {
        id: "s".into(),
        name: "Scan".into(),
        order: 0,
        talkgroups: vec!["g".into()],
    });
    doc.codeplug.startup.enabled_scanlists.push("s".into());
    assert_eq!(compile(&doc, &TargetProfile::default()).unwrap().initial_groups.len(), 63);
    doc.codeplug.talkgroups[0].gssi = 64;
    assert!(compile(&doc, &TargetProfile::default()).is_err());
}

#[test]
fn inactive_lists_obey_frequency_limits_without_using_active_scan_capacity() {
    let mut doc = offline();
    let mut target = TargetProfile {
        min_frequency_hz: 400_000_000,
        max_frequency_hz: 400_375_000,
        ..TargetProfile::handset()
    };
    for source in [
        FrequencySource::List {
            frequencies_hz: vec![399_999_999],
        },
        FrequencySource::List {
            frequencies_hz: vec![400_375_001],
        },
        FrequencySource::Range {
            band: 4,
            start_carrier: 0,
            stop_carrier: 1,
            step: 1,
            offsets_hz: vec![-6250],
        },
        FrequencySource::Range {
            band: 4,
            start_carrier: 14,
            stop_carrier: 15,
            step: 1,
            offsets_hz: vec![6250],
        },
    ] {
        doc.codeplug.frequency_lists = vec![FrequencyList {
            id: "unused".into(),
            name: "Unused".into(),
            order: 0,
            dwell_ms_hint: 1000,
            source,
        }];
        assert!(doc.codeplug.acquisition.is_empty());
        assert!(
            compile(&doc, &target).is_err(),
            "an inactive list bypassed deployment frequency limits"
        );
    }
    target.max_frequency_hz = 400_800_000;
    doc.codeplug.frequency_lists = (0..2)
        .map(|index| FrequencyList {
            id: format!("list-{index}"),
            name: format!("List {index}"),
            order: index,
            dwell_ms_hint: 1000,
            source: FrequencySource::List {
                frequencies_hz: (0..16).map(|offset| 400_000_000 + (index * 16 + offset) * 25_000).collect(),
            },
        })
        .collect();
    doc.codeplug.acquisition = vec!["list-0".into()];
    assert_eq!(compile(&doc, &target).unwrap().scan_candidates_hz.len(), 16);
    doc.codeplug.acquisition.push("list-1".into());
    assert!(compile(&doc, &target).is_err());
}

#[test]
fn unsupported_registration_mixed_frequency_sources_and_invalid_seeds_fail_honestly() {
    let mut doc = offline();
    doc.subscriber.registration.class_of_ms = 0x100_0000;
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    doc.subscriber.registration = Registration::default();
    doc.legacy_seeds.initial_downlink_hz = Some(f64::NAN);
    assert!(compile(&doc, &TargetProfile::default()).is_err());
    let input = format!(
        "{}\n[[frequency_list]]\nname='mixed'\nfrequencies=[400000000]\n[frequency_list.range]\nband=4\nstart_carrier=0\nstop_carrier=10",
        include_str!("../../../example_config/config-offline.toml")
    );
    assert!(import_legacy(&input).is_err());
    let input = include_str!("../../../example_config/config-ms.toml").replace("ppm_err = 0", "tx_freq = -1\nppm_err = 0");
    assert!(import_legacy(&input).is_err());
}

use tetra_ms_core::admission::{AdmissionError, AdmissionMode};
use tetra_ms_core::mm::{
    Action, CellId, ClassOfMs, Config, DETACH_DRAIN_SLOTS, Error, Event, GroupAttachment, GroupAttachments, GroupOperation, GroupRequest,
    InitialRegistration, MAX_GROUPS, MAX_REGISTRATION_ATTEMPTS, MmCore, RegState, RegistrationConfig, T351_TIMEOUT_SLOTS,
    T353_TIMEOUT_SLOTS, TransferState,
};
use tetra_ms_types::bits::{BitView, PackedBits};

#[test]
fn receive_only_mm_rejects_registration_sources_without_state_or_wire_actions() {
    let mut engine = core(&[]);
    assert_eq!(engine.admission_mode(), AdmissionMode::Active);
    engine.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    let policy = RegistrationConfig {
        initial: InitialRegistration {
            class_of_ms: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let command = bits("0110000");
    let accept = bits("01010110");
    let before = engine.state().clone();
    for event in [
        Event::Register,
        Event::Groups {
            handle: 1,
            detach_all: false,
            report_requested: false,
            requests: &[],
        },
        Event::Deregister,
        Event::Downlink(command.view()),
        Event::Downlink(accept.view()),
    ] {
        assert_eq!(engine.handle_with_registration(event, &policy), Err(Error::ReceiveOnly));
        assert_eq!(engine.state(), &before);
        assert_eq!(engine.action_count(), 0);
    }
    let cell = CellId { mcc: 2, mnc: 3, la: 4 };
    for (required, wide, force) in [(true, true, false), (false, false, false), (false, true, true)] {
        assert_eq!(
            engine.handle(Event::Activate {
                cell,
                registration_required: required,
                system_wide_services: wide,
                force_register: force,
            }),
            Err(Error::ReceiveOnly),
        );
        assert_eq!(engine.state(), &before);
    }
    engine
        .handle(Event::Activate {
            cell,
            registration_required: false,
            system_wide_services: true,
            force_register: false,
        })
        .unwrap();
    assert_eq!(engine.state().current_cell, Some(cell));
    assert_eq!(engine.state().reg_state, RegState::Idle);
    assert_eq!(engine.action_count(), 0);
    assert_eq!(
        engine.handle(Event::Downlink(bits("011000").view())),
        Err(tetra_ms_types::bits::BitError::Truncated.into())
    );
    for event in [Event::LinkBreak, Event::LinkReopen, Event::LinkBreak] {
        engine.handle(event).unwrap();
    }
    let before = engine.state().clone();
    assert_eq!(engine.handle(Event::Downlink(command.view())), Err(Error::ReceiveOnly));
    assert_eq!(
        engine.handle(Event::Activate {
            cell,
            registration_required: true,
            system_wide_services: true,
            force_register: false,
        }),
        Err(Error::ReceiveOnly),
    );
    assert_eq!(engine.state(), &before);
    assert_eq!(engine.action_count(), 3);
}

#[test]
fn mm_admission_changes_require_idle_drained_state_and_reset_preserves_mode() {
    let config = Config {
        issi: 1,
        mcc: 2,
        mnc: 3,
        initial_la: 4,
    };
    let mut storage = core::mem::MaybeUninit::uninit();
    let engine = MmCore::init_in_place(&mut storage, config, &[]).unwrap();
    assert_eq!(engine.admission_mode(), AdmissionMode::Active);
    engine.handle(Event::LinkBreak).unwrap();
    assert_eq!(engine.set_admission_mode(AdmissionMode::ReceiveOnly), Err(AdmissionError::Busy));
    drain(engine);
    engine.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    assert_eq!(engine.reset(Config { issi: 0, ..config }, &[]), Err(Error::InvalidIdentity));
    assert_eq!(engine.admission_mode(), AdmissionMode::ReceiveOnly);
    engine.reset(config, &[]).unwrap();
    assert_eq!(engine.admission_mode(), AdmissionMode::ReceiveOnly);
    assert_eq!(engine.handle(Event::Register), Err(Error::ReceiveOnly));
    engine.set_admission_mode(AdmissionMode::Active).unwrap();
    engine.handle(Event::Register).unwrap();
    drain(engine);
    assert_eq!(engine.set_admission_mode(AdmissionMode::ReceiveOnly), Err(AdmissionError::Busy));
    engine.handle(Event::Downlink(bits("01010110").view())).unwrap();
    drain(engine);
    assert_eq!(engine.state().reg_state, RegState::Registered);
    assert_eq!(engine.set_admission_mode(AdmissionMode::ReceiveOnly), Err(AdmissionError::Busy));
    engine.reset(config, &[]).unwrap();
    assert_eq!(engine.admission_mode(), AdmissionMode::Active);
}

#[test]
fn registration_class_rejects_reserved_overflow_and_unimplemented_profiles() {
    assert_eq!(ClassOfMs::from_raw(0x18_0060).unwrap(), ClassOfMs::DEFAULT);
    assert_eq!(ClassOfMs::from_raw(0x08_0060).unwrap().raw(), 0x08_0060);
    for raw in [0x100_0000, 0x18_0068, 0x08_0080, 0x18_00e0, u32::MAX] {
        assert_eq!(ClassOfMs::from_raw(raw), Err(Error::InvalidRegistrationConfig));
    }
    for bit in (0..24).filter(|bit| ![3, 5, 6, 7, 14, 20].contains(bit)) {
        assert_eq!(
            ClassOfMs::from_raw(ClassOfMs::DEFAULT.raw() ^ (1 << bit)),
            Err(Error::UnsupportedRegistrationConfig),
            "bit {bit}"
        );
    }
    for version in 0..=3 {
        for voice in [false, true] {
            for clch_needed in [false, true] {
                let raw = 0x08_0000
                    | (u32::from(version) << 5)
                    | if voice { ClassOfMs::VOICE } else { 0 }
                    | if clch_needed { ClassOfMs::CLCH_NEEDED } else { 0 };
                assert_eq!(ClassOfMs::clear_mode(voice, clch_needed, version).unwrap().raw(), raw);
                assert_eq!(ClassOfMs::from_raw(raw).unwrap().raw(), raw);
            }
        }
    }
    for version in [4, 5, 6, 7, 8, 255] {
        assert_eq!(ClassOfMs::clear_mode(false, false, version), Err(Error::InvalidRegistrationConfig));
    }
    assert_eq!(ClassOfMs::from_raw(0x08_0000).unwrap().raw(), 0x08_0000);
    for security in [1 << 15, 1 << 9, 1 << 8] {
        assert_eq!(ClassOfMs::from_raw(0x08_0000 | security), Err(Error::UnsupportedRegistrationConfig));
    }
    for mode in 1..=255 {
        let config = RegistrationConfig {
            initial: InitialRegistration {
                energy_saving_mode: Some(mode),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            config.validate(),
            Err(if mode > 7 {
                Error::InvalidRegistrationConfig
            } else {
                Error::UnsupportedRegistrationConfig
            })
        );
    }
}

#[test]
fn initial_registration_exact_wire_and_retries_preserve_legacy_minimal_demand() {
    let mut engine = core(&[7]);
    let policy = RegistrationConfig {
        class_of_ms: ClassOfMs::from_raw(0x08_0060).unwrap(),
        initial: InitialRegistration {
            class_of_ms: true,
            ssi: true,
            mni: true,
            groups: true,
            request_to_append_la: true,
            energy_saving_mode: Some(0),
        },
    };
    engine
        .configure(Config {
            issi: 1,
            mcc: 2,
            mnc: 3,
            initial_la: 0,
        })
        .unwrap();
    engine.handle_with_registration(Event::Register, &policy).unwrap();
    let actions = drain(&mut engine);
    let Action::Send { sdu, .. } = &actions[0] else { panic!() };
    assert_eq!(
        bit_string(sdu),
        concat!(
            "0010",
            "011",
            "1",
            "0",
            "1",
            "1",
            "000010000000000001100000",
            "1",
            "000",
            "0",
            "1",
            "000000000000000000000001",
            "1",
            "000000001000000000000011",
            "1",
            "0011",
            "00000111000",
            "011",
            "1",
            "1000",
            "00000100100",
            "000001",
            "0",
            "100",
            "00",
            "000000000000000000000111",
            "0",
            "0"
        )
    );
    assert_eq!(sdu.len(), 163);
    engine
        .handle_with_registration(
            Event::Tick {
                elapsed_slots: T351_TIMEOUT_SLOTS + 1,
                detach_transfer: TransferState::Pending,
            },
            &policy,
        )
        .unwrap();
    let retry = drain(&mut engine);
    let Action::Send { sdu, .. } = &retry[0] else { panic!() };
    assert_eq!(bit_string(sdu), "0010011000");
    let mut legacy = core(&[7]);
    legacy.handle(Event::Register).unwrap();
    let Action::Send { sdu, .. } = legacy.poll_action().unwrap() else {
        panic!()
    };
    assert_eq!(bit_string(&sdu), "0010011000");
    let class_only = RegistrationConfig {
        class_of_ms: policy.class_of_ms,
        initial: InitialRegistration {
            class_of_ms: true,
            ..Default::default()
        },
    };
    assert_eq!(
        class_only
            .encode_initial(
                tetra_ms_core::mm::LocationUpdateType::ItsiAttach,
                Config {
                    issi: 1,
                    mcc: 2,
                    mnc: 3,
                    initial_la: 0
                },
                &[],
            )
            .unwrap()
            .as_bytes(),
        &[0x26, 0x61, 0x00, 0x0c, 0x00],
    );
    let registration_only = RegistrationConfig {
        class_of_ms: ClassOfMs::clear_mode(false, false, 0).unwrap(),
        ..class_only
    };
    assert_eq!(
        registration_only
            .encode_initial(
                tetra_ms_core::mm::LocationUpdateType::ItsiAttach,
                Config {
                    issi: 1,
                    mcc: 2,
                    mnc: 3,
                    initial_la: 0
                },
                &[],
            )
            .unwrap()
            .as_bytes(),
        &[0x26, 0x61, 0x00, 0x00, 0x00],
    );
}

#[test]
fn initial_registration_bounds_and_invalid_policy_are_atomic() {
    let policy = RegistrationConfig {
        initial: InitialRegistration {
            groups: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let identity = Config {
        issi: 1,
        mcc: 0,
        mnc: 0,
        initial_la: 0,
    };
    let groups: Vec<u32> = (1..=63).collect();
    let full = policy
        .encode_initial(tetra_ms_core::mm::LocationUpdateType::ItsiAttach, identity, &groups)
        .unwrap();
    assert_eq!(full.len(), 1948);
    assert_eq!(
        policy.encode_initial(tetra_ms_core::mm::LocationUpdateType::ItsiAttach, identity, &[0; 64]),
        Err(Error::GroupCapacity)
    );
    assert_eq!(
        policy.encode_initial(tetra_ms_core::mm::LocationUpdateType::ItsiAttach, identity, &[0x100_0000]),
        Err(Error::InvalidIdentity)
    );
    let mut engine = core(&[]);
    let before = engine.state().clone();
    let invalid = RegistrationConfig {
        initial: InitialRegistration {
            energy_saving_mode: Some(1),
            ..Default::default()
        },
        ..Default::default()
    };
    assert_eq!(
        engine.handle_with_registration(Event::Register, &invalid),
        Err(Error::UnsupportedRegistrationConfig)
    );
    assert_eq!(engine.state(), &before);
    assert_eq!(engine.action_count(), 0);
    for event in [Event::LinkBreak, Event::LinkReopen, Event::LinkBreak] {
        engine.handle(event).unwrap();
    }
    let before = engine.state().clone();
    assert_eq!(
        engine.handle_with_registration(Event::Register, &policy),
        Err(Error::ActionCapacity)
    );
    assert_eq!(engine.state(), &before);
    assert_eq!(engine.action_count(), 3);
}

#[test]
fn zero_issi_is_rejected_by_all_configuration_entry_points() {
    let invalid = Config {
        issi: 0,
        mcc: 234,
        mnc: 5678,
        initial_la: 100,
    };
    assert!(matches!(MmCore::new(invalid, &[]), Err(Error::InvalidIdentity)));
    let mut storage = core::mem::MaybeUninit::<MmCore>::uninit();
    assert!(matches!(
        MmCore::init_in_place(&mut storage, invalid, &[]),
        Err(Error::InvalidIdentity)
    ));
    let mut engine = core(&[]);
    assert_eq!(engine.configure(invalid), Err(Error::InvalidIdentity));
    activate(&mut engine);
    assert_eq!(engine.state().reg_state, RegState::Registering);
}

#[test]
fn malformed_cell_identifiers_do_not_start_or_mutate_registration() {
    let mut engine = core(&[]);
    let valid = CellId {
        mcc: 234,
        mnc: 5678,
        la: 100,
    };
    for cell in [
        CellId { mcc: 1024, ..valid },
        CellId { mnc: 16384, ..valid },
        CellId { la: 16384, ..valid },
    ] {
        assert_eq!(
            engine.handle(Event::Activate {
                cell,
                registration_required: true,
                system_wide_services: true,
                force_register: false,
            }),
            Err(Error::InvalidIdentity)
        );
        assert_eq!(engine.state().current_cell, None);
        assert_eq!(engine.action_count(), 0);
    }
    let invalid = Config {
        issi: 1_000_001,
        mcc: 234,
        mnc: 5678,
        initial_la: 16384,
    };
    assert!(matches!(MmCore::new(invalid, &[]), Err(Error::InvalidIdentity)));
    assert_eq!(engine.configure(invalid), Err(Error::InvalidIdentity));
    activate(&mut engine);
    assert_eq!(engine.state().reg_state, RegState::Registering);
}

fn core(groups: &[u32]) -> MmCore {
    MmCore::new(
        Config {
            issi: 1_000_001,
            mcc: 234,
            mnc: 5678,
            initial_la: 100,
        },
        groups,
    )
    .unwrap()
}

fn bits(text: &str) -> PackedBits {
    let mut result = PackedBits::new();
    for bit in text.bytes() {
        result.push(1, u32::from(bit - b'0')).unwrap();
    }
    result
}

fn bit_string(bits: &PackedBits) -> String {
    (0..bits.len())
        .map(|pos| if bits.view().read(pos, 1).unwrap() == 0 { '0' } else { '1' })
        .collect()
}

fn drain(core: &mut MmCore) -> Vec<Action> {
    std::iter::from_fn(|| core.poll_action()).collect()
}

fn activate(core: &mut MmCore) {
    core.handle(Event::Activate {
        cell: CellId {
            mcc: 234,
            mnc: 5678,
            la: 100,
        },
        registration_required: true,
        system_wide_services: true,
        force_register: false,
    })
    .unwrap();
}

fn register(core: &mut MmCore) {
    activate(core);
    drain(core);
    core.handle(Event::Downlink(bits("01010110").view())).unwrap();
    drain(core);
}

fn tick(core: &mut MmCore, transfer: TransferState) {
    core.handle(Event::Tick {
        elapsed_slots: 1,
        detach_transfer: transfer,
    })
    .unwrap();
}

fn group_ack(attached: &[u32], detached: &[u32]) -> PackedBits {
    group_ack_metadata(attached, detached, 0, 0)
}

fn group_ack_metadata(attached: &[u32], detached: &[u32], class: u8, lifetime: u8) -> PackedBits {
    let mut payload = PackedBits::new();
    payload.push(6, (attached.len() + detached.len()) as u32).unwrap();
    for (groups, detachment) in [(attached, false), (detached, true)] {
        for &gssi in groups {
            payload.push(1, u32::from(detachment)).unwrap();
            if detachment {
                payload.push(2, 0).unwrap();
            } else {
                payload.push(2, u32::from(lifetime)).unwrap();
                payload.push(3, u32::from(class)).unwrap();
            }
            payload.push(2, 0).unwrap();
            payload.push(24, gssi).unwrap();
        }
    }
    let mut result = bits("1011001");
    result.push(1, 1).unwrap();
    result.push(4, 7).unwrap();
    result.push(11, u32::from(payload.len())).unwrap();
    result.append(payload.view()).unwrap();
    result.push(1, 0).unwrap();
    result
}

#[test]
fn acknowledged_metadata_survives_native_registration_and_group_actions_without_identity_leaks() {
    for class in 0..8 {
        for lifetime in 0..4 {
            let ack = group_ack_metadata(&[0xff_ffff], &[], class, lifetime);
            let mut location_groups = bits("001");
            location_groups.append(ack.view().window(7, ack.len() - 8).unwrap()).unwrap();
            location_groups.push(1, 0).unwrap();
            let mut accept = bits("01010111");
            accept.push(5, 0).unwrap();
            accept.push(1, 1).unwrap();
            accept.push(4, 5).unwrap();
            accept.push(11, u32::from(location_groups.len())).unwrap();
            accept.append(location_groups.view()).unwrap();
            accept.push(1, 0).unwrap();
            let mut engine = core(&[]);
            activate(&mut engine);
            drain(&mut engine);
            engine.handle(Event::Downlink(accept.view())).unwrap();
            let actions = drain(&mut engine);
            let attached = actions
                .iter()
                .find_map(|action| match action {
                    Action::RegistrationSuccess { attached } => Some(attached),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                attached.iter().collect::<Vec<_>>(),
                [GroupAttachment::new(0xff_ffff, class, lifetime).unwrap()]
            );
            assert_eq!(engine.state().attached_gssis.as_slice(), [0xff_ffff]);
            engine.handle(Event::Downlink(ack.view())).unwrap();
            let actions = drain(&mut engine);
            let attached = actions
                .iter()
                .find_map(|action| match action {
                    Action::GroupConfirm { attached, .. } => Some(attached),
                    _ => None,
                })
                .unwrap();
            assert_eq!(
                attached.iter().collect::<Vec<_>>(),
                [GroupAttachment::new(0xff_ffff, class, lifetime).unwrap()]
            );
            assert_eq!(engine.state().attached_gssis.as_slice(), [0xff_ffff]);
        }
    }
    for invalid in [
        GroupAttachment {
            gssi: 0x100_0000,
            class_of_usage: 0,
            lifetime: 0,
        },
        GroupAttachment {
            gssi: 1,
            class_of_usage: 8,
            lifetime: 0,
        },
        GroupAttachment {
            gssi: 1,
            class_of_usage: 0,
            lifetime: 4,
        },
    ] {
        assert!(GroupAttachments::from_slice(&[invalid]).is_err());
    }
}

#[test]
fn original_registration_group_and_detach_golden_vectors() {
    eprintln!(
        "MM footprint: core={} state={} action={}",
        core::mem::size_of::<MmCore>(),
        core::mem::size_of::<tetra_ms_core::mm::MmState>(),
        core::mem::size_of::<Action>(),
    );
    let mut engine = core(&[91, 220]);
    activate(&mut engine);
    let actions = drain(&mut engine);
    let Action::Send {
        sdu,
        priority,
        detach_receipt,
    } = &actions[0]
    else {
        panic!()
    };
    assert_eq!(bit_string(sdu), "0010011000");
    assert_eq!((*priority, *detach_receipt), (6, false));
    engine.handle(Event::Downlink(bits("01010110").view())).unwrap();
    let actions = drain(&mut engine);
    let Action::Send { sdu, priority, .. } = &actions[2] else {
        panic!()
    };
    assert_eq!(
        bit_string(sdu),
        "011100111000000010000100000100100000000000000000000010110110100000000000000000000110111000"
    );
    assert_eq!(*priority, 3);
    engine.handle(Event::Deregister).unwrap();
    let actions = drain(&mut engine);
    let Action::Send {
        sdu,
        priority,
        detach_receipt,
    } = &actions[0]
    else {
        panic!()
    };
    assert_eq!(bit_string(sdu), "00010");
    assert_eq!((*priority, *detach_receipt), (3, true));
}

#[test]
fn retry_boundaries_and_caps_match_recovered_slot_timing() {
    let mut engine = core(&[]);
    activate(&mut engine);
    drain(&mut engine);
    for attempt in 1..=MAX_REGISTRATION_ATTEMPTS {
        for _ in 0..T351_TIMEOUT_SLOTS {
            tick(&mut engine, TransferState::Pending);
            assert!(drain(&mut engine).is_empty());
        }
        assert_eq!(engine.state().attempts, attempt);
        tick(&mut engine, TransferState::Pending);
        let actions = drain(&mut engine);
        if attempt < MAX_REGISTRATION_ATTEMPTS {
            assert!(matches!(actions[0], Action::Send { .. }));
            assert_eq!(engine.state().attempts, attempt + 1);
        } else {
            assert!(actions.is_empty());
            assert_eq!(engine.state().reg_state, RegState::Idle);
        }
    }
}

#[test]
fn malformed_downlinks_and_bounded_group_errors_are_atomic() {
    let mut engine = core(&[]);
    activate(&mut engine);
    drain(&mut engine);
    let before = engine.state().clone();
    // Type-4 group-list length 5 cannot even contain its six-bit count.
    let mut malformed = bits("1011001");
    malformed.push(1, 1).unwrap();
    malformed.push(4, 7).unwrap();
    malformed.push(11, 5).unwrap();
    malformed.push(5, 0).unwrap();
    malformed.push(1, 0).unwrap();
    assert!(engine.handle(Event::Downlink(malformed.view())).is_err());
    assert_eq!(engine.state(), &before);
    assert!(drain(&mut engine).is_empty());

    register(&mut engine);
    let before = engine.state().clone();
    let request = GroupRequest {
        gssi: 1,
        operation: GroupOperation::Attach { class_of_usage: 4 },
    };
    let requests = [request; MAX_GROUPS + 1];
    assert_eq!(
        engine.handle(Event::Groups {
            handle: 1,
            detach_all: false,
            report_requested: false,
            requests: &requests
        }),
        Err(Error::GroupCapacity)
    );
    assert_eq!(engine.state(), &before);
    assert!(drain(&mut engine).is_empty());
    assert_eq!(engine.configure_groups(&(0..64).collect::<Vec<_>>()), Err(Error::GroupCapacity));
    assert_eq!(engine.state(), &before);
}

#[test]
fn output_backpressure_preserves_state_and_previous_actions() {
    let mut engine = core(&[]);
    activate(&mut engine);
    // Each event reserves room for its worst case before changing state.
    engine.handle(Event::LinkBreak).unwrap();
    let before = engine.state().clone();
    assert_eq!(engine.handle(Event::LinkReopen), Err(Error::ActionCapacity));
    assert_eq!(engine.state(), &before);
    assert_eq!(drain(&mut engine).len(), 3);
    engine.handle(Event::LinkReopen).unwrap();
}

#[test]
fn command_registration_retry_preserves_original_minimal_demand_shape() {
    let mut engine = core(&[91, 220]);
    engine.handle(Event::Downlink(bits("0110100").view())).unwrap();
    drain(&mut engine);
    // D-LOCATION-UPDATE-REJECT: demand updating, network failure, clear, no options.
    engine.handle(Event::Downlink(bits("01111100010100").view())).unwrap();
    assert!(drain(&mut engine).is_empty());
    tick(&mut engine, TransferState::Pending);
    let actions = drain(&mut engine);
    let Action::Send { sdu, priority, .. } = &actions[0] else {
        panic!()
    };
    // The historical resend intentionally omits the original class/MNI/groups.
    assert_eq!(bit_string(sdu), "0010110000");
    assert_eq!(*priority, 6);
    assert_eq!(engine.state().attempts, 2);
}

#[test]
fn detach_final_receipt_and_drain_fallback_report_once() {
    for (transfer, ticks, successful) in [
        (TransferState::Acknowledged, 1, true),
        (TransferState::Discarded, 1, false),
        (TransferState::Lost, 1, false),
        (TransferState::Transmitted, DETACH_DRAIN_SLOTS, true),
        (TransferState::Pending, DETACH_DRAIN_SLOTS, false),
    ] {
        let mut engine = core(&[]);
        register(&mut engine);
        engine.handle(Event::Deregister).unwrap();
        drain(&mut engine);
        for step in 0..ticks {
            tick(&mut engine, transfer);
            if step + 1 < ticks {
                assert!(drain(&mut engine).is_empty());
            }
        }
        assert_eq!(
            drain(&mut engine),
            vec![Action::DetachReport { successful }, Action::DetachComplete]
        );
        assert_eq!(engine.state().reg_state, RegState::Idle);
        tick(&mut engine, transfer);
        assert!(drain(&mut engine).is_empty());
    }
}

#[test]
fn group_timeout_keeps_confirmed_set_and_reports_empty_result() {
    let mut engine = core(&[]);
    register(&mut engine);
    let requests = [GroupRequest {
        gssi: 300,
        operation: GroupOperation::Attach { class_of_usage: 3 },
    }];
    engine
        .handle(Event::Groups {
            handle: 42,
            detach_all: true,
            report_requested: true,
            requests: &requests,
        })
        .unwrap();
    drain(&mut engine);
    for _ in 0..T353_TIMEOUT_SLOTS {
        tick(&mut engine, TransferState::Pending);
        assert!(drain(&mut engine).is_empty());
    }
    tick(&mut engine, TransferState::Pending);
    let actions = drain(&mut engine);
    let [Action::GroupConfirm { op, attached, detached }] = actions.as_slice() else {
        panic!()
    };
    assert_eq!(op.handle, 42);
    assert!(op.detach_all && op.report_requested);
    assert!(attached.is_empty() && detached.is_empty());
    assert!(engine.state().attached_gssis.is_empty());
}

#[test]
fn every_truncated_downlink_prefix_leaves_state_unchanged() {
    let examples = [bits("01010110"), bits("0110000"), bits("01110110011000"), bits("1011000")];
    for pdu in examples {
        for len in 0..pdu.len() {
            let mut engine = core(&[]);
            activate(&mut engine);
            drain(&mut engine);
            let before = engine.state().clone();
            let view = BitView::new(pdu.as_bytes(), len).unwrap();
            assert!(engine.handle(Event::Downlink(view)).is_err(), "prefix length {len}");
            assert_eq!(engine.state(), &before);
            assert!(drain(&mut engine).is_empty());
        }
    }
}

#[test]
fn malformed_group_body_is_validated_even_without_an_outstanding_operation() {
    let mut engine = core(&[]);
    let mut malformed = bits("1011001");
    malformed.push(1, 1).unwrap();
    malformed.push(4, 7).unwrap();
    malformed.push(11, 7).unwrap();
    malformed.push(6, 1).unwrap();
    malformed.push(1, 0).unwrap();
    malformed.push(1, 0).unwrap();
    let before = engine.state().clone();
    assert_eq!(
        engine.handle(Event::Downlink(malformed.view())),
        Err(Error::Bits(tetra_ms_types::bits::BitError::Truncated))
    );
    assert_eq!(engine.state(), &before);
    assert!(drain(&mut engine).is_empty());
}

#[test]
fn maximum_group_ack_borrows_a_non_aligned_window_without_retaining_input() {
    let mut engine = core(&[]);
    register(&mut engine);
    let groups: Vec<u32> = (1..=MAX_GROUPS as u32).rev().collect();
    let requests: Vec<GroupRequest> = groups
        .iter()
        .map(|&gssi| GroupRequest {
            gssi,
            operation: GroupOperation::Attach { class_of_usage: 4 },
        })
        .collect();
    engine
        .handle(Event::Groups {
            handle: 10,
            detach_all: true,
            report_requested: false,
            requests: &requests,
        })
        .unwrap();
    drain(&mut engine);
    let ack = group_ack(&groups, &[]);
    let mut input = PackedBits::new();
    input.push(3, 0b101).unwrap();
    input.append(ack.view()).unwrap();
    engine.handle(Event::Downlink(input.view().window(3, ack.len()).unwrap())).unwrap();
    input.clear();
    let actions = drain(&mut engine);
    let Action::Identities { attached, .. } = &actions[0] else {
        panic!()
    };
    assert_eq!(attached.as_slice(), &(1..=MAX_GROUPS as u32).collect::<Vec<_>>());
    let Action::GroupConfirm { attached, .. } = &actions[1] else {
        panic!()
    };
    assert_eq!(attached.iter().map(|group| group.gssi).collect::<Vec<_>>(), groups);
}

#[test]
fn group_confirm_preserves_wire_order_but_filter_is_sorted_and_unique() {
    let mut engine = core(&[]);
    register(&mut engine);
    let requests = [GroupRequest {
        gssi: 900,
        operation: GroupOperation::Attach { class_of_usage: 3 },
    }];
    engine
        .handle(Event::Groups {
            handle: 10,
            detach_all: false,
            report_requested: false,
            requests: &requests,
        })
        .unwrap();
    drain(&mut engine);
    engine.handle(Event::Downlink(group_ack(&[900, 300, 900], &[]).view())).unwrap();
    let actions = drain(&mut engine);
    let Action::GroupConfirm { attached, .. } = &actions[1] else {
        panic!()
    };
    assert_eq!(attached.iter().map(|group| group.gssi).collect::<Vec<_>>(), [900, 300, 900]);
    assert_eq!(engine.state().attached_gssis.as_slice(), [300, 900]);
}

#[test]
fn full_group_filter_amendment_checks_final_capacity_atomically() {
    let mut engine = core(&(0..63).collect::<Vec<_>>());
    register(&mut engine);
    engine.handle(Event::Downlink(bits("1011000").view())).unwrap();
    drain(&mut engine);
    let requests = [GroupRequest {
        gssi: 64,
        operation: GroupOperation::Attach { class_of_usage: 3 },
    }];
    engine
        .handle(Event::Groups {
            handle: 10,
            detach_all: false,
            report_requested: false,
            requests: &requests,
        })
        .unwrap();
    drain(&mut engine);
    let before = engine.state().clone();
    assert_eq!(
        engine.handle(Event::Downlink(group_ack(&[64], &[]).view())),
        Err(Error::GroupCapacity)
    );
    assert_eq!(engine.state(), &before);
    assert!(drain(&mut engine).is_empty());
    engine.handle(Event::Downlink(group_ack(&[64], &[0]).view())).unwrap();
    assert_eq!(engine.state().attached_gssis.as_slice().len(), MAX_GROUPS);
    assert!(!engine.state().attached_gssis.contains(&0));
    assert!(engine.state().attached_gssis.contains(&64));
}

#[test]
fn omitted_groups_in_success_and_partial_acknowledgements_are_reconciled() {
    let mut engine = core(&[]);
    register(&mut engine);
    let initial = [100, 200].map(|gssi| GroupRequest {
        gssi,
        operation: GroupOperation::Attach { class_of_usage: 4 },
    });
    engine
        .handle(Event::Groups {
            handle: 1,
            detach_all: false,
            report_requested: false,
            requests: &initial,
        })
        .unwrap();
    drain(&mut engine);
    engine.handle(Event::Downlink(bits("1011000").view())).unwrap();
    drain(&mut engine);
    assert_eq!(engine.state().attached_gssis.as_slice(), [100, 200]);
    let changes = [
        GroupRequest {
            gssi: 100,
            operation: GroupOperation::Detach { reason: 2 },
        },
        GroupRequest {
            gssi: 300,
            operation: GroupOperation::Attach { class_of_usage: 3 },
        },
        GroupRequest {
            gssi: 400,
            operation: GroupOperation::Attach { class_of_usage: 5 },
        },
    ];
    engine
        .handle(Event::Groups {
            handle: 2,
            detach_all: false,
            report_requested: false,
            requests: &changes,
        })
        .unwrap();
    drain(&mut engine);
    let mut ack = group_ack(&[], &[300]);
    ack.view_mut().write(4, 1, 1).unwrap();
    engine.handle(Event::Downlink(ack.view())).unwrap();
    assert_eq!(engine.state().attached_gssis.as_slice(), [200, 400]);
    let events = drain(&mut engine);
    let Action::GroupConfirm { attached, detached, .. } = &events[1] else {
        panic!()
    };
    assert_eq!(attached.iter().map(|g| (g.gssi, g.class_of_usage)).collect::<Vec<_>>(), [(400, 5)]);
    assert!(detached.as_slice().contains(&100));
    assert!(detached.as_slice().contains(&300));
}

#[test]
fn implicit_attachment_uses_requested_class_and_received_default_lifetime() {
    let mut engine = core(&[123]);
    activate(&mut engine);
    drain(&mut engine);
    let mut accept = bits("01010111");
    accept.push(5, 0).unwrap();
    accept.push(1, 1).unwrap();
    accept.push(4, 1).unwrap();
    accept.push(11, 2).unwrap();
    accept.push(2, 2).unwrap();
    accept.push(1, 0).unwrap();
    engine.handle(Event::Downlink(accept.view())).unwrap();
    drain(&mut engine);
    assert!(engine.state().attached_gssis.is_empty());
    engine.handle(Event::Downlink(bits("1011000").view())).unwrap();
    let events = drain(&mut engine);
    let Action::GroupConfirm { attached, .. } = &events[1] else {
        panic!()
    };
    let group = attached.iter().next().unwrap();
    assert_eq!(
        (group.gssi, group.class_of_usage, group.lifetime),
        (123, tetra_ms_core::mm::GROUP_CLASS_OF_USAGE, 2)
    );
}

#[test]
fn rejected_detachment_and_implicit_successful_detachment_keep_the_right_membership() {
    let mut engine = core(&[123]);
    register(&mut engine);
    engine.handle(Event::Downlink(bits("1011000").view())).unwrap();
    drain(&mut engine);
    let changes = [
        GroupRequest {
            gssi: 123,
            operation: GroupOperation::Detach { reason: 2 },
        },
        GroupRequest {
            gssi: 456,
            operation: GroupOperation::Attach { class_of_usage: 4 },
        },
    ];
    engine
        .handle(Event::Groups {
            handle: 1,
            detach_all: false,
            report_requested: false,
            requests: &changes,
        })
        .unwrap();
    drain(&mut engine);
    let mut rejected = group_ack(&[123], &[]);
    rejected.view_mut().write(4, 1, 1).unwrap();
    engine.handle(Event::Downlink(rejected.view())).unwrap();
    drain(&mut engine);
    assert_eq!(engine.state().attached_gssis.as_slice(), [123, 456]);
    engine
        .handle(Event::Groups {
            handle: 2,
            detach_all: false,
            report_requested: false,
            requests: &changes[..1],
        })
        .unwrap();
    drain(&mut engine);
    engine.handle(Event::Downlink(bits("1011000").view())).unwrap();
    assert_eq!(engine.state().attached_gssis.as_slice(), [456]);
    let actions = drain(&mut engine);
    let Action::GroupConfirm { detached, .. } = &actions[1] else {
        panic!()
    };
    assert_eq!(detached.as_slice(), [123]);
}

#[test]
fn rejection_without_required_group_details_is_atomic() {
    let mut engine = core(&[123]);
    register(&mut engine);
    let before = engine.state().clone();
    assert_eq!(engine.handle(Event::Downlink(bits("1011100").view())), Err(Error::InvalidPdu));
    assert_eq!(engine.state(), &before);
    assert!(drain(&mut engine).is_empty());
}

#[test]
fn batched_caller_time_matches_individual_slots_and_is_bounded() {
    let mut stepped = core(&[]);
    let mut batched = core(&[]);
    activate(&mut stepped);
    activate(&mut batched);
    drain(&mut stepped);
    drain(&mut batched);
    let elapsed = T351_TIMEOUT_SLOTS + 4;
    for _ in 0..elapsed {
        tick(&mut stepped, TransferState::Pending);
    }
    batched
        .handle(Event::Tick {
            elapsed_slots: elapsed,
            detach_transfer: TransferState::Pending,
        })
        .unwrap();
    assert_eq!(stepped.state(), batched.state());
    assert_eq!(drain(&mut stepped), drain(&mut batched));
    // Three queued retry transmissions do not fit behind these service actions.
    batched.handle(Event::LinkBreak).unwrap();
    batched.handle(Event::LinkReopen).unwrap();
    batched.handle(Event::LinkBreak).unwrap();
    let before = batched.state().clone();
    assert_eq!(
        batched.handle(Event::Tick {
            elapsed_slots: u32::MAX,
            detach_transfer: TransferState::Pending
        }),
        Err(Error::ActionCapacity)
    );
    assert_eq!(batched.state(), &before);
}

use tetra_ms_core::{
    admission::AdmissionMode,
    mm::{
        Action, Config, Error, Event, MmCore, RegState, RegistrationConfig, TransferState,
        authentication::{Context, Failure, Key, State, T354_SLOTS},
    },
    types::PackedBits,
};

fn key() -> Key {
    Key::new([
        0x77, 0xe7, 0x9f, 0xee, 0x7f, 0xc6, 0x54, 0xdc, 0x65, 0x44, 0x64, 0x4f, 0xdf, 0x47, 0x68, 0x15,
    ])
}
fn core() -> MmCore {
    MmCore::new(
        Config {
            issi: 1,
            mcc: 238,
            mnc: 6,
            initial_la: 9,
        },
        &[],
    )
    .unwrap()
}
fn demand() -> PackedBits {
    let mut bits = PackedBits::new();
    bits.push(6, 4).unwrap();
    for _ in 0..20 {
        bits.push(8, 0).unwrap();
    }
    bits.push(1, 0).unwrap();
    bits
}
fn response(valid: bool, mutual: bool) -> PackedBits {
    let mut bits = PackedBits::new();
    bits.push(6, 5).unwrap();
    for _ in 0..10 {
        bits.push(8, 0).unwrap();
    }
    bits.push(32, if valid { 0xfd12ea2e } else { 0 }).unwrap();
    bits.push(1, u32::from(mutual)).unwrap();
    if mutual {
        for _ in 0..10 {
            bits.push(8, 0).unwrap();
        }
    }
    bits.push(1, 0).unwrap();
    bits
}
fn result(mutual: bool) -> PackedBits {
    let mut bits = PackedBits::new();
    bits.push(6, 6).unwrap();
    bits.push(1, 1).unwrap();
    bits.push(1, u32::from(mutual)).unwrap();
    if mutual {
        bits.push(32, 0xfd12ea2e).unwrap();
    }
    bits.push(1, 0).unwrap();
    bits
}
fn accept(result: Option<bool>) -> PackedBits {
    let mut bits = PackedBits::new();
    bits.push(4, 5).unwrap();
    bits.push(3, 0).unwrap();
    bits.push(1, u32::from(result.is_some())).unwrap();
    if let Some(accepted) = result {
        for _ in 0..5 {
            bits.push(1, 0).unwrap();
        }
        bits.push(1, 1).unwrap();
        bits.push(4, 10).unwrap();
        bits.push(11, 3).unwrap();
        bits.push(1, u32::from(accepted)).unwrap();
        bits.push(2, 0).unwrap();
        bits.push(1, 0).unwrap();
    }
    bits
}
fn handle(core: &mut MmCore, state: &mut State, key: &Key, network: bool, event: Event<'_>) -> Result<(), Error> {
    core.handle_with_authentication(
        event,
        &RegistrationConfig::DEFAULT,
        state,
        Some(Context {
            key,
            nonce: [0; 10],
            authenticate_network: network,
        }),
    )
}
fn sends(core: &mut MmCore) -> Vec<PackedBits> {
    let mut result = Vec::new();
    while let Some(action) = core.poll_action() {
        if let Action::Send { sdu, .. } = action {
            result.push(sdu);
        }
    }
    result
}

#[test]
fn swmi_mutual_authentication_is_confirmed_before_registration() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
    let initial = sends(&mut core);
    assert_eq!(initial.len(), 2);
    assert_eq!(initial[1].len(), 87);
    assert!(matches!(
        handle(&mut core, &mut state, &key, true, Event::Downlink(accept(None).view())),
        Err(Error::AuthenticationPending)
    ));
    handle(&mut core, &mut state, &key, true, Event::Downlink(demand().view())).unwrap();
    let sent = sends(&mut core).remove(0);
    assert_eq!(sent.len(), 120);
    assert_eq!(sent.view().read(6, 32).unwrap(), 0xfd12ea2e);
    assert_eq!(sent.view().read(38, 1).unwrap(), 1);
    handle(&mut core, &mut state, &key, true, Event::Downlink(demand().view())).unwrap();
    assert_eq!(
        sends(&mut core).remove(0),
        sent,
        "duplicate demands reuse the pending counterchallenge"
    );
    handle(&mut core, &mut state, &key, true, Event::Downlink(result(true).view())).unwrap();
    assert_eq!(sends(&mut core).remove(0).view().read(6, 1).unwrap(), 1);
    assert!(state.status().network_authenticated && state.status().ms_authenticated && state.status().pending);
    assert_eq!(core.state().reg_state, RegState::Registering);
    handle(&mut core, &mut state, &key, true, Event::Downlink(accept(None).view())).unwrap();
    assert_eq!(core.state().reg_state, RegState::Registered);
    assert!(!state.status().pending);
}

#[test]
fn ms_initiated_authentication_checks_swmi_response_and_mutual_result() {
    for mutual in [false, true] {
        let (mut core, mut state, key) = (core(), State::new(), key());
        handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
        sends(&mut core);
        handle(&mut core, &mut state, &key, true, Event::Downlink(response(true, mutual).view())).unwrap();
        let sent = sends(&mut core).remove(0);
        assert_eq!(sent.view().read(6, 1).unwrap(), 1);
        assert_eq!(sent.view().read(7, 1).unwrap(), u32::from(mutual));
        if mutual {
            assert_eq!(sent.view().read(8, 32).unwrap(), 0xfd12ea2e);
            handle(&mut core, &mut state, &key, true, Event::Downlink(result(false).view())).unwrap();
        }
        handle(&mut core, &mut state, &key, true, Event::Downlink(accept(None).view())).unwrap();
        assert!(state.status().network_authenticated);
        assert_eq!(state.status().ms_authenticated, mutual);
        assert_eq!(core.state().reg_state, RegState::Registered);
    }
}

#[test]
fn missing_mutual_proof_is_not_an_authentication_success() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
    sends(&mut core);
    handle(&mut core, &mut state, &key, true, Event::Downlink(demand().view())).unwrap();
    sends(&mut core);
    handle(&mut core, &mut state, &key, true, Event::Downlink(result(false).view())).unwrap();
    assert_eq!(state.status().failure, Some(Failure::MutualUnavailable));
    assert_eq!(core.state().reg_state, RegState::Idle);
    assert!(!state.status().network_authenticated);
    assert!(!state.status().ms_authenticated);
}

#[test]
fn changing_cells_replaces_the_challenge_instead_of_accepting_an_old_response() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    let context = Context {
        key: &key,
        nonce: [0; 10],
        authenticate_network: true,
    };
    let activate = |la| Event::Activate {
        cell: tetra_ms_core::mm::CellId { mcc: 238, mnc: 6, la },
        registration_required: true,
        system_wide_services: true,
        force_register: false,
    };
    core.handle_with_authentication(activate(9), &Default::default(), &mut state, Some(context))
        .unwrap();
    sends(&mut core);
    core.handle_with_authentication(
        activate(10),
        &Default::default(),
        &mut state,
        Some(Context { nonce: [1; 10], ..context }),
    )
    .unwrap();
    let sent = sends(&mut core);
    assert_eq!(sent.len(), 2);
    for byte in 0..10 {
        assert_eq!(sent[1].view().read(6 + byte * 8, 8).unwrap(), 1);
    }
    handle(&mut core, &mut state, &key, true, Event::Downlink(response(true, false).view())).unwrap();
    assert_eq!(state.status().failure, Some(Failure::InvalidResponse));
    assert!(!state.status().network_authenticated);
}

#[test]
fn truncated_authentication_pdus_do_not_change_procedure_state() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
    sends(&mut core);
    let before = core.state().clone();
    let status = state.status();
    let pdu = demand();
    for length in [4, 6, 80, 86, 166] {
        assert!(
            handle(
                &mut core,
                &mut state,
                &key,
                true,
                Event::Downlink(pdu.view().window(0, length).unwrap())
            )
            .is_err()
        );
        assert_eq!(core.state(), &before);
        assert_eq!(state.status(), status);
        assert!(sends(&mut core).is_empty());
    }
}

#[test]
fn invalid_network_response_fails_closed_and_late_results_cannot_register() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
    sends(&mut core);
    handle(&mut core, &mut state, &key, true, Event::Downlink(response(false, false).view())).unwrap();
    assert_eq!(sends(&mut core).remove(0).view().read(6, 1).unwrap(), 0);
    assert_eq!(state.status().failure, Some(Failure::InvalidResponse));
    assert_eq!(core.state().system_rejection_count, 1);
    assert_eq!(core.state().reg_state, RegState::Idle);
    handle(&mut core, &mut state, &key, true, Event::Downlink(result(true).view())).unwrap();
    assert!(matches!(
        handle(&mut core, &mut state, &key, true, Event::Downlink(accept(None).view())),
        Err(Error::AuthenticationPending)
    ));
    assert!(!state.status().network_authenticated);
}

#[test]
fn t354_replaces_t351_and_expires_without_retrying_or_replaying() {
    let (mut core, mut state, key) = (core(), State::new(), key());
    handle(&mut core, &mut state, &key, true, Event::Register).unwrap();
    sends(&mut core);
    let t351 = core.state().t351_countdown;
    handle(
        &mut core,
        &mut state,
        &key,
        true,
        Event::Tick {
            elapsed_slots: T354_SLOTS - 1,
            detach_transfer: TransferState::Pending,
        },
    )
    .unwrap();
    assert_eq!(core.state().attempts, 1);
    assert_eq!(core.state().t351_countdown, t351);
    assert!(state.status().pending);
    assert!(sends(&mut core).is_empty());
    handle(
        &mut core,
        &mut state,
        &key,
        true,
        Event::Tick {
            elapsed_slots: 1,
            detach_transfer: TransferState::Pending,
        },
    )
    .unwrap();
    assert_eq!(state.status().failure, Some(Failure::Timeout));
    assert_eq!(core.state().reg_state, RegState::Idle);
    handle(&mut core, &mut state, &key, true, Event::Downlink(response(true, false).view())).unwrap();
    assert!(!state.status().network_authenticated);
}

#[test]
fn piggybacked_rejection_cannot_be_promoted_to_location_accept() {
    for accepted in [false, true] {
        let (mut core, mut state, key) = (core(), State::new(), key());
        handle(&mut core, &mut state, &key, false, Event::Register).unwrap();
        sends(&mut core);
        handle(&mut core, &mut state, &key, false, Event::Downlink(demand().view())).unwrap();
        sends(&mut core);
        handle(&mut core, &mut state, &key, false, Event::Downlink(accept(Some(accepted)).view())).unwrap();
        assert_eq!(core.state().reg_state, if accepted { RegState::Registered } else { RegState::Idle });
        assert_eq!(state.status().ms_authenticated, accepted);
        assert!(!state.status().network_authenticated);
    }
}

#[test]
fn unconfigured_and_receive_only_profiles_never_fake_authentication() {
    let mut core = core();
    core.handle(Event::Downlink(demand().view())).unwrap();
    let rejection = sends(&mut core).remove(0);
    assert_eq!(rejection.len(), 9);
    assert_eq!(rejection.view().read(4, 2).unwrap(), 3);
    assert_eq!(core.state().reg_state, RegState::Idle);
    core.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    let (mut state, key) = (State::new(), key());
    assert!(matches!(
        handle(&mut core, &mut state, &key, true, Event::Downlink(demand().view())),
        Err(Error::ReceiveOnly)
    ));
    assert!(sends(&mut core).is_empty());
    assert!(!state.status().pending);
}

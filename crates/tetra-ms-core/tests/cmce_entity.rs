use tetra_ms_core::cmce::*;
use tetra_ms_types::{BitView, PackedBits, SsiType, TdmaTime, TetraAddress};

fn route(ssi: u32) -> CallRoute {
    CallRoute {
        main_address: TetraAddress::new(ssi, SsiType::Gssi),
        handle: 1,
        endpoint_id: 2,
        link_id: 0,
    }
}

fn group_origination() -> CmceEvent<'static> {
    CmceEvent::Originate {
        called: TetraAddress::new(201, SsiType::Gssi),
        basic: DEFAULT_BASIC,
        duplex: false,
        request_tx: true,
        hook: false,
        external: None,
    }
}

fn begin_origination<const C: usize, const O: usize, const A: usize>(core: &mut CmceEngine<C, O, A>, now: TdmaTime) -> OriginationTransfer {
    core.push_event(now, CmceEvent::Identity(Some(123))).unwrap();
    core.push_event(now, group_origination()).unwrap();
    drain(core);
    core.origination_transfer().unwrap()
}

fn proceeding_pdu(id: u16) -> PackedBits {
    let mut pdu = PackedBits::new();
    for (width, value) in [(5, 1), (14, u32::from(id)), (3, 3), (1, 0), (1, 0), (1, 0)] {
        push(&mut pdu, width, value);
    }
    pdu
}

#[test]
fn alert_assigns_the_pending_call_and_late_connect_cannot_revive_disconnection() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    begin_origination(&mut core, now);
    let mut alert = PackedBits::new();
    for (width, value) in [(5, 0), (14, 7), (3, 3), (1, 0), (1, 0), (1, 0), (1, 0)] {
        push(&mut alert, width, value);
    }
    receive(&mut core, &alert, 123).unwrap();
    assert!(core.pending_originations.is_empty());
    assert_eq!(core.calls.get(&7).unwrap().kind, MsCallKind::Group);
    assert!(core.calls.get(&7).unwrap().timers.setup_phase_deadline.is_some());
    drain(&mut core);
    core.push_event(now, CmceEvent::Disconnect { id: 7, cause: 1 }).unwrap();
    drain(&mut core);
    let mut connect = PackedBits::new();
    for (width, value) in [(5, 2), (14, 7), (4, 1), (1, 0), (1, 0), (2, 0), (1, 0), (1, 0), (1, 0)] {
        push(&mut connect, width, value);
    }
    assert_eq!(receive(&mut core, &connect, 123), Err(CmceError::NotAllowed));
    assert_eq!(core.calls.get(&7).unwrap().state, MsCcState::Disconnect);
    assert!(drain(&mut core).is_empty());
}

#[test]
fn unidentified_setup_is_single_and_clears_on_lower_layer_failure() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    let first = begin_origination(&mut core, now);
    assert_eq!(core.push_event(now, group_origination()), Err(CmceError::NotAllowed));
    assert_eq!(core.pending_originations.len(), 1);
    core.push_event(
        now,
        CmceEvent::OriginationFailed {
            transfer: first,
            cause: 15,
        },
    )
    .unwrap();
    assert!(core.pending_originations.is_empty());
    assert!(
        matches!(drain(&mut core).as_slice(), [CmceAction::Notify(notice)] if notice.id == 0 && notice.kind == NoticeKind::ReleaseIndication && notice.fields.cause == 15)
    );
    let second = begin_origination(&mut core, now);
    assert_ne!(first.token, second.token);
    core.push_event(
        now,
        CmceEvent::OriginationFailed {
            transfer: first,
            cause: 15,
        },
    )
    .unwrap();
    assert_eq!(core.origination_transfer(), Some(second));
    assert!(drain(&mut core).is_empty());
}

#[test]
fn t303_disconnects_with_dummy_id_then_t308_retires_without_retry() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    begin_origination(&mut core, now);
    core.push_event(now.add_timeslots(4235), CmceEvent::Tick).unwrap();
    assert!(drain(&mut core).is_empty());
    core.push_event(now.add_timeslots(4236), CmceEvent::Tick).unwrap();
    let actions = drain(&mut core);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(notice) if notice.id == 0 && notice.fields.cause == 13))
    );
    assert!(actions.iter().any(
        |action| matches!(action, CmceAction::Uplink { sdu, .. } if sdu.view().read(0, 5) == Ok(4) && sdu.view().read(5, 14) == Ok(0))
    ));
    assert!(!actions.iter().any(|action| matches!(action, CmceAction::Configure { .. })));
    assert!(core.origination_transfer().unwrap().disconnect);
    assert_eq!(receive(&mut core, &proceeding_pdu(7), 123), Err(CmceError::UnknownCall));
    core.push_event(now.add_timeslots(4236 + 704), CmceEvent::Tick).unwrap();
    assert!(drain(&mut core).is_empty());
    core.push_event(now.add_timeslots(4236 + 705), CmceEvent::Tick).unwrap();
    assert!(core.pending_originations.is_empty());
    assert!(
        matches!(drain(&mut core).as_slice(), [CmceAction::Notify(notice)] if notice.id == 0 && notice.kind == NoticeKind::ReleaseConfirm)
    );
    assert_eq!(receive(&mut core, &proceeding_pdu(7), 123), Err(CmceError::UnknownCall));
    assert!(core.calls.is_empty());
    core.push_event(now.add_timeslots(10000), CmceEvent::Tick).unwrap();
    assert!(drain(&mut core).is_empty());
    core.push_event(now.add_timeslots(10000), group_origination()).unwrap();
}

#[test]
fn dummy_release_and_user_disconnect_finish_the_correct_pending_setup() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    begin_origination(&mut core, now);
    core.push_event(now, CmceEvent::Disconnect { id: 0, cause: 1 }).unwrap();
    assert!(core.origination_transfer().unwrap().disconnect);
    assert!(
        !drain(&mut core)
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(notice) if notice.kind == NoticeKind::ReleaseIndication))
    );
    let mut release = PackedBits::new();
    for (width, value) in [(5, 6), (14, 0), (5, 1), (1, 0)] {
        push(&mut release, width, value);
    }
    receive(&mut core, &release, 123).unwrap();
    assert!(core.pending_originations.is_empty());
    assert!(matches!(drain(&mut core).as_slice(), [CmceAction::Notify(notice)] if notice.kind == NoticeKind::ReleaseConfirm));
    begin_origination(&mut core, now);
    receive(&mut core, &release, 123).unwrap();
    assert!(matches!(drain(&mut core).as_slice(), [CmceAction::Notify(notice)] if notice.kind == NoticeKind::ReleaseIndication));
}

#[test]
fn break_reopen_and_controller_abandon_retire_unidentified_setup_without_rf() {
    for event in [CmceEvent::Break, CmceEvent::Reopen] {
        let mut core = CmceCore::new();
        let now = TdmaTime::default();
        begin_origination(&mut core, now);
        core.push_event(now, event).unwrap();
        assert!(core.pending_originations.is_empty());
        assert!(
            matches!(drain(&mut core).as_slice(), [CmceAction::Notify(notice)] if notice.id == 0 && notice.kind == NoticeKind::ReleaseIndication)
        );
    }
    let mut core = CmceCore::new();
    begin_origination(&mut core, TdmaTime::default());
    core.abandon_origination().unwrap();
    assert!(core.pending_originations.is_empty());
}

#[test]
fn setup_timeout_is_atomic_under_backpressure_and_wraps_with_tdma_clock() {
    use tetra_ms_core::profile::HandsetCmce;
    let mut core = HandsetCmce::new();
    let now = TdmaTime::default().add_timeslots(-100);
    core.push_event(now, CmceEvent::Identity(Some(123))).unwrap();
    core.push_event(now, group_origination()).unwrap();
    let transfer = core.origination_transfer();
    assert_eq!(
        core.push_event(now.add_timeslots(4236), CmceEvent::Tick),
        Err(CmceError::OutputFull)
    );
    assert_eq!(core.origination_transfer(), transfer);
    assert_eq!(core.dltime, now);
    drain(&mut core);
    core.push_event(now.add_timeslots(4236), CmceEvent::Tick).unwrap();
    assert!(core.origination_transfer().unwrap().disconnect);
}

#[test]
fn receive_only_retains_call_display_without_floor_speech_or_connect_ack() {
    use tetra_ms_core::admission::AdmissionMode;
    let mut core = CmceCore::new();
    core.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    core.push_event(TdmaTime::default(), CmceEvent::Identity(Some(123))).unwrap();
    receive(&mut core, &setup(7, 0, true, 1, Some(456)), 123).unwrap();
    assert!(drain(&mut core).iter().any(|action| matches!(action, CmceAction::Notify(_))));
    assert_eq!(
        core.push_event(TdmaTime::default(), CmceEvent::Demand { id: 7, priority: 2 }),
        Err(CmceError::ReceiveOnly)
    );
    receive(&mut core, &floor(7, 0, Some(123)), 123).unwrap();
    let actions = drain(&mut core);
    assert!(!actions.iter().any(|action| matches!(
        action,
        CmceAction::Uplink { .. }
            | CmceAction::Configure {
                state: MsUPlaneState { tx_grant: true, .. },
                ..
            }
    )));
    assert_eq!(core.transmit_target(), None);
    assert_eq!(core.transmitted(7), Err(CmceError::ReceiveOnly));
    core.reset();
    assert_eq!(core.admission_mode(), AdmissionMode::ReceiveOnly);
}
fn drain<const C: usize, const O: usize, const A: usize>(core: &mut CmceEngine<C, O, A>) -> Vec<CmceAction> {
    let mut actions = Vec::new();
    while let Some(action) = core.pop_action() {
        actions.push(action);
    }
    actions
}
fn push(bits: &mut PackedBits, width: u8, value: u32) {
    bits.push(width, value).unwrap();
}
fn setup(id: u16, communication: u32, hook: bool, grant: u32, caller: Option<u32>) -> PackedBits {
    let mut bits = PackedBits::new();
    for (width, value) in [
        (5, 7),
        (14, u32::from(id)),
        (4, 1),
        (1, u32::from(hook)),
        (1, 0),
        (3, 0),
        (1, 0),
        (2, communication),
        (2, 0),
        (2, grant),
        (1, 0),
        (4, 0),
        (1, u32::from(caller.is_some())),
    ] {
        push(&mut bits, width, value);
    }
    if let Some(caller) = caller {
        push(&mut bits, 1, 0); // notification absent
        push(&mut bits, 1, 0); // temporary address absent
        push(&mut bits, 1, 1);
        push(&mut bits, 2, 1);
        push(&mut bits, 24, caller);
        push(&mut bits, 1, 0);
    }
    bits
}
fn receive<const C: usize, const O: usize, const A: usize>(
    core: &mut CmceEngine<C, O, A>,
    bits: &PackedBits,
    address: u32,
) -> Result<(), CmceError> {
    core.push_event(
        TdmaTime::default(),
        CmceEvent::Downlink {
            sdu: bits.view(),
            route: route(address),
        },
    )
}
fn floor(id: u16, kind: u32, speaker: Option<u32>) -> PackedBits {
    let mut bits = PackedBits::new();
    for (width, value) in [
        (5, 11),
        (14, u32::from(id)),
        (2, kind),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, u32::from(speaker.is_some())),
    ] {
        push(&mut bits, width, value);
    }
    if let Some(speaker) = speaker {
        push(&mut bits, 1, 0);
        push(&mut bits, 1, 1);
        push(&mut bits, 2, 1);
        push(&mut bits, 24, speaker);
        push(&mut bits, 1, 0);
    }
    bits
}

#[test]
fn private_answer_hook_sequence_and_connect_ack_are_entity_owned() {
    let mut core = CmceCore::new();
    receive(&mut core, &setup(7, 0, true, 1, Some(456)), 123).unwrap();
    assert_eq!(core.calls.get(&7).unwrap().state, MsCcState::MtCallSetup);
    drain(&mut core);
    core.calls.get_mut(&7).unwrap().timers.setup_timeout = Some(3);
    core.push_event(
        TdmaTime::default(),
        CmceEvent::Answer {
            id: 7,
            basic: None,
            duplex: true,
            complete: false,
        },
    )
    .unwrap();
    let actions = drain(&mut core);
    assert!(matches!(&actions[0], CmceAction::Uplink { sdu, .. } if sdu.view().read(0,5) == Ok(0)));
    assert!(core.calls.get(&7).unwrap().timers.setup_phase_deadline.is_none());
    core.push_event(
        TdmaTime::default(),
        CmceEvent::Answer {
            id: 7,
            basic: None,
            duplex: true,
            complete: true,
        },
    )
    .unwrap();
    assert!(core.calls.get(&7).unwrap().timers.setup_phase_deadline.is_some());
    drain(&mut core);
    let mut ack = PackedBits::new();
    for (width, value) in [(5, 3), (14, 7), (4, 1), (2, 0), (1, 0), (1, 0)] {
        push(&mut ack, width, value);
    }
    receive(&mut core, &ack, 123).unwrap();
    let call = core.calls.get(&7).unwrap();
    assert_eq!(call.state, MsCcState::CallActive);
    assert!(call.timers.setup_phase_deadline.is_none());
    assert_eq!(call.tx_grant_state, MsTxGrantState::GrantedSelf);
}

#[test]
fn late_entry_repeats_do_not_recreate_or_revoke_the_local_floor() {
    let mut core = CmceCore::new();
    core.push_event(TdmaTime::default(), CmceEvent::Identity(Some(123))).unwrap();
    receive(&mut core, &setup(7, 1, false, 0, Some(456)), 91).unwrap();
    let actions = drain(&mut core);
    assert_eq!(
        actions
            .iter()
            .filter(|a| matches!(a,CmceAction::Notify(n) if n.kind==NoticeKind::Setup))
            .count(),
        1
    );
    assert_eq!(core.calls.get(&7).unwrap().tx_grant_state, MsTxGrantState::GrantedOther);
    receive(&mut core, &setup(7, 1, false, 0, Some(456)), 91).unwrap();
    assert!(!drain(&mut core).iter().any(|a| matches!(a, CmceAction::Notify(_))));
    core.push_event(TdmaTime::default(), CmceEvent::Demand { id: 7, priority: 1 })
        .unwrap();
    drain(&mut core);
    receive(&mut core, &floor(7, 0, Some(123)), 123).unwrap();
    assert!(
        drain(&mut core)
            .iter()
            .any(|a| matches!(a,CmceAction::Notify(n) if n.kind==NoticeKind::TxConfirm))
    );
    receive(&mut core, &setup(7, 1, false, 3, Some(456)), 91).unwrap();
    assert!(drain(&mut core).is_empty());
    assert_eq!(core.calls.get(&7).unwrap().tx_grant_state, MsTxGrantState::GrantedSelf);
    receive(&mut core, &setup(7, 1, false, 3, Some(123)), 91).unwrap();
    assert!(drain(&mut core).is_empty());
    assert_eq!(core.calls.len(), 1);
}

#[test]
fn private_call_arbitration_and_marker_demultiplexing_are_portable() {
    let mut core = CmceCore::new();
    receive(&mut core, &setup(1, 0, false, 1, Some(456)), 123).unwrap();
    drain(&mut core);
    core.configure(
        1,
        MsUPlaneState {
            switch_u_plane: true,
            tx_grant: false,
            simplex_duplex: true,
        },
    )
    .unwrap();
    drain(&mut core);
    receive(&mut core, &setup(2, 1, false, 0, Some(456)), 91).unwrap();
    assert!(core.calls.get(&2).unwrap().last_uplane.is_none());
    assert_eq!(core.receive_traffic(Some(91)).unwrap().id, 1); // historical sole-call fallback
    drain(&mut core);
    core.calls.remove(&1);
    receive(&mut core, &setup(2, 1, false, 0, Some(456)), 91).unwrap();
    assert_eq!(core.receive_traffic(Some(91)).unwrap().id, 2);
    drain(&mut core);
    receive(&mut core, &setup(3, 1, false, 0, Some(789)), 92).unwrap();
    drain(&mut core);
    assert_eq!(core.receive_traffic(Some(92)).unwrap().id, 3);
    assert!(core.receive_traffic(None).is_none());
    assert!(core.receive_traffic(Some(999)).is_none());
}

#[test]
fn interleaved_connect_does_not_consume_another_originations_service() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    core.push_event(now, CmceEvent::Identity(Some(123))).unwrap();
    let proceeding = |id| {
        let mut pdu = PackedBits::new();
        for (w, v) in [(5, 1), (14, id), (3, 3), (1, 0), (1, 0), (1, 0)] {
            push(&mut pdu, w, v);
        }
        pdu
    };
    for (ssi, communication, duplex) in [(202, 1, false), (101, 0, true)] {
        core.push_event(
            now,
            CmceEvent::Originate {
                called: route(ssi).main_address,
                basic: BasicService {
                    communication,
                    ..DEFAULT_BASIC
                },
                duplex,
                request_tx: true,
                hook: false,
                external: None,
            },
        )
        .unwrap();
        drain(&mut core);
        if ssi == 202 {
            receive(&mut core, &proceeding(2), 123).unwrap();
            drain(&mut core);
        }
    }
    let mut connect = PackedBits::new();
    for (w, v) in [(5, 2), (14, 2), (4, 1), (1, 0), (1, 0), (2, 1), (1, 0), (1, 0), (1, 0)] {
        push(&mut connect, w, v);
    }
    receive(&mut core, &connect, 123).unwrap();
    assert_eq!(core.pending_originations.len(), 1);
    assert_eq!(core.calls.get(&2).unwrap().kind, MsCallKind::Group);
    drain(&mut core);
    receive(&mut core, &proceeding(1), 123).unwrap();
    assert!(core.pending_originations.is_empty());
    let a = core.calls.get(&1).unwrap();
    assert_eq!(a.kind, MsCallKind::Individual);
    assert!(a.simplex_duplex_selection);
    assert_eq!(a.basic_service.communication, 0);
    assert_eq!(core.calls.get(&2).unwrap().basic_service.communication, 1);
}

#[test]
fn expired_timer_disconnect_is_one_shot_until_release() {
    let mut core = CmceCore::new();
    receive(&mut core, &setup(7, 1, false, 0, Some(456)), 91).unwrap();
    drain(&mut core);
    let deadline = core.calls.get(&7).unwrap().timers.call_deadline.unwrap();
    core.calls.get_mut(&7).unwrap().timers.setup_phase_deadline = Some(deadline);
    let mut uplinks = 0;
    for tick in 0..100 {
        core.push_event(deadline.add_timeslots(tick), CmceEvent::Tick).unwrap();
        uplinks += drain(&mut core)
            .iter()
            .filter(|action| matches!(action, CmceAction::Uplink { .. }))
            .count();
    }
    assert_eq!(uplinks, 1);
    let call = core.calls.get(&7).unwrap();
    assert_eq!(call.state, MsCcState::Disconnect);
    assert!(call.timers.call_deadline.is_none());
    let clearing_deadline = call.timers.setup_phase_deadline.unwrap();
    core.push_event(clearing_deadline, CmceEvent::Tick).unwrap();
    assert!(core.calls.get(&7).is_none());
    assert!(
        drain(&mut core)
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(n) if n.kind == NoticeKind::ReleaseConfirm))
    );
}

#[test]
fn assigned_disconnect_times_out_and_preserves_another_active_call() {
    let mut core = CmceCore::new();
    for (id, group) in [(7, 91), (8, 92)] {
        receive(&mut core, &setup(id, 1, false, 1, Some(456)), group).unwrap();
        drain(&mut core);
    }
    let now = TdmaTime::default();
    core.push_event(now, CmceEvent::Disconnect { id: 7, cause: 1 }).unwrap();
    let actions = drain(&mut core);
    let transfer = actions
        .iter()
        .find_map(|action| {
            if let CmceAction::TrackOriginationTransfer(transfer) = action {
                Some(*transfer)
            } else {
                None
            }
        })
        .unwrap();
    assert!(core.transfer_is_current(transfer));
    assert_eq!(
        core.push_event(now, CmceEvent::Disconnect { id: 7, cause: 1 }),
        Err(CmceError::NotAllowed)
    );
    core.push_event(now.add_timeslots(704), CmceEvent::Tick).unwrap();
    assert!(drain(&mut core).is_empty());
    core.push_event(now.add_timeslots(705), CmceEvent::Tick).unwrap();
    let actions = drain(&mut core);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(n) if n.id == 7 && n.kind == NoticeKind::ReleaseConfirm))
    );
    assert!(actions.iter().any(|action| matches!(
        action,
        CmceAction::Call {
            id: 7,
            change: CallChange::Removed,
            ..
        }
    )));
    assert!(!actions.iter().any(|action| matches!(action, CmceAction::Uplink { .. })));
    assert!(!core.transfer_is_current(transfer));
    assert_eq!(core.calls.get(&8).unwrap().state, MsCcState::CallActive);
    core.push_event(now.add_timeslots(706), CmceEvent::Tick).unwrap();
    assert!(drain(&mut core).is_empty());
}

#[test]
fn assigned_failure_tokens_cannot_clear_a_new_call_reusing_the_identifier() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    let mut prior = None;
    for _ in 0..2 {
        receive(&mut core, &setup(7, 1, false, 1, Some(456)), 91).unwrap();
        drain(&mut core);
        core.push_event(now, CmceEvent::Disconnect { id: 7, cause: 1 }).unwrap();
        let transfer = drain(&mut core)
            .iter()
            .find_map(|action| {
                if let CmceAction::TrackOriginationTransfer(transfer) = action {
                    Some(*transfer)
                } else {
                    None
                }
            })
            .unwrap();
        if let Some(old) = prior {
            core.push_event(now, CmceEvent::OriginationFailed { transfer: old, cause: 15 })
                .unwrap();
            assert!(core.transfer_is_current(transfer));
            assert!(drain(&mut core).is_empty());
        }
        core.push_event(now, CmceEvent::OriginationFailed { transfer, cause: 15 }).unwrap();
        assert!(core.calls.is_empty());
        assert!(
            drain(&mut core)
                .iter()
                .any(|action| matches!(action, CmceAction::Notify(n) if n.kind == NoticeKind::ReleaseConfirm && n.fields.cause == 15))
        );
        prior = Some(transfer);
    }
}

#[test]
fn network_disconnect_finishes_immediately_and_group_leave_sends_no_disconnect() {
    let mut core = CmceCore::new();
    receive(&mut core, &setup(7, 0, true, 1, Some(456)), 123).unwrap();
    drain(&mut core);
    let mut disconnect = PackedBits::new();
    for (width, value) in [(5, 4), (14, 7), (5, 20), (1, 0)] {
        push(&mut disconnect, width, value);
    }
    receive(&mut core, &disconnect, 123).unwrap();
    let actions = drain(&mut core);
    assert!(core.calls.is_empty());
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, CmceAction::Uplink { sdu, .. } if sdu.view().read(0, 5) == Ok(6)))
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(n) if n.kind == NoticeKind::ReleaseIndication && n.fields.cause == 20))
    );
    receive(&mut core, &setup(8, 1, false, 1, Some(456)), 91).unwrap();
    drain(&mut core);
    core.push_event(TdmaTime::default(), CmceEvent::Release { id: 8, cause: 1 })
        .unwrap();
    let actions = drain(&mut core);
    assert!(core.calls.is_empty());
    assert!(!actions.iter().any(|action| matches!(action, CmceAction::Uplink { .. })));
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, CmceAction::Notify(n) if n.id == 8 && n.kind == NoticeKind::ReleaseConfirm))
    );
}

#[test]
fn no_grant_and_queued_grant_revoke_previous_transmit_configuration() {
    for grant in [1, 2] {
        let mut core = CmceCore::new();
        receive(&mut core, &setup(7, 1, false, 0, None), 91).unwrap();
        drain(&mut core);
        receive(&mut core, &floor(7, grant, None), 91).unwrap();
        assert!(!core.calls.get(&7).unwrap().accepts_uplink());
        assert!(
            drain(&mut core)
                .iter()
                .any(|action| matches!(action, CmceAction::Configure { state, .. } if !state.tx_grant))
        );
    }
}
#[test]
fn proceeding_connect_and_info_rename_retain_originating_service_and_timer_behavior() {
    let mut core = CmceCore::new();
    let now = TdmaTime::default();
    core.push_event(now, CmceEvent::Identity(Some(123))).unwrap();
    {
        let communication = 1;
        let basic = BasicService {
            communication,
            ..DEFAULT_BASIC
        };
        core.push_event(
            now,
            CmceEvent::Originate {
                called: route(91).main_address,
                basic,
                duplex: false,
                request_tx: true,
                hook: false,
                external: None,
            },
        )
        .unwrap();
        drain(&mut core);
    }
    let mut proceeding = PackedBits::new();
    for (w, v) in [(5, 1), (14, 7), (3, 3), (1, 0), (1, 0), (1, 0)] {
        push(&mut proceeding, w, v);
    }
    receive(&mut core, &proceeding, 123).unwrap();
    assert_eq!(core.calls.get(&7).unwrap().kind, MsCallKind::Group);
    assert!(core.pending_originations.is_empty());
    drain(&mut core);
    let mut info = PackedBits::new();
    for (w, v) in [
        (5, 5),
        (14, 7),
        (1, 1),
        (1, 0),
        (1, 1),
        (1, 1),
        (14, 8),
        (1, 1),
        (4, 2),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
        (1, 0),
    ] {
        push(&mut info, w, v);
    }
    receive(&mut core, &info, 123).unwrap();
    assert!(core.calls.get(&7).is_none());
    assert_eq!(core.calls.get(&8).unwrap().call_identifier, 8);
    assert_eq!(core.calls.get(&8).unwrap().timers.call_timeout, 2);
    assert!(matches!(drain(&mut core).last(),Some(CmceAction::Notify(n)) if n.id==8 && n.kind==NoticeKind::Info));
}

#[test]
fn malformed_input_full_tables_and_backpressure_leave_state_intact() {
    let mut core = CmceCore::new();
    let bits = setup(7, 1, false, 0, Some(456));
    for len in 0..bits.len() {
        assert!(receive(&mut core, &PackedBits::from_view(bits.view().window(0, len).unwrap()).unwrap(), 91).is_err());
        assert_eq!(core.status().calls, 0);
        assert_eq!(core.status().queued_actions, 0);
    }
    for id in 0..MAX_CALLS {
        receive(&mut core, &setup(id as u16, 1, false, 1, None), 91).unwrap();
        drain(&mut core);
    }
    assert_eq!(receive(&mut core, &setup(99, 1, false, 1, None), 91), Err(CmceError::Capacity));
    assert_eq!(core.calls.len(), MAX_CALLS);
    let state = MsUPlaneState {
        switch_u_plane: false,
        tx_grant: false,
        simplex_duplex: false,
    };
    for _ in 0..MAX_ACTIONS {
        core.configure(0, state).unwrap();
    }
    let before = core.calls.get(&1).unwrap().status();
    assert_eq!(
        core.push_event(TdmaTime::default(), CmceEvent::Disconnect { id: 1, cause: 1 }),
        Err(CmceError::OutputFull)
    );
    assert_eq!(core.calls.get(&1).unwrap().status(), before);
}

#[test]
fn timer_disconnect_and_restoration_lifecycle_emit_original_wire_and_actions() {
    let mut core = CmceCore::new();
    receive(&mut core, &setup(7, 1, false, 0, Some(456)), 91).unwrap();
    drain(&mut core);
    core.push_event(TdmaTime::default(), CmceEvent::Break).unwrap();
    assert_eq!(core.calls.get(&7).unwrap().state, MsCcState::Restore);
    drain(&mut core);
    core.push_event(TdmaTime::default(), CmceEvent::Restore { id: 7 }).unwrap();
    assert!(matches!(drain(&mut core).first(),Some(CmceAction::Uplink{sdu,..}) if sdu.view().read(0,5)==Ok(14)));
    let deadline = core.calls.get(&7).unwrap().timers.call_deadline.unwrap();
    core.push_event(deadline, CmceEvent::Tick).unwrap();
    let actions = drain(&mut core);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action,CmceAction::Uplink{sdu,..} if sdu.view().read(19,5)==Ok(13)))
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action,CmceAction::Notify(n) if n.kind == NoticeKind::ReleaseIndication && n.fields.cause == 13))
    );
    core.push_event(deadline, CmceEvent::Reopen).unwrap();
    assert!(core.calls.is_empty());
}

#[test]
fn unsupported_downlink_is_explicit_and_never_treated_as_a_call() {
    let mut core = CmceCore::new();
    for kind in [8, 15, 16, 31] {
        let bytes = [kind << 3];
        assert_eq!(
            core.push_event(
                TdmaTime::default(),
                CmceEvent::Downlink {
                    sdu: BitView::new(&bytes, 5).unwrap(),
                    route: route(91)
                }
            ),
            Err(CmceError::Unsupported)
        );
    }
    assert_eq!(core.status().calls, 0);
}

#[test]
fn in_place_initialization_and_reset_leave_no_stale_calls_or_actions() {
    let mut storage = core::mem::MaybeUninit::<CmceCore>::uninit();
    // SAFETY: exclusively owned aligned uninitialized storage for the whole core.
    unsafe {
        CmceCore::init_at(storage.as_mut_ptr());
    }
    // SAFETY: init_at initialized every field.
    let mut core = unsafe { storage.assume_init() };
    core.push_event(TdmaTime::default(), CmceEvent::Identity(Some(123))).unwrap();
    core.push_event(
        TdmaTime::default(),
        CmceEvent::Originate {
            called: route(91).main_address,
            basic: DEFAULT_BASIC,
            duplex: false,
            request_tx: true,
            hook: false,
            external: None,
        },
    )
    .unwrap();
    assert_eq!(core.status().originations, 1);
    core.reset();
    assert_eq!(
        core.status(),
        CmceStatus {
            own_issi: None,
            calls: 0,
            originations: 0,
            queued_actions: 0
        }
    );
    assert!(core.pop_action().is_none());
    receive(&mut core, &setup(7, 1, false, 3, Some(456)), 91).unwrap();
    assert_eq!(core.status().calls, 1);
}

mod profile {
    use super::*;

    type HandsetCmce = CmceEngine<2, 1, 4>;

    // Literal wire fixtures, independent of the production encoder and limits.
    const GROUP1_SELF: &[u8] = &[0x38, 0x00, 0x22, 0x02, 0x00, 0x00];
    const GROUP2_SELF: &[u8] = &[0x38, 0x00, 0x42, 0x02, 0x00, 0x00];
    const PRIVATE1: &[u8] = &[0x38, 0x00, 0x22, 0x00, 0x20, 0x94, 0x00, 0x07, 0x20];
    const GROUP2_OTHER: &[u8] = &[0x38, 0x00, 0x42, 0x02, 0x00, 0x94, 0x00, 0x07, 0x20];
    const FLOOR2_SELF: &[u8] = &[0x58, 0x00, 0x40, 0xa8, 0x00, 0x03, 0xd8];
    const FLOOR2_OTHER: &[u8] = &[0x58, 0x00, 0x58, 0xa8, 0x00, 0x0e, 0x40];

    fn wire<const C: usize, const O: usize, const A: usize>(
        core: &mut CmceEngine<C, O, A>,
        bytes: &[u8],
        len: u16,
        address: u32,
    ) -> Result<(), CmceError> {
        core.push_event(
            TdmaTime::default(),
            CmceEvent::Downlink {
                sdu: BitView::new(bytes, len).unwrap(),
                route: route(address),
            },
        )
    }

    fn identify(core: &mut HandsetCmce) {
        core.push_event(TdmaTime::default(), CmceEvent::Identity(Some(123))).unwrap();
    }

    fn originate(core: &mut HandsetCmce, called: u32) -> Result<(), CmceError> {
        core.push_event(
            TdmaTime::default(),
            CmceEvent::Originate {
                called: route(called).main_address,
                basic: DEFAULT_BASIC,
                duplex: false,
                request_tx: true,
                hook: false,
                external: None,
            },
        )
    }

    fn uplink(actions: &[CmceAction], bytes: &[u8], len: u16) {
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, CmceAction::Uplink { sdu, .. } if sdu.len() == len && sdu.as_bytes() == bytes))
        );
    }

    fn queue_configurations(core: &mut HandsetCmce, id: u16, count: usize) {
        let state = core.calls.get(&id).unwrap().last_uplane.unwrap_or(MsUPlaneState {
            switch_u_plane: false,
            tx_grant: false,
            simplex_duplex: false,
        });
        for _ in 0..count {
            core.configure(id, state).unwrap();
        }
    }

    #[test]
    fn unrelated_release_cannot_degrant_the_shared_mac_owner() {
        fn exercise<const C: usize, const O: usize, const A: usize>(core: &mut CmceEngine<C, O, A>) {
            use tetra_ms_core::mac::MsMac;
            core.push_event(TdmaTime::default(), CmceEvent::Identity(Some(123))).unwrap();
            wire(core, PRIVATE1, 71, 123).unwrap();
            drain(core);
            wire(core, &[0x18, 0x00, 0x23, 0x80], 27, 123).unwrap();
            drain(core);
            wire(core, &[0x58, 0x00, 0x20, 0xa8, 0x00, 0x03, 0xd8], 54, 123).unwrap();
            let mut mac = MsMac::default();
            for action in drain(core) {
                if let CmceAction::Configure { state, .. } = action {
                    mac.configure_uplane(state.switch_u_plane, state.tx_grant);
                }
            }
            mac.traffic_channel_owner = Some(123);
            mac.queue_audio(BitView::new(&[0xa5; 35], 274).unwrap()).unwrap();
            wire(core, GROUP2_OTHER, 71, 91).unwrap();
            assert!(!drain(core).iter().any(|a| matches!(a, CmceAction::Configure { .. })));
            assert!(core.calls.get(&2).unwrap().last_uplane.is_none());
            let before = core.calls.get(&2).unwrap().status();
            let state = core.calls.get(&1).unwrap().last_uplane.unwrap();
            for _ in 0..A {
                core.configure(1, state).unwrap();
            }
            assert_eq!(wire(core, &[0x30, 0x00, 0x41, 0x00], 25, 91), Err(CmceError::OutputFull));
            assert_eq!(core.calls.get(&2).unwrap().status(), before);
            drain(core);
            wire(core, &[0x30, 0x00, 0x41, 0x00], 25, 91).unwrap();
            let actions = drain(core);
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, CmceAction::Configure { id: 1, state, .. } if state.tx_grant))
            );
            for action in actions {
                if let CmceAction::Configure { state, .. } = action {
                    mac.configure_uplane(state.switch_u_plane, state.tx_grant);
                }
            }
            assert!(core.calls.get(&2).is_none());
            assert_eq!(core.transmit_target(), Some(1));
            assert!(mac.uplink_tx_granted);
            assert_eq!(mac.traffic_channel_owner, Some(123));
            assert_eq!(mac.uplink_audio.len(), 1);

            // Previously active calls also cannot tear down a later live floor.
            wire(core, GROUP2_SELF, 41, 91).unwrap();
            assert!(
                drain(core)
                    .iter()
                    .any(|a| matches!(a, CmceAction::Configure { id: 2, state, .. } if state.tx_grant))
            );
            wire(core, &[0x30, 0x00, 0x21, 0x00], 25, 123).unwrap();
            let actions = drain(core);
            assert!(
                actions
                    .iter()
                    .any(|a| matches!(a, CmceAction::Configure { id: 2, state, .. } if state.tx_grant))
            );
            assert!(
                !actions
                    .iter()
                    .any(|a| matches!(a, CmceAction::Configure { state, .. } if !state.switch_u_plane))
            );
            assert_eq!(core.transmit_target(), Some(2));
        }
        exercise(&mut HandsetCmce::new());
        exercise(&mut CmceCore::new());
    }

    #[test]
    fn full_four_action_setup_burst_is_retryable_without_losing_the_floor() {
        let mut core = HandsetCmce::default();
        identify(&mut core);
        wire(&mut core, GROUP1_SELF, 41, 91).unwrap();
        assert_eq!(core.status().queued_actions, 4);
        let before = core.status();
        let now = TdmaTime::default().add_timeslots(17);
        let setup2 = CmceEvent::Downlink {
            sdu: BitView::new(GROUP2_SELF, 41).unwrap(),
            route: route(92),
        };
        assert_eq!(core.push_event(now, setup2), Err(CmceError::OutputFull));
        assert_eq!(core.status(), before);
        assert_eq!(core.dltime, TdmaTime::default());
        assert!(core.calls.get(&2).is_none());
        drain(&mut core);

        core.push_event(now, setup2).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 4);
        assert!(matches!(
            actions[0],
            CmceAction::Call {
                change: CallChange::Created,
                id: 2,
                ..
            }
        ));
        assert!(matches!(&actions[1], CmceAction::Notify(n) if n.kind == NoticeKind::Setup && n.id == 2));
        assert!(matches!(
            actions[2],
            CmceAction::Configure {
                id: 2,
                state: MsUPlaneState {
                    switch_u_plane: true,
                    tx_grant: true,
                    ..
                },
                ..
            }
        ));
        assert!(matches!(&actions[3], CmceAction::Notify(n) if n.kind == NoticeKind::TxGranted && n.grant == 0));
        assert_eq!(core.calls.len(), 2);
        assert!(core.calls.get(&2).unwrap().accepts_uplink());
        core.push_event(now, setup2).unwrap();
        assert!(drain(&mut core).is_empty());
    }

    #[test]
    fn full_call_table_preserves_the_pending_origination_for_ack_retry() {
        let mut core = HandsetCmce::new();
        identify(&mut core);
        for bits in [GROUP1_SELF, GROUP2_SELF] {
            wire(&mut core, bits, 41, 91).unwrap();
            drain(&mut core);
        }
        queue_configurations(&mut core, 1, 4);
        assert_eq!(originate(&mut core, 101), Err(CmceError::OutputFull));
        assert!(core.pending_originations.is_empty());
        drain(&mut core);
        originate(&mut core, 101).unwrap();
        drain(&mut core);
        assert_eq!(originate(&mut core, 202), Err(CmceError::NotAllowed));
        assert_eq!(core.pending_originations.len(), 1);
        assert!(drain(&mut core).is_empty());
        let ack = &[0x10, 0x00, 0x62, 0x20]; // D-CONNECT, id 3, no grant.
        assert_eq!(wire(&mut core, ack, 30, 123), Err(CmceError::Capacity));
        assert_eq!(core.pending_originations.len(), 1);
        assert!(core.calls.get(&3).is_none());
        assert!(drain(&mut core).is_empty());

        wire(&mut core, &[0x30, 0x00, 0x21, 0x00], 25, 91).unwrap();
        drain(&mut core);
        wire(&mut core, ack, 30, 123).unwrap();
        assert!(core.pending_originations.is_empty());
        assert_eq!(core.calls.get(&3).unwrap().state, MsCcState::CallActive);
        let actions = drain(&mut core);
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(
                    a,
                    CmceAction::Call {
                        change: CallChange::Created,
                        ..
                    }
                ))
                .count(),
            1
        );
        originate(&mut core, 202).unwrap();
        drain(&mut core);
        wire(&mut core, ack, 30, 123).unwrap();
        assert_eq!(core.pending_originations.len(), 1);
        assert!(!drain(&mut core).iter().any(|a| matches!(a, CmceAction::Call { .. })));
    }

    #[test]
    fn tick_and_reopen_reserve_real_two_call_bursts_before_mutation() {
        let mut core = HandsetCmce::new();
        for bits in [GROUP1_SELF, GROUP2_SELF] {
            wire(&mut core, bits, 41, 91).unwrap();
            drain(&mut core);
        }
        let deadline = core.calls.get(&1).unwrap().timers.call_deadline.unwrap();
        let before = [core.calls.get(&1).unwrap().status(), core.calls.get(&2).unwrap().status()];
        queue_configurations(&mut core, 1, 1);
        assert_eq!(core.push_event(deadline, CmceEvent::Tick), Err(CmceError::OutputFull));
        for (id, status) in [(1, before[0]), (2, before[1])] {
            assert_eq!(core.calls.get(&id).unwrap().status(), status);
        }
        drain(&mut core);
        core.push_event(deadline, CmceEvent::Tick).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 4);
        uplink(&actions, &[0x20, 0x00, 0x2d, 0x00], 25);
        core.push_event(deadline, CmceEvent::Tick).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 4);
        uplink(&actions, &[0x20, 0x00, 0x4d, 0x00], 25);
        core.push_event(deadline, CmceEvent::Tick).unwrap();
        assert!(drain(&mut core).is_empty());

        queue_configurations(&mut core, 1, 1);
        assert_eq!(core.push_event(deadline, CmceEvent::Reopen), Err(CmceError::OutputFull));
        assert_eq!(core.calls.len(), 2);
        drain(&mut core);
        core.push_event(deadline, CmceEvent::Reopen).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 4);
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(
                    a,
                    CmceAction::Call {
                        change: CallChange::Removed,
                        ..
                    }
                ))
                .count(),
            2
        );
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(a, CmceAction::Configure { state, .. } if !state.switch_u_plane))
                .count(),
            2
        );
        assert!(core.calls.is_empty());
    }

    #[test]
    fn profiles_larger_than_hosted_do_not_truncate_multi_call_events() {
        let mut core = CmceEngine::<17, 1, 34>::new();
        for id in 0..17 {
            receive(&mut core, &setup(id, 1, false, 1, None), 91).unwrap();
            drain(&mut core);
        }
        let deadline = core.calls.get(&0).unwrap().timers.call_deadline.unwrap();
        for _ in 0..17 {
            core.push_event(deadline, CmceEvent::Tick).unwrap();
            let actions = drain(&mut core);
            assert_eq!(actions.len(), 4);
        }
        assert!(core.calls.values().all(|call| call.state == MsCcState::Disconnect));
        core.push_event(deadline, CmceEvent::Reopen).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 34);
        assert_eq!(
            actions
                .iter()
                .filter(|a| matches!(
                    a,
                    CmceAction::Call {
                        change: CallChange::Removed,
                        ..
                    }
                ))
                .count(),
            17
        );
        assert!(core.calls.is_empty());
    }

    #[test]
    fn concurrent_private_and_group_calls_do_not_discard_a_local_floor_or_teardown() {
        let mut core = HandsetCmce::new();
        identify(&mut core);
        wire(&mut core, PRIVATE1, 71, 123).unwrap();
        drain(&mut core);
        core.push_event(
            TdmaTime::default(),
            CmceEvent::Answer {
                id: 1,
                basic: None,
                duplex: false,
                complete: true,
            },
        )
        .unwrap();
        uplink(&drain(&mut core), &[0x10, 0x00, 0x26, 0x00], 32);
        wire(&mut core, &[0x18, 0x00, 0x23, 0x80], 27, 123).unwrap();
        drain(&mut core);
        assert_eq!(core.calls.get(&1).unwrap().state, MsCcState::CallActive);
        wire(&mut core, GROUP2_OTHER, 71, 91).unwrap();
        drain(&mut core);

        core.push_event(TdmaTime::default(), CmceEvent::Demand { id: 2, priority: 2 })
            .unwrap();
        uplink(&drain(&mut core), &[0x50, 0x00, 0x50], 24);
        let before = core.calls.get(&2).unwrap().status();
        queue_configurations(&mut core, 1, 4);
        assert_eq!(wire(&mut core, FLOOR2_SELF, 54, 91), Err(CmceError::OutputFull));
        assert_eq!(core.calls.get(&2).unwrap().status(), before);
        drain(&mut core);
        wire(&mut core, FLOOR2_SELF, 54, 91).unwrap();
        let actions = drain(&mut core);
        assert_eq!(actions.len(), 2);
        assert!(matches!(
            actions[0],
            CmceAction::Configure {
                id: 2,
                state: MsUPlaneState { tx_grant: true, .. },
                ..
            }
        ));
        assert!(matches!(&actions[1], CmceAction::Notify(n) if n.kind == NoticeKind::TxConfirm));
        assert_eq!(core.transmit_target(), Some(2));
        assert_eq!(core.transmitted(2), Ok(1));
        assert!(core.receive_traffic(Some(91)).is_none());

        core.push_event(TdmaTime::default(), CmceEvent::Cease { id: 2 }).unwrap();
        let actions = drain(&mut core);
        uplink(&actions, &[0x48, 0x00, 0x40], 20);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, CmceAction::Configure { id: 1, state, .. } if state.switch_u_plane && !state.tx_grant))
        );
        assert!(!core.calls.get(&2).unwrap().last_uplane.unwrap().switch_u_plane);
        assert_eq!(core.transmit_target(), None);

        core.push_event(TdmaTime::default(), CmceEvent::Demand { id: 1, priority: 1 })
            .unwrap();
        drain(&mut core);
        wire(&mut core, &[0x58, 0x00, 0x20, 0xa8, 0x00, 0x03, 0xd8], 54, 123).unwrap();
        let actions = drain(&mut core);
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, CmceAction::Configure { id: 1, state, .. } if state.tx_grant))
        );
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, CmceAction::Notify(n) if n.kind == NoticeKind::TxConfirm))
        );
        assert_eq!(core.transmit_target(), Some(1));
        core.push_event(TdmaTime::default(), CmceEvent::Cease { id: 1 }).unwrap();
        let actions = drain(&mut core);
        uplink(&actions, &[0x48, 0x00, 0x20], 20);
        assert_eq!(core.transmit_target(), None);

        core.push_event(TdmaTime::default(), CmceEvent::Break).unwrap();
        assert_eq!(drain(&mut core).len(), 2);
        assert!(core.calls.values().all(|c| c.state == MsCcState::Restore));
        core.push_event(TdmaTime::default(), CmceEvent::Restore { id: 2 }).unwrap();
        uplink(&drain(&mut core), &[0x70, 0x00, 0x44, 0x00, 0x01, 0x6f, 0x04, 0x00], 57);
        wire(&mut core, &[0x70, 0x00, 0x40], 24, 91).unwrap();
        assert!(
            drain(&mut core)
                .iter()
                .any(|a| matches!(a, CmceAction::Configure { id: 2, state, .. } if state.tx_grant))
        );
        assert_eq!(core.calls.get(&2).unwrap().state, MsCcState::CallActive);
        wire(&mut core, &[0x30, 0x00, 0x21, 0x00], 25, 123).unwrap();
        assert_eq!(drain(&mut core).len(), 3);
        assert!(core.calls.get(&1).is_none());

        wire(&mut core, FLOOR2_OTHER, 54, 91).unwrap();
        drain(&mut core);
        queue_configurations(&mut core, 2, 4);
        assert_eq!(
            core.push_event(TdmaTime::default(), CmceEvent::Traffic { owner: Some(91) }),
            Err(CmceError::OutputFull)
        );
        assert_eq!(core.calls.get(&2).unwrap().rx_speech_frames, 0);
        drain(&mut core);
        core.push_event(TdmaTime::default(), CmceEvent::Traffic { owner: Some(91) })
            .unwrap();
        assert!(matches!(
            drain(&mut core).as_slice(),
            [CmceAction::Speech(SpeechRoute {
                id: 2,
                sequence: 1,
                speaker: Some(456)
            })]
        ));
    }

    #[test]
    fn public_grant_and_configuration_are_atomic_under_private_listening_priority() {
        let mut core = HandsetCmce::new();
        identify(&mut core);
        wire(&mut core, PRIVATE1, 71, 123).unwrap();
        drain(&mut core);
        wire(&mut core, &[0x18, 0x00, 0x23, 0x80], 27, 123).unwrap();
        drain(&mut core);
        wire(&mut core, GROUP2_OTHER, 71, 91).unwrap();
        drain(&mut core);
        assert!(core.calls.get(&2).unwrap().last_uplane.is_none());
        let before = core.calls.get(&2).unwrap().status();
        queue_configurations(&mut core, 1, 4);
        assert_eq!(core.apply_grant(2, 0, Some(123)), Err(CmceError::OutputFull));
        assert_eq!(core.calls.get(&2).unwrap().status(), before);
        drain(&mut core);
        core.apply_grant(2, 0, Some(123)).unwrap();
        assert!(matches!(
            drain(&mut core).as_slice(),
            [CmceAction::Configure {
                id: 2,
                state: MsUPlaneState { tx_grant: true, .. },
                ..
            }]
        ));
        assert_eq!(core.transmit_target(), Some(2));
        core.apply_grant(2, 1, None).unwrap();
        assert!(matches!(
            drain(&mut core).as_slice(),
            [CmceAction::Configure {
                id: 2,
                state: MsUPlaneState { tx_grant: false, .. },
                ..
            }]
        ));
        assert_eq!(core.transmit_target(), None);

        let on = MsUPlaneState {
            switch_u_plane: true,
            tx_grant: true,
            simplex_duplex: false,
        };
        core.configure(2, on).unwrap();
        drain(&mut core);
        queue_configurations(&mut core, 1, 4);
        assert_eq!(
            core.configure(
                2,
                MsUPlaneState {
                    switch_u_plane: false,
                    tx_grant: false,
                    ..on
                }
            ),
            Err(CmceError::OutputFull)
        );
        assert_eq!(core.calls.get(&2).unwrap().last_uplane, Some(on));
        drain(&mut core);
        core.configure(
            2,
            MsUPlaneState {
                switch_u_plane: false,
                tx_grant: false,
                ..on
            },
        )
        .unwrap();
        assert_eq!(drain(&mut core).len(), 1);
        assert!(!core.calls.get(&2).unwrap().last_uplane.unwrap().switch_u_plane);
    }

    #[test]
    fn reassignment_collision_preserves_both_calls_routes_and_timers() {
        let mut core = HandsetCmce::new();
        for bits in [GROUP1_SELF, GROUP2_SELF] {
            wire(&mut core, bits, 41, 91).unwrap();
            drain(&mut core);
        }
        let before = [core.calls.get(&1).unwrap().status(), core.calls.get(&2).unwrap().status()];
        let collision = &[0x28, 0x00, 0x36, 0x00, 0x14, 0x80, 0x00];
        assert_eq!(wire(&mut core, collision, 54, 999), Err(CmceError::Capacity));
        assert_eq!(core.calls.len(), 2);
        for (id, status) in [(1, before[0]), (2, before[1])] {
            let call = core.calls.get(&id).unwrap();
            assert_eq!(call.status(), status);
            assert_eq!(call.route.main_address.ssi, 91);
        }
        assert!(drain(&mut core).is_empty());
    }

    #[test]
    fn invalid_grant_identity_is_checked_before_call_creation_and_origination_consumption() {
        let mut core = HandsetCmce::new();
        identify(&mut core);
        originate(&mut core, 202).unwrap();
        drain(&mut core);
        core.own_issi = Some(0x100_0000);
        assert_eq!(wire(&mut core, &[0x10, 0x00, 0x62, 0x20], 30, 123), Err(CmceError::InvalidValue));
        assert!(core.calls.is_empty());
        assert_eq!(core.pending_originations.len(), 1);
        assert!(drain(&mut core).is_empty());
        core.own_issi = Some(123);
        wire(&mut core, &[0x10, 0x00, 0x62, 0x20], 30, 123).unwrap();
        assert_eq!(core.calls.len(), 1);
        assert!(core.pending_originations.is_empty());
    }

    #[test]
    fn handset_storage_keeps_complete_wire_payloads_and_supports_in_place_reset() {
        const {
            assert!(CmceCore::STORAGE_BYTES <= 19_548);
        }
        const { assert!(HandsetCmce::STORAGE_BYTES < CmceCore::STORAGE_BYTES) };
        println!(
            "CMCE handset: {} bytes (calls {}, originations {}, actions {}); hosted {}",
            HandsetCmce::STORAGE_BYTES,
            HandsetCmce::CALL_STORAGE_BYTES,
            HandsetCmce::ORIGINATION_STORAGE_BYTES,
            HandsetCmce::ACTION_STORAGE_BYTES,
            CmceCore::STORAGE_BYTES
        );
        let mut storage = core::mem::MaybeUninit::<HandsetCmce>::uninit();
        let core = HandsetCmce::init_in_place(&mut storage);
        identify(core);
        let mut bytes = [0xa5; 336];
        bytes[..6].copy_from_slice(GROUP1_SELF);
        wire(core, &bytes, 2688, 91).unwrap();
        let actions = drain(core);
        assert_eq!(actions.len(), 4);
        let notices: Vec<_> = actions
            .iter()
            .filter_map(|a| if let CmceAction::Notify(n) = a { Some(n) } else { None })
            .collect();
        assert_eq!(notices.len(), 2);
        assert!(notices.iter().all(|n| n.sdu.len() == 2688 && n.sdu.as_bytes() == bytes));
        originate(core, 202).unwrap();
        core.reset();
        assert_eq!(
            core.status(),
            CmceStatus {
                own_issi: None,
                calls: 0,
                originations: 0,
                queued_actions: 0
            }
        );
        wire(core, GROUP2_SELF, 41, 92).unwrap();
        assert_eq!(core.calls.len(), 1);
        assert_eq!(core.status().queued_actions, 4);
    }
}

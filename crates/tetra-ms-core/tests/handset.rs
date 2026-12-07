use core::mem::MaybeUninit;
use tetra_ms_core::{
    admission::{AdmissionError, AdmissionMode},
    llc::{LlcAction, LlcConfig, LlcEvent, SendRequest, Service},
    mac::{
        self, Grant, GrantCapacity, GrantError, SubmitRequest,
        ownership::{Payload, Selection},
    },
    mle::{MleAction, MleConfig, MleError, MleEvent, Network, Protocol, UplinkSource},
    mm::{self, CellId, RegState, TransferState},
    physical::{Disposition, FeedbackError},
    profile::*,
    sds::{SdsAction, SdsError, SdsEvent, UserData},
    types::{BitError, BitView, FragmentBits, PackedBits, TdmaTime, TetraAddress},
};

fn policy() -> MleConfig<'static> {
    MleConfig {
        home_network: Network { mcc: 238, mnc: 6 },
        allowed_networks: &[],
        subscriber_class: None,
    }
}

fn mobility(groups: &[u32]) -> HandsetMm {
    HandsetMm::new(
        mm::Config {
            issi: 1,
            mcc: 238,
            mnc: 6,
            initial_la: 9,
        },
        groups,
    )
    .unwrap()
}

fn request(bits: BitView<'_>, receipt: u32, stealing: bool) -> SubmitRequest<'_, u32> {
    SubmitRequest {
        issi: 1,
        sdu: bits,
        stealing,
        priority: Some(3),
        emergency: false,
        receipt: Some(receipt),
    }
}

#[test]
fn registration_ack_and_full_group_affiliation_keep_wire_capacity() {
    let groups = core::array::from_fn::<_, 63, _>(|i| i as u32 + 100);
    let mut mm = mobility(&groups);
    let mut llc = HandsetLlc::new(LlcConfig { own_issi: 1 }).unwrap();
    let mut mle = HandsetMle::new();
    let now = TdmaTime::default();
    mm.handle(mm::Event::Activate {
        cell: CellId { mcc: 238, mnc: 6, la: 9 },
        registration_required: true,
        system_wide_services: true,
        force_register: false,
    })
    .unwrap();
    let Some(mm::Action::Send { sdu, .. }) = mm.poll_action() else {
        panic!("registration demand")
    };
    assert_eq!((sdu.len(), sdu.as_bytes()), (10, &[0x26, 0x00][..]));
    while mm.poll_action().is_some() {}
    mle.handle(
        policy(),
        MleEvent::Uplink {
            source: UplinkSource::Mm {
                priority: Some(6),
                emergency: false,
            },
            sdu: sdu.view(),
            endpoint_id: 0,
            link_id: 0,
        },
    )
    .unwrap();
    let Some(MleAction::Transmit { pdu, .. }) = mle.pop_action() else {
        panic!("MLE envelope")
    };
    llc.handle(
        now,
        &LlcEvent::Send(SendRequest {
            command: 7,
            address: TetraAddress::issi(1),
            service: Service::Acknowledged,
            fcs: false,
            sdu: pdu.view(),
        }),
    )
    .unwrap();
    llc.handle(now, &LlcEvent::Tick).unwrap();
    assert!(matches!(llc.poll_action(), Some(LlcAction::Transmit { receipt: Some(_), .. })));
    // BL-ADATA N(R)=N(S)=0, MLE MM, D-LOCATION-UPDATE-ACCEPT.
    llc.handle(
        now,
        &LlcEvent::Receive {
            tag: 1,
            address: TetraAddress::issi(1),
            pdu: BitView::new(&[0x00, 0xab, 0x00], 17).unwrap(),
        },
    )
    .unwrap();
    assert!(matches!(llc.poll_action(), Some(LlcAction::Completed { command: 7, .. })));
    let Some(LlcAction::Deliver { sdu, .. }) = llc.poll_action() else {
        panic!("LLC accept")
    };
    mle.handle(policy(), MleEvent::Downlink(sdu.view())).unwrap();
    let Some(MleAction::Deliver {
        protocol: Protocol::Mm,
        sdu,
        ..
    }) = mle.pop_action()
    else {
        panic!("MM accept")
    };
    mm.handle(mm::Event::Downlink(sdu.view())).unwrap();
    assert_eq!(mm.state().reg_state, RegState::Registered);
    assert!(
        mm.state().attached_gssis.is_empty(),
        "registration did not confirm the requested groups"
    );
    let mut count = 0;
    let mut affiliation = None;
    while let Some(action) = mm.poll_action() {
        count += 1;
        if let mm::Action::Send { sdu, .. } = action {
            affiliation = Some(sdu);
        }
    }
    assert_eq!(count, 3);
    let affiliation = affiliation.unwrap();
    // Full 63-element standalone affiliation requires MAC fragmentation.
    assert!(affiliation.len() > 1_800);
    // The existing uplink MAC supports at most six reserved full slots
    // (1630 SDU bits); the full wire group list remains independently encodable.
    assert_eq!(
        mac::wire::access_fragment(1, affiliation.view()).map(|_| ()),
        Err(BitError::Capacity)
    );
    assert!(mm.state().pending_group_op.is_some());
    mm.handle(mm::Event::Downlink(BitView::new(&[0xb0], 7).unwrap())).unwrap();
    assert_eq!(mm.state().attached_gssis.as_slice(), groups);
    while mm.poll_action().is_some() {}
    mle.handle(
        policy(),
        MleEvent::Identities {
            issi: 1,
            attached_gssis: &groups,
        },
    )
    .unwrap();
    let Some(MleAction::ConfigureIdentities {
        groups: output,
        group_count,
        ..
    }) = mle.pop_action()
    else {
        panic!()
    };
    assert_eq!(group_count, 63);
    assert_eq!(&output[..63], groups);
    let mut mac = HandsetMac::default();
    mac.configure_identities(238, 6, Some(1), Some(&output[..63])).unwrap();
    assert_eq!(mac.valid_group_ssis.as_slice(), groups);
    llc.handle(now, &LlcEvent::Tick).unwrap();
    let Some(LlcAction::Transmit {
        ack_slot: Some(_), pdu, ..
    }) = llc.poll_action()
    else {
        panic!("automatic ACK")
    };
    assert_eq!((pdu.len(), pdu.as_bytes()), (5, &[0x30][..]));
}

#[test]
fn mm_action_full_does_not_duplicate_registration_or_detach() {
    let mut mm = mobility(&[]);
    mm.handle(mm::Event::Register).unwrap();
    let before = mm.state().clone();
    assert_eq!(
        mm.handle(mm::Event::Downlink(BitView::new(&[0x56], 8).unwrap())),
        Err(mm::Error::ActionCapacity)
    );
    assert_eq!(mm.state(), &before);
    while mm.poll_action().is_some() {}
    mm.handle(mm::Event::Downlink(BitView::new(&[0x56], 8).unwrap())).unwrap();
    assert_eq!(mm.state().reg_state, RegState::Registered);
    while mm.poll_action().is_some() {}
    mm.handle(mm::Event::Deregister).unwrap();
    let state = mm.state().clone();
    // A zero-time retry cannot create another detach receipt.
    assert_eq!(mm.handle(mm::Event::Deregister), Err(mm::Error::ActionCapacity));
    assert_eq!(mm.state(), &state);
    assert_eq!(
        mm.poll_action().map(|a| matches!(a, mm::Action::Send { detach_receipt: true, .. })),
        Some(true)
    );
    mm.poll_action();
    mm.handle(mm::Event::Tick {
        elapsed_slots: 1,
        detach_transfer: TransferState::Acknowledged,
    })
    .unwrap();
    assert_eq!(mm.poll_action(), Some(mm::Action::DetachReport { successful: true }));
    assert_eq!(mm.poll_action(), Some(mm::Action::DetachComplete));
    assert!(mm.poll_action().is_none());
}

#[test]
fn affiliation_fragmentation_and_null_fill_use_retained_six_slot_transport() {
    let groups = core::array::from_fn::<_, 24, _>(|i| i as u32 + 100);
    let mut mm = mobility(&groups);
    mm.handle(mm::Event::Register).unwrap();
    while mm.poll_action().is_some() {}
    mm.handle(mm::Event::Downlink(BitView::new(&[0x56], 8).unwrap())).unwrap();
    let mut affiliation = None;
    while let Some(action) = mm.poll_action() {
        if let mm::Action::Send { sdu, .. } = action {
            affiliation = Some(sdu);
        }
    }
    let affiliation = affiliation.unwrap();
    let mut mle = HandsetMle::new();
    mle.handle(
        policy(),
        MleEvent::Uplink {
            source: UplinkSource::Mm {
                priority: Some(3),
                emergency: false,
            },
            sdu: affiliation.view(),
            endpoint_id: 0,
            link_id: 0,
        },
    )
    .unwrap();
    let Some(MleAction::Transmit { pdu, .. }) = mle.pop_action() else {
        panic!()
    };
    let mut llc = HandsetLlc::new(LlcConfig { own_issi: 1 }).unwrap();
    llc.handle(
        TdmaTime::default(),
        &LlcEvent::Send(SendRequest {
            command: 1,
            address: TetraAddress::issi(1),
            service: Service::Acknowledged,
            fcs: false,
            sdu: pdu.view(),
        }),
    )
    .unwrap();
    llc.handle(TdmaTime::default(), &LlcEvent::Tick).unwrap();
    let Some(LlcAction::Transmit { pdu, .. }) = llc.poll_action() else {
        panic!()
    };
    let mut mac = HandsetMac::default();
    mac.scrambling_code = Some(123);
    mac.try_submit_sdu(request(pdu.view(), 1, false), false).unwrap();
    let mac::wire::FragEndKind::MacFragUl { total_slots } = mac.pending_fragment.as_ref().unwrap().end_kind else {
        panic!()
    };
    assert!(total_slots <= 6);
    let mut recovered = FragmentBits::new();
    recovered
        .append(mac.pending_uplink.as_ref().unwrap().mac_block.view().window(36, 56).unwrap())
        .unwrap();
    mac.pending_uplink = None;
    let mut handoff = HandsetHandoff::default();
    for index in 0..total_slots {
        let selected = if index == 0 {
            handoff.select_fragment(
                &mut mac,
                Some(Grant {
                    next_opportunity: true,
                    capacity: GrantCapacity::Slots(total_slots),
                }),
            )
        } else {
            mac.dltime = mac.dltime.add_timeslots(4);
            handoff.select_reserved(&mut mac)
        }
        .unwrap();
        let Selection::Selected { attempt } = selected else { panic!() };
        let Some(Payload::Signalling(burst)) = handoff.payload() else {
            panic!()
        };
        let view = burst.block.view();
        let (header, mut end, fill) = if index + 1 == total_slots {
            assert_eq!(view.read(0, 3), Ok(0b011));
            (10, view.read(4, 6).unwrap() as u16 * 8, view.read(3, 1).unwrap() != 0)
        } else {
            assert_eq!(view.read(0, 3), Ok(0b010));
            (4, 268, view.read(3, 1).unwrap() != 0)
        };
        if fill {
            while view.read(end - 1, 1).unwrap() == 0 {
                end -= 1;
            }
            end -= 1; // Null fill delimiter is not part of the SDU.
        }
        recovered.append(view.window(header, end - header).unwrap()).unwrap();
        let completed = handoff
            .physical_feedback(&mut mac, attempt, Disposition::Complete)
            .unwrap()
            .unwrap();
        assert_eq!(completed.receipt, if index + 1 == total_slots { Some(1) } else { None });
    }
    assert_eq!(recovered.len(), pdu.len());
    assert_eq!(recovered.as_bytes(), pdu.as_bytes());
    assert!(mac.reserved_tx.is_none());
}

#[test]
fn mm_five_output_tick_preflight_preserves_all_retry_and_group_events() {
    let mut mm = mobility(&[7]);
    mm.handle(mm::Event::Register).unwrap();
    while mm.poll_action().is_some() {}
    mm.handle(mm::Event::Downlink(BitView::new(&[0x56], 8).unwrap())).unwrap();
    while mm.poll_action().is_some() {}
    assert!(mm.state().pending_group_op.is_some());
    mm.handle(mm::Event::Activate {
        cell: CellId { mcc: 238, mnc: 6, la: 10 },
        registration_required: true,
        system_wide_services: true,
        force_register: false,
    })
    .unwrap();
    let before = mm.state().clone();
    let event = mm::Event::Tick {
        elapsed_slots: 1414,
        detach_transfer: TransferState::Pending,
    };
    assert_eq!(mm.handle(event), Err(mm::Error::ActionCapacity));
    assert_eq!(mm.state(), &before);
    while mm.poll_action().is_some() {}
    mm.handle(event).unwrap();
    assert_eq!(mm.action_count(), 5); // One group timeout plus two retry pairs.
    let actions: Vec<_> = core::iter::from_fn(|| mm.poll_action()).collect();
    assert_eq!(actions.iter().filter(|a| matches!(a, mm::Action::GroupConfirm { .. })).count(), 1);
    assert_eq!(actions.iter().filter(|a| matches!(a, mm::Action::Send { .. })).count(), 2);
    assert_eq!(mm.state().attempts, before.attempts + 2);
}

#[test]
fn mle_four_action_burst_reserves_before_heartbeat_mutation() {
    let mut mle = HandsetMle::new();
    mle.handle(
        policy(),
        MleEvent::UPlane {
            switch_u_plane: false,
            tx_grant: false,
        },
    )
    .unwrap();
    let before = mle.state();
    let event = MleEvent::Monitor {
        downlink_available: false,
        rssi_dbfs: Some(-50.0),
    };
    assert_eq!(mle.handle(policy(), event), Err(MleError::QueueFull));
    assert_eq!(mle.state(), before);
    mle.pop_action();
    mle.handle(policy(), event).unwrap();
    assert_eq!(mle.pending_actions(), 4);
    assert!(matches!(mle.pop_action(), Some(MleAction::Rssi { rssi_dbfs: Some(_) })));
    assert!(matches!(mle.pop_action(), Some(MleAction::Break { .. })));
    assert!(matches!(mle.pop_action(), Some(MleAction::Break { .. })));
    assert_eq!(mle.pop_action(), Some(MleAction::Rssi { rssi_dbfs: None }));
    assert!(mle.pop_action().is_none());
    mle.handle(policy(), event).unwrap();
    assert_eq!(mle.pending_actions(), 1); // RSSI only; no repeated BREAKs.
}

#[test]
fn default_mle_enum_variant_imports_keep_inference_and_patterns() {
    use tetra_ms_core::mle::MleAction::*;
    let action = Tune { carrier_hz: 400_000_000 };
    assert!(matches!(action, Tune { carrier_hz: 400_000_000 }));
    let mut core = tetra_ms_core::mle::MleCore::new();
    core.handle(
        policy(),
        MleEvent::Camp {
            carrier_hz: 400_000_000,
            register: false,
            candidates: &[],
        },
    )
    .unwrap();
    assert_eq!(core.pop_action(), Some(action));
}
#[test]
fn candidates_and_completed_fragment_backpressure_are_atomic() {
    let candidates = core::array::from_fn::<_, 16, _>(|i| 400_000_000 + 25_000 * i as u32);
    let mut mle = HandsetMle::new();
    mle.handle(
        policy(),
        MleEvent::Survey {
            start: true,
            candidates: &candidates,
        },
    )
    .unwrap();
    let before = mle.state();
    let oversized = [400_000_000; 17];
    assert_eq!(
        mle.handle(
            policy(),
            MleEvent::Survey {
                start: true,
                candidates: &oversized
            }
        ),
        Err(MleError::CapacityExceeded)
    );
    assert_eq!(mle.state(), before);
    mle.reset();
    for _ in 0..4 {
        mle.handle(
            policy(),
            MleEvent::UPlane {
                switch_u_plane: false,
                tx_grant: false,
            },
        )
        .unwrap();
    }
    let now = TdmaTime::default();
    let mut fragments = HandsetReassembly::new();
    let mut bytes = [0xa5; 512];
    bytes[0] = 0x25; // MM discriminator 001, followed by preserved fragment bits.
    fragments
        .first(now, TetraAddress::issi(1), None, BitView::new(&bytes[..256], 2048).unwrap())
        .unwrap();
    fragments
        .next(now.add_timeslots(4), BitView::new(&bytes[256..], 2048).unwrap(), true)
        .unwrap();
    let (metadata, data) = fragments.completed(now).unwrap();
    assert_eq!((data.len(), metadata.fragments), (4096, 2));
    assert_eq!(mle.handle(policy(), MleEvent::Downlink(data)), Err(MleError::QueueFull));
    assert_eq!(fragments.status()[0].bits, 4096);
    mle.pop_action();
    mle.handle(policy(), MleEvent::Downlink(fragments.completed(now).unwrap().1))
        .unwrap();
    fragments.release(now).unwrap();
    let mut deliveries = 0;
    while let Some(action) = mle.pop_action() {
        if let MleAction::Deliver { sdu, .. } = action {
            deliveries += 1;
            assert_eq!(sdu.len(), 4093);
            assert_eq!(sdu.view().read(4093 - 8, 8), Ok(0xa5));
        }
    }
    assert_eq!(deliveries, 1);
}

#[test]
fn mac_full_backlogs_refuse_without_eviction_and_keep_active_ownership() {
    let mut mac = HandsetMac::default();
    mac.scrambling_code = Some(123);
    let bits = BitView::new(&[0xa5; 64], 300).unwrap();
    for token in 0..=4 {
        mac.try_submit_sdu(request(bits, token, false), false).unwrap();
    }
    assert_eq!(mac.uplink_queue.len(), 4);
    let rejected = mac.try_submit_sdu(request(bits, 5, false), false).unwrap_err();
    assert_eq!((rejected.reason, rejected.receipt), (BitError::Capacity, Some(5)));
    assert_eq!(mac.pending_fragment.as_ref().unwrap().tx_reporter, Some(0));
    assert_eq!(mac.try_reset(), Err(AdmissionError::Busy));
    assert_eq!(mac.uplink_queue.pop_front().unwrap().fragment.unwrap().tx_reporter, Some(1));
    mac.try_submit_sdu(request(bits, 5, false), false).unwrap();
    let remaining: Vec<_> = core::iter::from_fn(|| mac.uplink_queue.pop_front())
        .map(|t| t.fragment.unwrap().tx_reporter.unwrap())
        .collect();
    assert_eq!(remaining, [2, 3, 4, 5]);
    assert_eq!(mac.abandon_access(), (None, Some(0)));
    mac.try_reset().unwrap();
    mac.scrambling_code = Some(123);
    mac.assigned_traffic_slots = [true, false, false, false];
    let small = BitView::new(&[0xaa], 8).unwrap();
    for token in 0..4 {
        mac.try_submit_sdu(request(small, token, true), false).unwrap();
    }
    let rejected = mac.try_submit_sdu(request(small, 4, true), false).unwrap_err();
    assert_eq!((rejected.reason, rejected.receipt), (BitError::Capacity, Some(4)));
    assert_eq!(mac.pending_stolen_signalling.pop_front().unwrap().tx_reporter, Some(0));
    mac.try_submit_sdu(request(small, 4, true), false).unwrap();
    let remaining: Vec<_> = core::iter::from_fn(|| mac.pending_stolen_signalling.pop_front())
        .map(|t| t.tx_reporter.unwrap())
        .collect();
    assert_eq!(remaining, [1, 2, 3, 4]);
    let groups: Vec<_> = (0..65).collect();
    mac.valid_group_ssis.replace(&[7]).unwrap();
    assert_eq!(mac.valid_group_ssis.replace(&groups), Err(BitError::Capacity));
    assert_eq!(mac.valid_group_ssis.as_slice(), [7]);
}

#[test]
fn speech_and_stolen_handoff_preserve_both_137_bit_frames_and_old_completion() {
    let mut mac = HandsetMac::default();
    mac.scrambling_code = Some(123);
    mac.uplink_tx_granted = true;
    mac.assigned_traffic_slots = [true, false, false, false];
    let mut bytes = [0x5a; 35];
    bytes[17] = 0xda; // Distinct bits at the frame boundary.
    bytes[34] &= 0xc0;
    let speech = BitView::new(&bytes, 274).unwrap();
    for _ in 0..4 {
        assert!(!mac.queue_audio(speech).unwrap());
    }
    assert!(mac.queue_audio(speech).unwrap()); // Compatibility audio overflow is reported.
    mac.try_submit_sdu(request(BitView::new(&[0xaa], 8).unwrap(), 9, true), false)
        .unwrap();
    let mut old = HandsetHandoff::default();
    let Selection::Selected { attempt } = old.select_traffic(&mut mac).unwrap() else {
        panic!()
    };
    let Some(Payload::Traffic(burst)) = old.payload() else { panic!() };
    assert_eq!(burst.speech.view(), speech);
    assert_eq!(burst.speech.len(), 274);
    assert_eq!(burst.stolen.as_ref().unwrap().tx_reporter, Some(9));
    assert_eq!(
        old.physical_feedback(&mut mac, attempt, Disposition::Deferred).map(|v| v.is_none()),
        Ok(true)
    );
    assert_eq!(old.select_traffic(&mut mac), Err(FeedbackError::Busy));
    old.cancel(&mut mac, attempt).unwrap();
    mac.try_reset().unwrap();
    mac.scrambling_code = Some(123);
    mac.uplink_tx_granted = true;
    mac.assigned_traffic_slots = [true, false, false, false];
    mac.queue_audio(speech).unwrap();
    let mut newer = HandsetHandoff::default();
    let Selection::Selected { attempt: new_attempt } = newer.select_traffic(&mut mac).unwrap() else {
        panic!()
    };
    assert_ne!(attempt, new_attempt);
    let completed = old
        .physical_feedback(&mut mac, attempt, Disposition::PartialUnknown)
        .unwrap()
        .unwrap();
    assert_eq!(completed.receipt, Some(9));
    assert!(!completed.state_applied);
    assert!(completed.cancelled);
    assert!(newer.is_authorized(&mac, new_attempt));
    newer.physical_feedback(&mut mac, new_attempt, Disposition::Complete).unwrap();
}

#[test]
fn strict_fragment_feedback_cannot_advance_or_lose_receipts_on_failure() {
    for disposition in [
        Disposition::Refused,
        Disposition::PartialUnknown,
        Disposition::RestoreFailed,
        Disposition::Complete,
    ] {
        let mut mac = HandsetMac::default();
        mac.scrambling_code = Some(123);
        let bits = BitView::new(&[0xa5; 64], 456).unwrap();
        mac.try_submit_sdu(request(bits, 7, false), false).unwrap();
        mac.pending_uplink = None; // First access block completed by the external RA owner.
        let mut handoff = HandsetHandoff::default();
        let Selection::Selected { attempt } = handoff
            .select_fragment(
                &mut mac,
                Some(Grant {
                    next_opportunity: true,
                    capacity: GrantCapacity::Slots(2),
                }),
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(handoff.receipt(), Some(7));
        let retained = match handoff.payload().unwrap() {
            Payload::Signalling(b) => b.block.clone(),
            _ => panic!(),
        };
        handoff.physical_feedback(&mut mac, attempt, Disposition::Deferred).unwrap();
        assert_eq!(handoff.select_reserved(&mut mac), Err(FeedbackError::Busy));
        assert_eq!(
            match handoff.payload().unwrap() {
                Payload::Signalling(b) => &b.block,
                _ => panic!(),
            },
            &retained
        );
        let completion = handoff.physical_feedback(&mut mac, attempt, disposition).unwrap().unwrap();
        if disposition == Disposition::Complete {
            assert!(!completion.receipt_complete);
            assert_eq!(completion.receipt, None);
            assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 1);
            assert_eq!(mac.cancel_reserved(), Some(7));
        } else {
            assert_eq!(completion.receipt, Some(7));
            assert!(mac.reserved_tx.is_none());
        }
    }
}

#[test]
fn sds_sparse_references_support_all_values_and_refuse_atomically() {
    let mut sds = HandsetSds::new();
    let empty = BitView::new(&[], 0).unwrap();
    let send = |reference, destination| SdsEvent::Message {
        reference,
        destination: TetraAddress::issi(destination),
        protocol_id: 0x82,
        report_request: 1,
        data: empty,
    };
    for reference in [0, 1, 42, 128, 200, 253, 254, 255] {
        sds.push_event(send(reference, 555)).unwrap();
        sds.pop_action();
        assert_eq!(sds.outstanding(reference), Some(555));
    }
    let before = sds.status();
    assert_eq!(sds.push_event(send(2, 777)), Err(SdsError::Bits(BitError::Capacity)));
    assert_eq!(sds.status(), before);
    assert_eq!(sds.outstanding(2), None);
    sds.push_event(send(255, 0xff_ffff)).unwrap();
    sds.pop_action();
    assert_eq!(sds.outstanding(255), Some(0xff_ffff));
    assert!(sds.cancel(42));
    sds.push_event(send(2, 777)).unwrap();
    sds.pop_action();
    assert_eq!(sds.outstanding(2), Some(777));
    for reference in 0..=255 {
        sds.cancel(reference);
    }
    // Every on-air reference can be used without truncating the 8-bit key.
    for reference in 0..=255 {
        sds.push_event(send(reference, 555)).unwrap();
        sds.pop_action();
        assert!(sds.cancel(reference));
    }
}

#[test]
fn sds_report_burst_and_max_payload_retry_preserve_tracking() {
    let mut sds = HandsetSds::new();
    let data = UserData::Type4(PackedBits::from_view(BitView::new(&[0xff; 256], 2047).unwrap()).unwrap());
    sds.push_event(SdsEvent::Unitdata {
        destination: TetraAddress::issi(555),
        data: &data,
    })
    .unwrap();
    let Some(SdsAction::Uplink { sdu, .. }) = sds.pop_action() else {
        panic!()
    };
    assert_eq!(sdu.len(), 2096);
    assert_eq!(sdu.view().read(48, 32), Ok(u32::MAX));
    assert_eq!(sdu.view().read(2094, 2), Ok(2)); // Last data bit and zero terminator.
    let event = SdsEvent::Downlink {
        sdu: BitView::new(&[0x7a, 0x00, 0x04, 0x57, 0x81, 0xd8, 0x20, 0xc2, 0xaa, 0x80], 74).unwrap(),
        group: false,
    };
    sds.push_event(SdsEvent::Status {
        destination: TetraAddress::issi(555),
        status: 1,
    })
    .unwrap();
    assert_eq!(sds.push_event(event), Err(SdsError::OutputFull));
    sds.pop_action();
    sds.push_event(event).unwrap();
    assert_eq!(sds.status().queued_actions, 2);
    assert!(matches!(sds.pop_action(), Some(SdsAction::Message { reference: 42, data, .. }) if data.len() == 5));
    assert!(matches!(sds.pop_action(), Some(SdsAction::Uplink { .. })));
    assert!(sds.pop_action().is_none());
    let max_message = BitView::new(&[0xff; 253], 2023).unwrap();
    sds.push_event(SdsEvent::Message {
        destination: TetraAddress::issi(555),
        protocol_id: 0x82,
        reference: 7,
        report_request: 1,
        data: max_message,
    })
    .unwrap();
    let Some(SdsAction::Uplink { sdu, .. }) = sds.pop_action() else {
        panic!()
    };
    assert_eq!(sdu.len(), 2096);
    assert_eq!(sds.outstanding(7), Some(555));
    sds.push_event(SdsEvent::Status {
        destination: TetraAddress::issi(555),
        status: 1,
    })
    .unwrap();
    let report = SdsEvent::Downlink {
        sdu: BitView::new(&[0x7a, 0x00, 0x04, 0x57, 0x82, 0x08, 0x21, 0x80, 0x20, 0x70], 77).unwrap(),
        group: false,
    };
    assert_eq!(sds.push_event(report), Err(SdsError::OutputFull));
    assert_eq!(sds.outstanding(7), Some(555));
    sds.pop_action();
    sds.push_event(report).unwrap();
    assert_eq!(sds.outstanding(7), None);
    assert!(matches!(
        sds.pop_action(),
        Some(SdsAction::Report {
            reference: 7,
            status: 2,
            ..
        })
    ));
    assert!(matches!(sds.pop_action(), Some(SdsAction::Uplink { .. })));
    assert!(sds.pop_action().is_none());
}

#[test]
fn receive_only_veto_and_in_place_initialization_cover_all_profile_components() {
    let mut llc_storage = MaybeUninit::uninit();
    let llc = HandsetLlc::init_in_place(&mut llc_storage, LlcConfig { own_issi: 1 }).unwrap();
    let mut mac_storage = MaybeUninit::uninit();
    let mac = HandsetMac::init_in_place(&mut mac_storage);
    let mut mle_storage = MaybeUninit::uninit();
    let mle = HandsetMle::init_in_place(&mut mle_storage);
    let mut mm_storage = MaybeUninit::uninit();
    let mm = HandsetMm::init_in_place(
        &mut mm_storage,
        mm::Config {
            issi: 1,
            mcc: 238,
            mnc: 6,
            initial_la: 9,
        },
        &[],
    )
    .unwrap();
    let mut sds_storage = MaybeUninit::uninit();
    let sds = HandsetSds::init_in_place(&mut sds_storage);
    let mut ra = HandsetRandomAccess::new();
    let mut cmce = HandsetCmce::new();
    llc.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    mac.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    mle.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    mm.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    sds.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    ra.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    cmce.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    assert_eq!(mm.handle(mm::Event::Register), Err(mm::Error::ReceiveOnly));
    assert_eq!(mac.try_configure_uplane(true, true), Err(GrantError::ReceiveOnly));
    assert_eq!(
        mle.handle(
            policy(),
            MleEvent::Camp {
                carrier_hz: 400_000_000,
                register: true,
                candidates: &[]
            }
        ),
        Err(MleError::ReceiveOnly)
    );
    assert_eq!(
        sds.push_event(SdsEvent::Status {
            destination: TetraAddress::issi(1),
            status: 1
        }),
        Err(SdsError::ReceiveOnly)
    );
    llc.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 1,
            address: TetraAddress::issi(1),
            pdu: BitView::new(&[0x10, 0xa0], 13).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(llc.status().scheduled_acks, 0);
    assert!(matches!(llc.poll_action(), Some(LlcAction::Deliver { .. })));
    assert_eq!(ra.admission_mode(), AdmissionMode::ReceiveOnly);
    assert_eq!(
        ra.initiate_request(
            TdmaTime::default(),
            tetra_ms_core::random_access::AccessCode::A,
            &tetra_ms_core::random_access::RandomAccessParams {
                imm: 15,
                wt: 6,
                nu: 4,
                fl_factor: false,
                ts_ptr: 0,
                min_pdu_prio: 0,
                subscriber_class: None,
                gssi: None,
            },
            tetra_ms_core::random_access::AccessRequest {
                priority: 3,
                subscriber_classes: None,
                groups: &[]
            },
            false,
        ),
        Err(tetra_ms_core::random_access::RaFailure::ReceiveOnly)
    );
    assert_eq!(cmce.transmit_target(), None);
    // The pure full-SYNC parser stays policy-free with the handset aliases.
    let sync = mac::downlink::sync_metadata(BitView::new(&[0xa9, 0x79, 0x79, 0xda, 0x77, 0x00, 0x0d, 0x30], 60).unwrap()).unwrap();
    assert_eq!((sync.mle.mcc, sync.mle.mnc, sync.header.colour_code), (238, 6, 37));
    mac.adopt_sync(mac::downlink::sync(BitView::new(&[0xa9, 0x79, 0x79, 0xda], 31).unwrap()).unwrap());
    mle.handle(
        policy(),
        MleEvent::Sync(
            BitView::new(&[0xa9, 0x79, 0x79, 0xda, 0x77, 0x00, 0x0d, 0x30], 60)
                .unwrap()
                .window(31, 29)
                .unwrap(),
        ),
    )
    .unwrap();
    assert_eq!(mle.state().serving_cell.unwrap().mcc, 238);
    assert_eq!(mac.admission_mode(), AdmissionMode::ReceiveOnly);
}

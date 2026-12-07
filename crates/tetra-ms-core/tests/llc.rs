use tetra_ms_core::{llc::*, types::*};

fn core() -> LlcCore {
    LlcCore::new(LlcConfig { own_issi: 1 }).unwrap()
}

#[test]
fn outbound_fcs_roundtrips_without_leaking_checksum_bits_to_the_sdu() {
    for service in [Service::Acknowledged, Service::Unacknowledged] {
        let mut sender = core();
        let now = TdmaTime::default();
        let sdu = bits("101100011");
        sender
            .handle(
                now,
                &LlcEvent::Send(SendRequest {
                    command: 1,
                    address: TetraAddress::issi(1),
                    service,
                    fcs: true,
                    sdu: sdu.view(),
                }),
            )
            .unwrap();
        tick(&mut sender, now);
        let LlcAction::Transmit { pdu, .. } = sender.poll_action().unwrap() else {
            panic!("transmit");
        };
        assert_ne!(pdu.view().read(0, 4).unwrap() & 4, 0);
        let mut receiver = core();
        receiver
            .handle(
                now,
                &LlcEvent::Receive {
                    tag: 1,
                    address: TetraAddress::issi(1),
                    pdu: pdu.view(),
                },
            )
            .unwrap();
        assert!(matches!(receiver.poll_action(), Some(LlcAction::Deliver { sdu: received, fcs: true, .. }) if received == sdu));
        let mut damaged = pdu.clone();
        let last = damaged.len() - 1;
        let bit = damaged.view().read(last, 1).unwrap() ^ 1;
        damaged.view_mut().write(last, 1, bit).unwrap();
        assert_eq!(
            core().handle(
                now,
                &LlcEvent::Receive {
                    tag: 1,
                    address: TetraAddress::issi(1),
                    pdu: damaged.view()
                }
            ),
            Err(LlcError::InvalidFcs)
        );
    }
}

#[test]
fn fcs_capacity_is_checked_before_allocating_a_command() {
    let mut core = core();
    let mut payload = PackedBits::new();
    for _ in 0..MAX_PDU_BITS - 5 {
        payload.push(1, 0).unwrap();
    }
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Send(SendRequest {
                command: 1,
                address: TetraAddress::issi(1),
                service: Service::Acknowledged,
                fcs: true,
                sdu: payload.view(),
            })
        ),
        Err(LlcError::CapacityExceeded)
    );
    assert_eq!(core.status().pending, 0);
    assert_eq!(core.status().actions, 0);
}

#[test]
fn cancelling_one_command_preserves_other_commands_and_rejects_late_feedback() {
    let mut core = core();
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    send(&mut core, 2, 2, Service::Acknowledged).unwrap();
    tick(&mut core, TdmaTime::default());
    let mut receipts = Vec::new();
    while let Some(action) = core.poll_action() {
        if let LlcAction::Transmit {
            command,
            receipt: Some(receipt),
            ..
        } = action
        {
            receipts.push((command, receipt));
        }
    }
    let first = receipts.iter().find(|(command, _)| *command == 1).unwrap().1;
    let second = receipts.iter().find(|(command, _)| *command == 2).unwrap().1;
    assert_eq!(core.cancel_command(1), Some(Some(first)));
    assert_eq!(core.status().pending, 1);
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Transmission {
                receipt: first,
                feedback: TxFeedback::Transmitted
            }
        ),
        Err(LlcError::StaleReceipt)
    );
    assert_eq!(core.cancel_command(1), None);
    assert_eq!(core.cancel_pending(), Some((2, Some(second))));
}

#[test]
fn receive_only_delivers_acknowledged_data_without_automatic_ack_and_survives_reset() {
    use tetra_ms_core::admission::{AdmissionError, AdmissionMode};
    let mut core = core();
    core.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    assert_eq!(send(&mut core, 1, 1, Service::Acknowledged), Err(LlcError::ReceiveOnly));
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 9,
            address: TetraAddress::issi(1),
            pdu: bits("0001000010").view(),
        },
    )
    .unwrap();
    assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: 9, .. })));
    tick(&mut core, TdmaTime::default());
    assert_eq!(core.status().scheduled_acks, 0);
    assert!(core.poll_action().is_none());
    core.reset(LlcConfig { own_issi: 1 }).unwrap();
    assert_eq!(core.admission_mode(), AdmissionMode::ReceiveOnly);
    core.set_admission_mode(AdmissionMode::Active).unwrap();
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    assert_eq!(core.set_admission_mode(AdmissionMode::ReceiveOnly), Err(AdmissionError::Busy));
}

fn bits(text: &str) -> PackedBits {
    let mut result = PackedBits::new();
    for byte in text.bytes() {
        result.push(1, u32::from(byte - b'0')).unwrap();
    }
    result
}

fn send<const P: usize, const U: usize, const A: usize, const L: usize, const O: usize>(
    core: &mut LlcEngine<P, U, A, L, O>,
    command: u32,
    address: u32,
    service: Service,
) -> Result<(), LlcError> {
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Send(SendRequest {
            command,
            address: TetraAddress::issi(address),
            service,
            fcs: false,
            sdu: bits("00010").view(),
        }),
    )
}

fn tick<const P: usize, const U: usize, const A: usize, const L: usize, const O: usize>(
    core: &mut LlcEngine<P, U, A, L, O>,
    now: TdmaTime,
) {
    core.handle(now, &LlcEvent::Tick).unwrap();
}

fn receipt(action: LlcAction) -> Receipt {
    let LlcAction::Transmit {
        receipt: Some(receipt),
        pdu,
        ..
    } = action
    else {
        panic!("transmit");
    };
    assert_eq!(pdu, bits("0001000010"));
    receipt
}

fn feedback<const P: usize, const U: usize, const A: usize, const L: usize, const O: usize>(
    core: &mut LlcEngine<P, U, A, L, O>,
    now: TdmaTime,
    receipt: Receipt,
    feedback: TxFeedback,
) -> Result<(), LlcError> {
    core.handle(now, &LlcEvent::Transmission { receipt, feedback })
}

#[test]
fn golden_wire_encoding_and_early_ack_unblocks_stop_and_wait() {
    let mut core = core();
    assert_eq!(core.status(), LlcStatus::default());
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    send(&mut core, 2, 1, Service::Acknowledged).unwrap();
    tick(&mut core, TdmaTime::default());
    receipt(core.poll_action().unwrap());
    assert!(core.poll_action().is_none());
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 3,
            address: TetraAddress::issi(1),
            pdu: bits("00110").view(),
        },
    )
    .unwrap();
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Completed {
            command: 1,
            result: Completion::Acknowledged
        })
    );
    tick(&mut core, TdmaTime::default());
    let LlcAction::Transmit { pdu, command, .. } = core.poll_action().unwrap() else {
        panic!("transmit");
    };
    assert_eq!(command, 2);
    assert_eq!(pdu, bits("0001100010"));
}

#[test]
fn retry_waits_for_receipt_bounds_retries_and_rejects_stale_generations_across_wrap() {
    let mut core = core();
    let start = TdmaTime::from_int(-8);
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    tick(&mut core, start);
    let mut current = receipt(core.poll_action().unwrap());
    tick(&mut core, start.add_timeslots(100));
    assert!(core.poll_action().is_none());
    feedback(&mut core, start.add_timeslots(100), current, TxFeedback::Deferred).unwrap();
    tick(&mut core, start.add_timeslots(200));
    assert!(core.poll_action().is_none());
    let mut now = start.add_timeslots(200);
    for attempt in 0..=N252_RETRIES {
        feedback(
            &mut core,
            now,
            current,
            if attempt % 2 == 0 {
                TxFeedback::Transmitted
            } else {
                TxFeedback::Rejected
            },
        )
        .unwrap();
        assert_eq!(
            feedback(&mut core, now, current, TxFeedback::Transmitted),
            Err(LlcError::InvalidTransition)
        );
        tick(&mut core, now.add_timeslots(T251_SLOTS - 1));
        assert!(core.poll_action().is_none());
        now = now.add_timeslots(T251_SLOTS);
        tick(&mut core, now);
        if attempt < N252_RETRIES {
            let next = receipt(core.poll_action().unwrap());
            assert_ne!(next, current);
            assert_eq!(
                feedback(&mut core, now, current, TxFeedback::Transmitted),
                Err(LlcError::StaleReceipt)
            );
            current = next;
        }
    }
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Completed {
            command: 1,
            result: Completion::RetryExhausted
        })
    );
    assert_eq!(core.status().pending, 0);
    assert_eq!(
        feedback(&mut core, now, current, TxFeedback::Transmitted),
        Err(LlcError::StaleReceipt)
    );
}

#[test]
fn ack_piggyback_and_traffic_auto_ack_match_original_bits_and_slot() {
    let mut core = core();
    let now = TdmaTime::default();
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 4,
            address: TetraAddress::issi(1),
            pdu: bits("00011101").view(),
        },
    )
    .unwrap();
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Deliver {
            tag: 4,
            service: Service::Acknowledged,
            fcs: false,
            sdu: bits("101"),
        })
    );
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    let LlcAction::Transmit { pdu, .. } = core.poll_action().unwrap() else {
        panic!("transmit");
    };
    assert_eq!(pdu, bits("00001000010"));
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 5,
            address: TetraAddress::issi(1),
            pdu: bits("00011101").view(),
        },
    )
    .unwrap();
    core.poll_action();
    tick(&mut core, now);
    let LlcAction::Transmit {
        pdu, ack_slot, receipt, ..
    } = core.poll_action().unwrap()
    else {
        panic!("ack");
    };
    assert_eq!(pdu, bits("00111"));
    assert_eq!(ack_slot, Some(3)); // Original LLC uses downlink time minus two.
    assert_eq!(receipt, None);
}

#[test]
fn queues_fail_explicitly_without_mutation_and_resume_after_draining() {
    let mut core = core();
    for command in 0..PENDING_CAPACITY {
        send(&mut core, u32::from(command), 1, Service::Acknowledged).unwrap();
    }
    let full = core.status();
    assert_eq!(send(&mut core, 20, 1, Service::Acknowledged), Err(LlcError::QueueFull));
    assert_eq!(send(&mut core, 0, 1, Service::Acknowledged), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), full);
    for command in 100..100 + UDATA_CAPACITY {
        send(&mut core, u32::from(command), 2, Service::Unacknowledged).unwrap();
    }
    assert_eq!(send(&mut core, 200, 1, Service::Unacknowledged), Err(LlcError::QueueFull));
    for tag in 0..ACK_CAPACITY {
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: u32::from(tag),
                address: TetraAddress::issi(1),
                pdu: bits("00010").view(),
            },
        )
        .unwrap();
        core.poll_action();
    }
    let full = core.status();
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: 99,
                address: TetraAddress::issi(1),
                pdu: bits("00010").view(),
            }
        ),
        Err(LlcError::QueueFull)
    );
    assert_eq!(core.status(), full);
    tick(&mut core, TdmaTime::default());
    let mut count = 0;
    while core.poll_action().is_some() {
        count += 1;
    }
    assert_eq!(count, 1 + ACK_CAPACITY + UDATA_CAPACITY);
    assert_eq!(core.status().scheduled_acks, 0);
}

#[test]
fn action_queue_saturation_is_atomic() {
    let mut core = core();
    for tag in 0..ACTION_CAPACITY {
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: u32::from(tag),
                address: TetraAddress::issi(1),
                pdu: bits("00101").view(),
            },
        )
        .unwrap();
    }
    let before = core.status();
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: 99,
                address: TetraAddress::issi(1),
                pdu: bits("00101").view(),
            }
        ),
        Err(LlcError::QueueFull)
    );
    assert_eq!(core.status(), before);
    core.poll_action();
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 99,
            address: TetraAddress::issi(1),
            pdu: bits("00101").view(),
        },
    )
    .unwrap();
}

#[test]
fn invalid_input_reset_and_link_capacity() {
    assert!(matches!(LlcCore::new(LlcConfig { own_issi: 0 }), Err(LlcError::InvalidIdentity)));
    let mut core = core();
    assert_eq!(
        core.handle(
            TdmaTime {
                t: 0,
                ..TdmaTime::default()
            },
            &LlcEvent::Tick
        ),
        Err(LlcError::InvalidTime)
    );
    for (pdu, error) in [
        ("000", LlcError::TruncatedPdu),
        ("0000", LlcError::TruncatedPdu),
        ("0001", LlcError::TruncatedPdu),
        ("0011", LlcError::TruncatedPdu),
        ("1000", LlcError::UnsupportedPdu(8)),
        ("0101", LlcError::TruncatedPdu),
    ] {
        assert_eq!(
            core.handle(
                TdmaTime::default(),
                &LlcEvent::Receive {
                    tag: 0,
                    address: TetraAddress::issi(1),
                    pdu: bits(pdu).view(),
                }
            ),
            Err(error)
        );
        assert_eq!(core.status(), LlcStatus::default());
    }
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    tick(&mut core, TdmaTime::default());
    let old = receipt(core.poll_action().unwrap());
    core.reset(LlcConfig { own_issi: 2 }).unwrap();
    assert_eq!(core.status(), LlcStatus::default());
    assert_eq!(
        feedback(&mut core, TdmaTime::default(), old, TxFeedback::Transmitted),
        Err(LlcError::StaleReceipt)
    );
    for ssi in 1..=u32::from(LINK_CAPACITY) {
        send(&mut core, ssi, ssi, Service::Acknowledged).unwrap();
        tick(&mut core, TdmaTime::default());
        core.poll_action();
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: 0,
                address: TetraAddress::issi(ssi),
                pdu: bits("00110").view(),
            },
        )
        .unwrap();
        core.poll_action();
    }
    assert_eq!(send(&mut core, 20, 20, Service::Acknowledged), Err(LlcError::CapacityExceeded));
    assert_eq!(core.status().pending, 0);
}

#[test]
fn oversized_input_does_not_consume_a_sequence_or_pending_ack() {
    let mut core = core();
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("00010").view(),
        },
    )
    .unwrap();
    core.poll_action();
    let before = core.status();
    let mut large = PackedBits::new();
    for _ in 0..MAX_PDU_BITS / 32 {
        large.push(32, 0).unwrap();
    }
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Send(SendRequest {
                command: 1,
                address: TetraAddress::issi(1),
                service: Service::Acknowledged,
                fcs: false,
                sdu: large.view(),
            })
        ),
        Err(LlcError::CapacityExceeded)
    );
    assert_eq!(core.status(), before);
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    tick(&mut core, TdmaTime::default());
    let Some(LlcAction::Transmit { pdu, receipt: Some(_), .. }) = core.poll_action() else {
        panic!("transmit")
    };
    assert_eq!(pdu, bits("00000000010"));
}

#[test]
fn receive_capacity_counts_the_header_as_well_as_the_sdu() {
    let mut core = core();
    let bytes = [0x20; MAX_PDU_BITS as usize / 8 + 1]; // BL-UDATA, no FCS.
    let before = core.status();
    assert_eq!(
        core.handle(
            TdmaTime::default(),
            &LlcEvent::Receive {
                tag: 0,
                address: TetraAddress::issi(1),
                pdu: BitView::new(&bytes, MAX_PDU_BITS + 1).unwrap(),
            }
        ),
        Err(LlcError::CapacityExceeded)
    );
    assert_eq!(core.status(), before);
    core.handle(
        TdmaTime::default(),
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: BitView::new(&bytes, MAX_PDU_BITS).unwrap(),
        },
    )
    .unwrap();
    let Some(LlcAction::Deliver { sdu, .. }) = core.poll_action() else {
        panic!("deliver")
    };
    assert_eq!(sdu.len(), MAX_PDU_BITS - 4);
}

#[test]
fn identical_sequences_are_deterministic() {
    let mut first = core();
    let mut second = core();
    for command in 0..PENDING_CAPACITY {
        send(&mut first, u32::from(command), 1, Service::Acknowledged).unwrap();
        send(&mut second, u32::from(command), 1, Service::Acknowledged).unwrap();
    }

    for slots in 0..100 {
        let now = TdmaTime::from_int(slots);
        tick(&mut first, now);
        tick(&mut second, now);
        assert_eq!(first.status(), second.status());
        while let Some(action) = first.poll_action() {
            assert_eq!(second.poll_action(), Some(action));
        }
        assert!(second.poll_action().is_none());
    }
}

#[test]
fn caller_owned_initialization_and_reset_do_not_need_a_second_core() {
    let mut storage = core::mem::MaybeUninit::<LlcCore>::uninit();
    assert!(matches!(
        LlcCore::init_in_place(&mut storage, LlcConfig { own_issi: 0 }),
        Err(LlcError::InvalidIdentity)
    ));
    let core = LlcCore::init_in_place(&mut storage, LlcConfig { own_issi: 1 }).unwrap();
    assert_eq!(core.status(), LlcStatus::default());
    send(core, 1, 1, Service::Acknowledged).unwrap();
    tick(core, TdmaTime::default());
    receipt(core.poll_action().unwrap());
    let address = core as *const LlcCore;
    core.reset(LlcConfig { own_issi: 1 }).unwrap();
    assert_eq!(core as *const LlcCore, address);
    assert_eq!(core.status(), LlcStatus::default());
}

type BoundedLlc = LlcEngine<2, 2, 2, 2, 6>;

fn bounded_core() -> BoundedLlc {
    BoundedLlc::new(LlcConfig { own_issi: 1 }).unwrap()
}

#[test]
fn bounded_tick_reserves_the_complete_six_action_burst_and_retry_is_atomic() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    send(&mut core, 10, 1, Service::Acknowledged).unwrap();
    send(&mut core, 11, 2, Service::Acknowledged).unwrap();
    send(&mut core, 20, 3, Service::Unacknowledged).unwrap();
    send(&mut core, 21, 4, Service::Unacknowledged).unwrap();
    for (tag, pdu) in [(0, "0001000010"), (1, "0001100010")] {
        core.handle(
            now,
            &LlcEvent::Receive {
                tag,
                address: TetraAddress::issi(1),
                pdu: bits(pdu).view(),
            },
        )
        .unwrap();
    }
    for tag in 2..6 {
        core.handle(
            now,
            &LlcEvent::Receive {
                tag,
                address: TetraAddress::issi(1),
                pdu: bits("00101").view(),
            },
        )
        .unwrap();
    }
    let full = core.status();
    assert_eq!((full.pending, full.unacknowledged, full.scheduled_acks, full.actions), (2, 2, 2, 6));
    assert_eq!(core.handle(now, &LlcEvent::Tick), Err(LlcError::QueueFull));
    assert_eq!(core.status(), full);
    assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: 0, .. })));
    let partially_drained = core.status();
    assert_eq!(core.handle(now, &LlcEvent::Tick), Err(LlcError::QueueFull));
    assert_eq!(core.status(), partially_drained);
    for tag in 1..6 {
        assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: actual, .. }) if actual == tag));
    }

    tick(&mut core, now);
    assert_eq!(core.status().actions, 6);
    let mut receipts = [Receipt { epoch: 1, sequence: 0 }; 2];
    for (index, command) in [10, 11].into_iter().enumerate() {
        let Some(LlcAction::Transmit {
            command: actual,
            address,
            receipt: Some(current),
            pdu,
            ..
        }) = core.poll_action()
        else {
            panic!("acknowledged transmit")
        };
        assert_eq!(actual, command);
        assert_eq!(address, TetraAddress::issi(index as u32 + 1));
        assert_eq!(pdu, bits("0001000010"));
        assert_eq!(
            current,
            Receipt {
                epoch: 1,
                sequence: index as u32 + 1
            }
        );
        receipts[index] = current;
    }
    for expected in ["00110", "00111"] {
        let Some(LlcAction::Transmit {
            receipt, ack_slot, pdu, ..
        }) = core.poll_action()
        else {
            panic!("automatic ack")
        };
        assert_eq!(receipt, None);
        assert_eq!(ack_slot, Some(now.add_timeslots(-2).t));
        assert_eq!(pdu, bits(expected));
    }
    for command in [20, 21] {
        let Some(LlcAction::Transmit {
            command: actual,
            receipt,
            ack_slot,
            pdu,
            ..
        }) = core.poll_action()
        else {
            panic!("unacknowledged transmit")
        };
        assert_eq!(actual, command);
        assert_eq!((receipt, ack_slot), (None, None));
        assert_eq!(pdu, bits("001000010"));
    }
    assert!(core.poll_action().is_none());
    let waiting = core.status();
    tick(&mut core, now.add_timeslots(100));
    assert_eq!(core.status(), waiting);
    for current in receipts {
        feedback(&mut core, now.add_timeslots(100), current, TxFeedback::Deferred).unwrap();
    }
    assert_eq!(core.status(), waiting);
    let sent_at = now.add_timeslots(200);
    tick(&mut core, sent_at);
    assert!(core.poll_action().is_none());
    feedback(&mut core, sent_at, receipts[0], TxFeedback::Transmitted).unwrap();
    feedback(&mut core, sent_at, receipts[1], TxFeedback::Rejected).unwrap();
    tick(&mut core, sent_at.add_timeslots(T251_SLOTS - 1));
    assert!(core.poll_action().is_none());
    let retry_at = sent_at.add_timeslots(T251_SLOTS);
    tick(&mut core, retry_at);
    for (index, old) in receipts.into_iter().enumerate() {
        let current = receipt(core.poll_action().unwrap());
        assert_eq!(
            current,
            Receipt {
                epoch: old.epoch,
                sequence: index as u32 + 3
            }
        );
        assert_eq!(
            feedback(&mut core, retry_at, old, TxFeedback::Transmitted),
            Err(LlcError::StaleReceipt)
        );
    }
    assert!(core.poll_action().is_none());
    tick(&mut core, retry_at);
    assert!(core.poll_action().is_none());
}

#[test]
fn bounded_receive_reserves_completion_delivery_and_ack_before_mutating() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    send(&mut core, 10, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    let old = receipt(core.poll_action().unwrap());
    for tag in 0..5 {
        core.handle(
            now,
            &LlcEvent::Receive {
                tag,
                address: TetraAddress::issi(1),
                pdu: bits("00101").view(),
            },
        )
        .unwrap();
    }
    let combined = bits("00000101");
    let event = LlcEvent::Receive {
        tag: 9,
        address: TetraAddress::issi(1),
        pdu: combined.view(),
    };
    let before = core.status();
    assert_eq!(core.handle(now, &event), Err(LlcError::QueueFull));
    assert_eq!(core.status(), before);
    feedback(&mut core, now, old, TxFeedback::Deferred).unwrap();
    assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: 0, .. })));
    core.handle(now, &event).unwrap();
    assert_eq!(
        (core.status().pending, core.status().scheduled_acks, core.status().ignored_acks),
        (0, 1, 0)
    );
    assert_eq!(feedback(&mut core, now, old, TxFeedback::Transmitted), Err(LlcError::StaleReceipt));
    for tag in 1..5 {
        assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: actual, .. }) if actual == tag));
    }
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Completed {
            command: 10,
            result: Completion::Acknowledged
        })
    );
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Deliver {
            tag: 9,
            service: Service::Acknowledged,
            fcs: false,
            sdu: bits("01")
        })
    );
    tick(&mut core, now);
    let Some(LlcAction::Transmit {
        pdu, ack_slot: Some(_), ..
    }) = core.poll_action()
    else {
        panic!("automatic ack")
    };
    assert_eq!(pdu, bits("00111"));
    assert!(core.poll_action().is_none());
}

#[test]
fn bounded_pending_exhaustion_does_not_consume_ns_or_piggyback_ack() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    send(&mut core, 2, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    receipt(core.poll_action().unwrap());
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("0001100010").view(),
        },
    )
    .unwrap();
    core.poll_action();
    let full = core.status();
    assert_eq!(send(&mut core, 3, 1, Service::Acknowledged), Err(LlcError::QueueFull));
    assert_eq!(core.status(), full);
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("00110").view(),
        },
    )
    .unwrap();
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Completed {
            command: 1,
            result: Completion::Acknowledged
        })
    );
    send(&mut core, 3, 1, Service::Acknowledged).unwrap();
    assert_eq!(core.status().scheduled_acks, 0);
    tick(&mut core, now);
    let Some(LlcAction::Transmit { command: 2, pdu, .. }) = core.poll_action() else {
        panic!("second command")
    };
    assert_eq!(pdu, bits("0001100010"));
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("00111").view(),
        },
    )
    .unwrap();
    core.poll_action();
    tick(&mut core, now);
    let Some(LlcAction::Transmit {
        command: 3,
        receipt: Some(current),
        pdu,
        ..
    }) = core.poll_action()
    else {
        panic!("retried command")
    };
    assert_eq!(pdu, bits("00001000010"));
    assert_eq!(current.sequence, 3);
    assert!(core.poll_action().is_none());
}

#[test]
fn bounded_udata_and_ack_exhaustion_resume_without_duplicate_output() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    send(&mut core, 1, 1, Service::Unacknowledged).unwrap();
    send(&mut core, 2, 1, Service::Unacknowledged).unwrap();
    let full = core.status();
    assert_eq!(send(&mut core, 3, 1, Service::Unacknowledged), Err(LlcError::QueueFull));
    assert_eq!(core.status(), full);
    let downlink = bits("0001000010");
    for tag in 0..2 {
        core.handle(
            now,
            &LlcEvent::Receive {
                tag,
                address: TetraAddress::issi(1),
                pdu: downlink.view(),
            },
        )
        .unwrap();
        core.poll_action();
    }
    let event = LlcEvent::Receive {
        tag: 2,
        address: TetraAddress::issi(1),
        pdu: downlink.view(),
    };
    let full = core.status();
    assert_eq!(core.handle(now, &event), Err(LlcError::QueueFull));
    assert_eq!(core.status(), full);
    tick(&mut core, now);
    for _ in 0..2 {
        assert!(matches!(core.poll_action(), Some(LlcAction::Transmit { ack_slot: Some(_), .. })));
    }
    for command in 1..=2 {
        assert!(matches!(
            core.poll_action(),
            Some(LlcAction::Transmit { command: actual, ack_slot: None, receipt: None, .. }) if actual == command
        ));
    }
    assert!(core.poll_action().is_none());
    send(&mut core, 3, 1, Service::Unacknowledged).unwrap();
    core.handle(now, &event).unwrap();
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Deliver {
            tag: 2,
            service: Service::Acknowledged,
            fcs: false,
            sdu: bits("00010")
        })
    );
    tick(&mut core, now);
    assert!(matches!(core.poll_action(), Some(LlcAction::Transmit { ack_slot: Some(_), .. })));
    assert!(matches!(
        core.poll_action(),
        Some(LlcAction::Transmit {
            command: 3,
            ack_slot: None,
            ..
        })
    ));
    assert!(core.poll_action().is_none());
}

#[test]
fn bounded_link_exhaustion_is_atomic_and_reset_invalidates_receipts_in_place() {
    use tetra_ms_core::admission::AdmissionMode;
    let mut storage = core::mem::MaybeUninit::<BoundedLlc>::uninit();
    let core = BoundedLlc::init_in_place(&mut storage, LlcConfig { own_issi: 1 }).unwrap();
    let address = core as *const BoundedLlc;
    let now = TdmaTime::default();
    for peer in 1..=2 {
        send(core, peer, peer, Service::Acknowledged).unwrap();
        tick(core, now);
        receipt(core.poll_action().unwrap());
        core.handle(
            now,
            &LlcEvent::Receive {
                tag: 0,
                address: TetraAddress::issi(peer),
                pdu: bits("00110").view(),
            },
        )
        .unwrap();
        core.poll_action();
    }
    let full = core.status();
    assert_eq!(send(core, 3, 3, Service::Acknowledged), Err(LlcError::CapacityExceeded));
    assert_eq!(core.status(), full);
    send(core, 4, 1, Service::Acknowledged).unwrap();
    tick(core, now);
    let Some(LlcAction::Transmit {
        receipt: Some(old), pdu, ..
    }) = core.poll_action()
    else {
        panic!("existing link")
    };
    assert_eq!(pdu, bits("0001100010"));
    assert_eq!(old.sequence, 3);
    core.reset(LlcConfig { own_issi: 1 }).unwrap();
    assert_eq!(core as *const BoundedLlc, address);
    send(core, 3, 3, Service::Acknowledged).unwrap();
    tick(core, now);
    let current = receipt(core.poll_action().unwrap());
    assert_eq!(
        current,
        Receipt {
            epoch: old.epoch + 1,
            sequence: 1
        }
    );
    assert_eq!(feedback(core, now, old, TxFeedback::Transmitted), Err(LlcError::StaleReceipt));
    core.reset(LlcConfig { own_issi: 1 }).unwrap();
    core.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    core.reset(LlcConfig { own_issi: 1 }).unwrap();
    assert_eq!(core.admission_mode(), AdmissionMode::ReceiveOnly);
    assert_eq!(send(core, 5, 1, Service::Acknowledged), Err(LlcError::ReceiveOnly));
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 9,
            address: TetraAddress::issi(1),
            pdu: bits("0001000010").view(),
        },
    )
    .unwrap();
    assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: 9, .. })));
    tick(core, now);
    assert!(core.poll_action().is_none());
    assert_eq!(core.status().scheduled_acks, 0);
}

#[test]
fn bounded_storage_preserves_full_2688_bit_wire_pdus() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    let bytes = [0x20; MAX_PDU_BITS as usize / 8 + 1];
    let full = BitView::new(&bytes, MAX_PDU_BITS).unwrap();
    let oversized = BitView::new(&bytes, MAX_PDU_BITS + 1).unwrap();
    let before = core.status();
    assert_eq!(
        core.handle(
            now,
            &LlcEvent::Receive {
                tag: 0,
                address: TetraAddress::issi(1),
                pdu: oversized
            }
        ),
        Err(LlcError::CapacityExceeded)
    );
    assert_eq!(core.status(), before);
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 1,
            address: TetraAddress::issi(1),
            pdu: full,
        },
    )
    .unwrap();
    assert_eq!(
        core.poll_action(),
        Some(LlcAction::Deliver {
            tag: 1,
            service: Service::Unacknowledged,
            fcs: false,
            sdu: PackedBits::from_view(full.window(4, MAX_PDU_BITS - 4).unwrap()).unwrap(),
        })
    );
    for (command, service, header) in [(1, Service::Acknowledged, 5), (2, Service::Unacknowledged, 4)] {
        let send_event = |sdu| {
            LlcEvent::Send(SendRequest {
                command,
                address: TetraAddress::issi(1),
                service,
                fcs: false,
                sdu,
            })
        };
        let before = core.status();
        assert_eq!(
            core.handle(now, &send_event(full.window(0, MAX_PDU_BITS - header + 1).unwrap())),
            Err(LlcError::CapacityExceeded)
        );
        assert_eq!(core.status(), before);
        let sdu = full.window(0, MAX_PDU_BITS - header).unwrap();
        core.handle(now, &send_event(sdu)).unwrap();
        tick(&mut core, now);
        let Some(LlcAction::Transmit { pdu, .. }) = core.poll_action() else {
            panic!("maximum wire PDU")
        };
        assert_eq!(pdu.len(), MAX_PDU_BITS);
        assert_eq!(pdu.view().read(0, 4).unwrap(), if service == Service::Acknowledged { 1 } else { 2 });
        if service == Service::Acknowledged {
            assert_eq!(pdu.view().read(4, 1).unwrap(), 0);
        }
        assert_eq!(
            PackedBits::from_view(pdu.view().window(header, MAX_PDU_BITS - header).unwrap()).unwrap(),
            PackedBits::from_view(sdu).unwrap()
        );
    }
    assert!(core.poll_action().is_none());
}

#[test]
fn bounded_cancellation_accounts_for_each_command_without_reusing_receipts() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    let config = LlcConfig { own_issi: 1 };
    send(&mut core, 10, 1, Service::Acknowledged).unwrap();
    send(&mut core, 11, 2, Service::Acknowledged).unwrap();
    send(&mut core, 0, 1, Service::Unacknowledged).unwrap();
    send(&mut core, 21, 1, Service::Unacknowledged).unwrap();
    for tag in 0..2 {
        core.handle(
            now,
            &LlcEvent::Receive {
                tag,
                address: TetraAddress::issi(1),
                pdu: bits("00010").view(),
            },
        )
        .unwrap();
        core.poll_action();
    }
    let before = core.status();
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), before);
    tick(&mut core, now);
    let before = core.status();
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), before);

    let first = Receipt { epoch: 1, sequence: 1 };
    assert_eq!(core.cancel_pending(), Some((10, Some(first))));
    assert_eq!(core.status().actions, 5);
    assert_eq!(
        feedback(&mut core, now, first, TxFeedback::Transmitted),
        Err(LlcError::StaleReceipt)
    );
    let second = Receipt { epoch: 1, sequence: 2 };
    assert_eq!(core.cancel_pending(), Some((11, Some(second))));
    send(&mut core, 10, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    let reused_command = Receipt { epoch: 1, sequence: 3 };
    assert_eq!(core.cancel_pending(), Some((10, Some(reused_command))));
    assert_eq!(feedback(&mut core, now, second, TxFeedback::Rejected), Err(LlcError::StaleReceipt));
    assert_eq!(
        feedback(&mut core, now, reused_command, TxFeedback::Deferred),
        Err(LlcError::StaleReceipt)
    );
    assert_eq!(core.cancel_pending(), Some((0, None)));
    assert_eq!(core.cancel_pending(), Some((21, None)));
    assert_eq!(core.cancel_pending(), None);
    assert_eq!(core.status().actions, 2);
    let before = core.status();
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), before);
    for _ in 0..2 {
        let Some(LlcAction::Transmit {
            command: 0,
            ack_slot: Some(_),
            pdu,
            ..
        }) = core.poll_action()
        else {
            panic!("automatic ACK must not be cancelled")
        };
        assert_eq!(pdu, bits("00110"));
    }
    core.try_reset(config).unwrap();
    assert_eq!(core.status(), LlcStatus::default());
    send(&mut core, 10, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    let current = receipt(core.poll_action().unwrap());
    assert_eq!(current, Receipt { epoch: 2, sequence: 1 });
    assert_eq!(
        feedback(&mut core, now, first, TxFeedback::Transmitted),
        Err(LlcError::StaleReceipt)
    );
}

#[test]
fn cancellation_includes_unissued_unitdata_and_unpolled_completion_actions() {
    let mut core = bounded_core();
    let now = TdmaTime::default();
    let config = LlcConfig { own_issi: 1 };
    send(&mut core, 1, 1, Service::Acknowledged).unwrap();
    send(&mut core, 2, 1, Service::Acknowledged).unwrap();
    send(&mut core, 3, 1, Service::Unacknowledged).unwrap();
    assert_eq!(core.cancel_pending(), Some((1, None)));
    assert_eq!(core.cancel_pending(), Some((2, None)));
    assert_eq!(core.cancel_pending(), Some((3, None)));
    assert_eq!(core.cancel_pending(), None);
    core.try_reset(config).unwrap();

    send(&mut core, 4, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("00110").view(),
        },
    )
    .unwrap();
    assert_eq!((core.status().pending, core.status().actions), (0, 2));
    let before = core.status();
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), before);
    assert_eq!(core.cancel_pending(), Some((4, Some(Receipt { epoch: 2, sequence: 1 }))));
    assert!(core.poll_action().is_none());
    assert_eq!(core.cancel_pending(), None);

    send(&mut core, 5, 1, Service::Acknowledged).unwrap();
    tick(&mut core, now);
    let Some(LlcAction::Transmit {
        receipt: Some(current), ..
    }) = core.poll_action()
    else {
        panic!("transmission")
    };
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 0,
            address: TetraAddress::issi(1),
            pdu: bits("00111").view(),
        },
    )
    .unwrap();
    assert_eq!(core.cancel_pending(), Some((5, None)));
    assert!(core.poll_action().is_none());
    assert_eq!(
        feedback(&mut core, now, current, TxFeedback::Transmitted),
        Err(LlcError::StaleReceipt)
    );
    core.handle(
        now,
        &LlcEvent::Receive {
            tag: 9,
            address: TetraAddress::issi(1),
            pdu: bits("0001000010").view(),
        },
    )
    .unwrap();
    assert_eq!(core.cancel_pending(), None);
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert!(matches!(core.poll_action(), Some(LlcAction::Deliver { tag: 9, .. })));
    let before = core.status();
    assert_eq!(core.try_reset(config), Err(LlcError::ReceiptBusy));
    assert_eq!(core.status(), before);
    tick(&mut core, now);
    assert!(matches!(core.poll_action(), Some(LlcAction::Transmit { ack_slot: Some(_), .. })));
    core.try_reset(config).unwrap();
}

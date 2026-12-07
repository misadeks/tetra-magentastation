use super::tests::{ms_umac, ms_umac_physical, ongoing_a_assign, tma_stealing_req, tma_uplink_req, umac_cfg, umac_with_queued_priority};
use super::*;
use crate::{lmac::lmac_ms::LmacMs, phy::phy_ms::PhyMs};
use std::sync::{Arc, Mutex};
use tetra_pdus::phy::traits::rxtx_dev::{RxSlotBits, RxTxDev, RxTxDevError, TxSlotBits};
use tetra_saps::tpc::TpcTxTuneReq;

#[derive(Default)]
struct MockTransportState {
    bursts: Vec<Vec<u8>>,
    fail: bool,
    frontier: Option<TdmaTime>,
    recovered: Option<TdmaTime>,
}

struct MockTransport(Arc<Mutex<MockTransportState>>);

impl RxTxDev for MockTransport {
    fn rxtx_timeslot(&mut self, slots: &[TxSlotBits]) -> Result<Vec<Option<RxSlotBits<'_>>>, RxTxDevError> {
        let mut state = self.0.lock().unwrap();
        state.bursts.extend(slots.iter().filter_map(|slot| slot.slot.map(<[u8]>::to_vec)));
        if state.fail {
            Err(RxTxDevError::RxReadError)
        } else {
            Ok(state
                .recovered
                .map(|time| {
                    Some(RxSlotBits {
                        time,
                        ..Default::default()
                    })
                })
                .into_iter()
                .collect())
        }
    }

    fn tx_air_time(&self) -> Option<TdmaTime> {
        self.0.lock().unwrap().frontier
    }

    fn set_tx_frequency(&mut self, _: f64) -> Result<(), RxTxDevError> {
        Ok(())
    }
}

struct PhysicalFixture {
    umac: UmacMs,
    lmac: LmacMs,
    phy: PhyMs<MockTransport>,
    queue: MessageQueue,
    state: Arc<Mutex<MockTransportState>>,
    reporter: TxReporter,
    attempt: tetra_ms_core::physical::AttemptId,
}

impl PhysicalFixture {
    fn new(ready: bool) -> Self {
        Self::with_policy(ready, CompletionPolicy::Physical)
    }

    fn with_policy(ready: bool, policy: CompletionPolicy) -> Self {
        let mut umac = match policy {
            CompletionPolicy::Physical => ms_umac_physical(),
            CompletionPolicy::LegacyGeneration => ms_umac(),
        };
        let reporter = TxReporter::new();
        umac.pending_fragment = Some(UplinkFragment {
            remainder: pack(&BitBuffer::from_bitstr("1010101")).unwrap(),
            scrambling_code: 123,
            end_kind: FragEndKind::MacEndHu,
            tx_reporter: umac.track_reporter(Some(reporter.clone())).unwrap(),
        });
        let mut queue = MessageQueue::new();
        umac.emit_fragment_end_core(
            &mut queue,
            Some(Grant {
                next_opportunity: true,
                capacity: GrantCapacity::FirstSubslot,
            }),
        );
        let attempt = umac.physical_handoff.attempt().unwrap();
        assert!(!reporter.is_transmitted() && !reporter.is_discarded());
        let mut lmac = LmacMs::new(umac.config.clone());
        let request = queue.pop_front().unwrap();
        lmac.rx_prim(&mut queue, request);
        let state = Arc::new(Mutex::new(MockTransportState::default()));
        let mut phy = PhyMs::new(umac.config.clone(), MockTransport(state.clone()));
        if ready {
            phy.rx_prim(
                &mut queue,
                SapMsg {
                    sap: Sap::TpcSap,
                    src: TetraEntity::Lmac,
                    dest: TetraEntity::Phy,
                    msg: SapMsgInner::TpcTxTuneReq(TpcTxTuneReq { carrier_hz: 400_000_000 }),
                },
            );
        }
        let request = queue.pop_front().unwrap();
        phy.rx_prim(&mut queue, request);
        Self {
            umac,
            lmac,
            phy,
            queue,
            state,
            reporter,
            attempt,
        }
    }

    fn return_feedback(&mut self) {
        while let Some(message) = self.queue.pop_front() {
            match message.dest {
                TetraEntity::Lmac => self.lmac.rx_prim(&mut self.queue, message),
                TetraEntity::Umac => self.umac.rx_prim(&mut self.queue, message),
                _ => panic!("unexpected mock feedback destination"),
            }
        }
    }
}

#[test]
fn physical_ready_transport_closes_only_on_explicit_mock_completion() {
    let mut fixture = PhysicalFixture::new(true);
    fixture
        .umac
        .apply_generation_feedback(GenerationFeedback { attempt: fixture.attempt });
    assert!(
        fixture.umac.physical_handoff.payload().is_some(),
        "strict policy ignores legacy generation feedback"
    );
    fixture.phy.drive_rx(&mut fixture.queue);
    assert_eq!(fixture.state.lock().unwrap().bursts.len(), 1);
    fixture.return_feedback();
    assert!(!fixture.reporter.is_transmitted() && !fixture.reporter.is_discarded());
    assert!(fixture.umac.physical_handoff.payload().is_some());
    assert_eq!(
        fixture.umac.physical_handoff.select_traffic(&mut fixture.umac.mac),
        Err(FeedbackError::Busy)
    );
    fixture
        .phy
        .physical_feedback(&mut fixture.queue, fixture.attempt, Disposition::Complete)
        .unwrap();
    fixture.return_feedback();
    assert!(fixture.reporter.is_transmitted());
    assert!(fixture.umac.physical_handoff.payload().is_none());
    assert!(fixture.umac.tx_reporters.is_empty());
}

#[test]
fn cancellation_drops_only_its_queued_uplink_and_retains_other_requests() {
    let mut umac = ms_umac();
    umac.scrambling_code = Some(123);
    let first = TxReporter::new();
    let second = TxReporter::new();
    let mut queue = MessageQueue::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&first, &"1".repeat(100)));
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&second, "101"));
    let second_handle = umac.next_tx_reporter;
    first.request_cancel();
    umac.cancel_requested_uplinks();
    assert!(first.cancellation_requested() && !first.is_transmitted());
    assert!(!second.is_discarded() && !second.is_transmitted());
    assert_eq!(umac.tx_reporters.len(), 1);
    assert!(umac.tx_reporters.contains_key(&second_handle));
    assert!(
        umac.pending_uplink
            .as_ref()
            .is_none_or(|pending| pending.tx_reporter == Some(second_handle))
    );
    assert!(
        umac.pending_fragment
            .as_ref()
            .is_none_or(|fragment| fragment.tx_reporter == Some(second_handle))
    );
    while let Some(queued) = umac.uplink_queue.pop_front() {
        assert_eq!(queued.pending.tx_reporter, Some(second_handle));
    }
}

#[test]
fn cancellation_of_offered_work_waits_for_physical_outcome_without_claiming_emission() {
    let mut fixture = PhysicalFixture::new(true);
    fixture.reporter.request_cancel();
    fixture.umac.cancel_requested_uplinks();
    assert!(fixture.umac.physical_handoff.payload().is_some());
    assert!(!fixture.reporter.is_discarded() && !fixture.reporter.is_transmitted());
    fixture.phy.drive_rx(&mut fixture.queue);
    fixture.return_feedback();
    assert!(fixture.state.lock().unwrap().bursts.is_empty());
    assert!(fixture.umac.physical_handoff.payload().is_none());
    assert!(fixture.reporter.is_discarded());
}

#[test]
fn default_desktop_generation_feedback_progresses_without_queued_receipts_or_physical_complete() {
    let mut fixture = PhysicalFixture::with_policy(true, CompletionPolicy::LegacyGeneration);
    assert!(!fixture.reporter.is_transmitted(), "queuing is not legacy generation completion");
    {
        let mut state = fixture.state.lock().unwrap();
        state.frontier = Some(TdmaTime::default().add_timeslots(3));
        state.recovered = Some(TdmaTime::default().add_timeslots(4));
    }

    fixture.phy.drive_rx(&mut fixture.queue);
    assert!(
        fixture
            .queue
            .iter()
            .any(|message| matches!(message.msg, SapMsgInner::TpGenerationFeedback(_)))
    );
    assert!(
        !fixture
            .queue
            .iter()
            .any(|message| matches!(message.msg, SapMsgInner::TpPhysicalFeedback(_)))
    );
    assert!(
        !fixture.reporter.is_transmitted(),
        "receipt changes only when generation feedback reaches UMAC"
    );
    fixture.return_feedback();
    assert!(
        fixture.reporter.is_transmitted(),
        "legacy generation receipt, not physical evidence"
    );
    assert!(fixture.umac.physical_recovery().is_none());
    fixture.umac.scrambling_code = Some(123);
    fixture.umac.assigned_traffic_slots = [true; 4];
    fixture.umac.try_configure_uplane(true, true).unwrap();
    for offset in [4, 8] {
        fixture.umac.dltime = TdmaTime::default().add_timeslots(offset);
        let reporter = TxReporter::new();
        fixture
            .umac
            .rx_tma_prim(&mut fixture.queue, tma_stealing_req(true, 1, Some(reporter.clone())));
        fixture.umac.drive_uplink_traffic(&mut fixture.queue);
        let request = fixture.queue.pop_front().expect("next default traffic burst selected");
        let SapMsgInner::TmvPhysicalReq(physical) = &request.msg else {
            panic!("expected owned request")
        };
        assert_eq!(physical.attempt.completion_policy(), CompletionPolicy::LegacyGeneration);
        assert!(!reporter.is_transmitted());
        fixture.lmac.rx_prim(&mut fixture.queue, request);
        let request = fixture.queue.pop_front().unwrap();
        fixture.phy.rx_prim(&mut fixture.queue, request);
        {
            let mut state = fixture.state.lock().unwrap();
            state.frontier = Some(TdmaTime::default().add_timeslots(offset + 3));
            state.recovered = Some(TdmaTime::default().add_timeslots(offset + 4));
        }
        fixture.phy.drive_rx(&mut fixture.queue);
        assert!(!reporter.is_transmitted(), "LMAC/PHY queuing still cannot complete a receipt");
        fixture.return_feedback();
        assert!(reporter.is_transmitted());
        assert!(fixture.umac.physical_handoff.payload().is_none());
        assert!(fixture.umac.physical_recovery().is_none());
    }
    assert_eq!(fixture.state.lock().unwrap().bursts.len(), 3);
}

#[test]
fn legacy_generation_policy_keeps_actual_refusal_and_transport_error_distinct() {
    for ready in [false, true] {
        let mut fixture = PhysicalFixture::with_policy(ready, CompletionPolicy::LegacyGeneration);
        if ready {
            fixture.state.lock().unwrap().fail = true;
            fixture.phy.drive_rx(&mut fixture.queue);
        }

        assert!(
            fixture
                .queue
                .iter()
                .any(|message| matches!(message.msg, SapMsgInner::TpPhysicalFeedback(_)))
        );
        assert!(
            !fixture
                .queue
                .iter()
                .any(|message| matches!(message.msg, SapMsgInner::TpGenerationFeedback(_)))
        );
        fixture.return_feedback();
        assert!(!fixture.reporter.is_transmitted());
        if ready {
            assert!(!fixture.reporter.is_discarded());
            assert_eq!(
                fixture.umac.physical_recovery().unwrap().completion.disposition,
                Disposition::PartialUnknown
            );
        } else {
            assert!(fixture.reporter.is_discarded());
        }
    }
}

#[test]
fn restore_failure_closes_emitted_receipt_but_inhibits_future_work() {
    let mut fixture = PhysicalFixture::new(true);
    fixture.phy.drive_rx(&mut fixture.queue);
    fixture.return_feedback();
    assert!(!fixture.reporter.is_transmitted());
    fixture
        .phy
        .physical_feedback(&mut fixture.queue, fixture.attempt, Disposition::RestoreFailed)
        .unwrap();
    fixture.return_feedback();
    assert!(fixture.reporter.is_transmitted());
    assert_eq!(
        fixture.umac.physical_recovery().unwrap().completion.disposition,
        Disposition::RestoreFailed
    );
    fixture.umac.scrambling_code = Some(123);
    fixture.umac.assigned_traffic_slots = [true; 4];
    fixture.umac.try_configure_uplane(true, true).unwrap();
    fixture.umac.drive_uplink_traffic(&mut fixture.queue);
    assert!(fixture.queue.iter().next().is_none());
    fixture.umac.reset().unwrap();
    assert!(fixture.umac.physical_recovery().is_some());
}

#[test]
fn physical_readiness_refusal_and_generation_or_error_never_mark_transmitted() {
    for mode in 0..3 {
        let mut fixture = PhysicalFixture::new(mode != 0);
        if mode != 0 {
            let mut state = fixture.state.lock().unwrap();
            state.fail = mode == 2;
            state.frontier = Some(TdmaTime::default().add_timeslots(3));
            drop(state);
            fixture.phy.drive_rx(&mut fixture.queue);
        }
        fixture.return_feedback();
        assert!(!fixture.reporter.is_transmitted());
        assert!(fixture.umac.physical_handoff.payload().is_none());
        assert_eq!(fixture.state.lock().unwrap().bursts.len(), usize::from(mode != 0));
        if mode == 0 {
            assert!(fixture.reporter.is_discarded());
            assert!(fixture.umac.physical_recovery().is_none());
        } else {
            assert!(!fixture.reporter.is_discarded(), "unknown emission is not pre-emission rejection");
            fixture.umac.reset().unwrap();
            assert!(
                fixture.umac.physical_recovery().is_some(),
                "reset preserves the unresolved immutable payload"
            );
            assert!(!fixture.reporter.is_discarded());
            fixture.umac.scrambling_code = Some(123);
            fixture.umac.assigned_traffic_slots = [true; 4];
            fixture.umac.uplink_tx_granted = true;
            fixture.umac.drive_uplink_traffic(&mut fixture.queue);
            assert!(
                fixture.queue.iter().next().is_none(),
                "unresolved real payload applies bounded backpressure"
            );
            let recovery = fixture.umac.take_physical_recovery().unwrap();
            assert_eq!(recovery.completion.attempt, fixture.attempt);
            assert_eq!(recovery.completion.disposition, Disposition::PartialUnknown);
            assert!(recovery.reporter.is_some());
            match recovery.completion.payload {
                Payload::Signalling(burst) => assert_eq!(burst.block.len(), 92),
                _ => panic!("expected original signalling payload"),
            }
            fixture.umac.drive_uplink_traffic(&mut fixture.queue);
            assert_eq!(fixture.queue.iter().count(), 1, "caller ownership transfer releases backpressure");
        }
    }
}

#[test]
fn physical_cancel_before_transport_and_old_feedback_after_reset_are_isolated() {
    let mut fixture = PhysicalFixture::new(true);
    fixture.umac.reset().unwrap();
    assert!(
        !fixture.reporter.is_discarded(),
        "immutable in-flight receipt waits for terminal feedback"
    );
    fixture.umac.scrambling_code = Some(123);
    let next = TxReporter::new();
    fixture.umac.rx_tma_prim(&mut fixture.queue, tma_uplink_req(&next, "101"));
    fixture.phy.drive_rx(&mut fixture.queue);
    fixture.return_feedback();
    assert!(
        fixture.state.lock().unwrap().bursts.is_empty(),
        "revoked work never reaches transport"
    );
    assert!(fixture.reporter.is_discarded());
    assert!(!next.is_transmitted() && !next.is_discarded());
    fixture.umac.apply_physical_feedback(PhysicalFeedback {
        attempt: fixture.attempt,
        disposition: Disposition::Complete,
    });
    assert!(
        !next.is_transmitted() && !next.is_discarded(),
        "late old completion cannot touch new receipt"
    );
}

#[test]
fn rejected_access_reports_both_first_and_tail_sidecar_receipts() {
    let mut umac = umac_with_queued_priority(7, Some(0), false);
    let first = TxReporter::new();
    let tail = TxReporter::new();
    let first_handle = umac.track_reporter(Some(first.clone())).unwrap();
    let tail_handle = umac.track_reporter(Some(tail.clone())).unwrap();
    umac.pending_uplink.as_mut().unwrap().tx_reporter = first_handle;
    umac.pending_fragment = Some(UplinkFragment {
        remainder: pack(&BitBuffer::from_bitstr("101")).unwrap(),
        scrambling_code: 123,
        end_kind: FragEndKind::MacEndHu,
        tx_reporter: tail_handle,
    });
    umac.drive_random_access(&mut MessageQueue::new(), &ongoing_a_assign());
    assert!(first.is_discarded() && tail.is_discarded());
    assert!(umac.pending_uplink.is_none() && umac.pending_fragment.is_none());
    assert!(umac.tx_reporters.is_empty());
}

#[test]
fn one_fragment_reporter_stays_in_sidecar_until_completion_or_missed_slot() {
    for missed in [false, true] {
        let mut umac = ms_umac_physical();
        umac.scrambling_code = Some(123);
        let reporter = TxReporter::new();
        let mut queue = MessageQueue::new();
        umac.rx_tma_prim(&mut queue, tma_uplink_req(&reporter, &"1".repeat(456)));
        assert!(umac.pending_uplink.as_ref().unwrap().tx_reporter.is_none());
        let handle = umac.pending_fragment.as_ref().unwrap().tx_reporter.unwrap();
        assert_eq!(umac.tx_reporters.len(), 1);
        umac.pending_uplink = None; // MAC-ACCESS acknowledged; no receipt lives on the first fragment.
        umac.emit_fragment_end(
            &mut queue,
            Some(&BasicSlotgrant {
                capacity_allocation: BasicSlotgrantCapAlloc::Grant2Slots,
                granting_delay: BasicSlotgrantGrantingDelay::CapAllocAtNextOpportunity,
            }),
        );
        assert_eq!(umac.physical_handoff.receipt(), Some(handle));
        assert_eq!(umac.tx_reporters.len(), 1);
        assert!(!reporter.is_transmitted() && !reporter.is_discarded());
        umac.apply_physical_feedback(PhysicalFeedback {
            attempt: umac.physical_handoff.attempt().unwrap(),
            disposition: Disposition::Complete,
        });
        umac.dltime = umac.dltime.add_timeslots(if missed { 5 } else { 4 });
        umac.drive_reserved_tx(&mut queue);
        if !missed {
            assert!(!reporter.is_transmitted(), "selection is not emission");
            umac.apply_physical_feedback(PhysicalFeedback {
                attempt: umac.physical_handoff.attempt().unwrap(),
                disposition: Disposition::Complete,
            });
        }
        assert!(umac.tx_reporters.is_empty());
        assert!(umac.reserved_tx.is_none());
        assert_eq!(reporter.is_discarded(), missed);
        assert_eq!(reporter.is_transmitted(), !missed);
    }
}

#[test]
fn combined_queues_bound_sidecar_and_discard_evicted_or_dropped_receipts() {
    let mut umac = ms_umac();
    umac.scrambling_code = Some(123);
    umac.assigned_traffic_slots = [true, false, false, false];
    let mut queue = MessageQueue::new();
    let active = TxReporter::new();
    let queued = TxReporter::new();
    let stolen = TxReporter::new();
    let mut retained = vec![active.clone()];
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&active, "101"));
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&queued, "101"));
    for _ in 1..mac::MAX_UPLINK_QUEUE {
        let reporter = TxReporter::new();
        umac.rx_tma_prim(&mut queue, tma_uplink_req(&reporter, "101"));
        retained.push(reporter);
    }
    umac.rx_tma_prim(&mut queue, tma_stealing_req(true, 1, Some(stolen.clone())));
    for _ in 1..mac::MAX_STOLEN_SIGNALLING {
        let reporter = TxReporter::new();
        umac.rx_tma_prim(&mut queue, tma_stealing_req(true, 1, Some(reporter.clone())));
        retained.push(reporter);
    }
    assert_eq!(umac.tx_reporters.len(), MAX_TX_REPORTERS - 1);
    let next = TxReporter::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&next, "101"));
    assert!(queued.is_discarded());
    assert!(!active.is_discarded() && !next.is_discarded());
    retained.push(next);
    let next = TxReporter::new();
    umac.rx_tma_prim(&mut queue, tma_stealing_req(true, 1, Some(next.clone())));
    assert!(stolen.is_discarded());
    retained.push(next);
    assert_eq!(umac.tx_reporters.len(), MAX_TX_REPORTERS - 1);
    drop(umac);
    assert!(retained.iter().all(TxReporter::is_discarded));
}

#[test]
fn reset_and_identity_changes_cancel_sidecars_without_reusing_handles() {
    let mut umac = ms_umac();
    umac.scrambling_code = Some(123);
    umac.assigned_traffic_slots = [true, false, false, false];
    let mut queue = MessageQueue::new();
    let active = TxReporter::new();
    let queued = TxReporter::new();
    let stolen = TxReporter::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&active, &"1".repeat(100)));
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&queued, "101"));
    umac.rx_tma_prim(&mut queue, tma_stealing_req(true, 1, Some(stolen.clone())));
    let old = umac.pending_fragment.as_ref().unwrap().tx_reporter.unwrap();
    let last = umac.next_tx_reporter;
    umac.reset().unwrap();
    assert!(active.is_discarded() && queued.is_discarded() && stolen.is_discarded());
    assert!(umac.tx_reporters.is_empty());
    assert!(umac.pending_uplink.is_none() && umac.pending_fragment.is_none() && umac.reserved_tx.is_none());
    assert!(umac.uplink_queue.is_empty() && umac.pending_stolen_signalling.is_empty());
    umac.scrambling_code = Some(123);
    let next = TxReporter::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&next, "101"));
    assert!(umac.pending_uplink.as_ref().unwrap().tx_reporter.unwrap() > last);
    umac.finish_receipt(Some(old), true);
    assert!(!next.is_transmitted() && !next.is_discarded());
    umac.set_config(umac.config.clone());
    assert!(!next.is_discarded());
    let mobile = umac_cfg("Ms", 2_000_001, &[]);
    umac.config.apply_config_live(mobile.config.config().as_ref().clone());
    umac.tick_start(&mut queue, TdmaTime::default());
    assert!(next.is_discarded() && umac.tx_reporters.is_empty());
    umac.set_config(mobile.config.clone());
    umac.scrambling_code = Some(123);
    let next = TxReporter::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&next, "101"));
    let other_identity = umac_cfg("Ms", 3_000_001, &[]);
    umac.set_config(other_identity.config.clone());
    assert!(next.is_discarded() && umac.tx_reporters.is_empty());
    assert_eq!(umac.valid_individual_ssi, Some(3_000_001));
}

#[test]
fn exhausted_handles_do_not_wrap_and_taken_receipts_leave_protocol_ownership() {
    let mut umac = ms_umac();
    umac.scrambling_code = Some(123);
    umac.next_tx_reporter = u32::MAX - 1;
    let retained = TxReporter::new();
    let rejected = TxReporter::new();
    let mut queue = MessageQueue::new();
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&retained, "101"));
    assert_eq!(umac.pending_uplink.as_ref().unwrap().tx_reporter, Some(u32::MAX));
    umac.rx_tma_prim(&mut queue, tma_uplink_req(&rejected, "101"));
    assert!(rejected.is_discarded());
    assert!(!retained.is_discarded());
    assert_eq!(umac.tx_reporters.len(), 1);
    let pending = umac.take_pending_uplink().unwrap();
    assert!(umac.tx_reporters.is_empty());
    drop(umac);
    assert!(!retained.is_discarded() && !retained.is_transmitted());
    pending.tx_reporter.unwrap().try_mark_transmitted();
    assert!(retained.is_transmitted());
}

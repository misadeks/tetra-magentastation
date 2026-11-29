use super::*;
use crate::mac::{FragEndKind, GrantCapacity, ReservedTxPlan, SpeechFrame, StolenSignalling, UplinkFragment, wire};
use crate::types::{BitView, FragmentBits, TdmaTime};

fn mac() -> Mac<u32> {
    Mac {
        scrambling_code: Some(123),
        ..Mac::default()
    }
}

fn selected(selection: Selection<u32>) -> AttemptId {
    match selection {
        Selection::Selected { attempt } => attempt,
        other => panic!("expected selection, got {other:?}"),
    }
}

fn reserved(mac: &mut Mac<u32>) {
    let bits = BitView::new(&[0xa5; 64], 300).unwrap();
    mac.reserved_tx = Some(ReservedTxPlan::new(bits, 2, mac.dltime.add_timeslots(2), 123, Some(7)).unwrap());
}

#[test]
fn reserved_selection_retains_bits_and_receipt_without_advancing() {
    let mut mac = mac();
    reserved(&mut mac);
    let mut handoff = Handoff::default();
    let attempt = selected(handoff.select_reserved(&mut mac).unwrap());
    assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 2);
    assert_eq!(handoff.receipt(), Some(7));
    assert_eq!(handoff.select_reserved(&mut mac), Err(FeedbackError::Busy));
    assert!(matches!(mac.reserved(), super::super::ReservedAction::Waiting));
    assert!(
        handoff
            .physical_feedback(&mut mac, attempt, Disposition::Deferred)
            .unwrap()
            .is_none()
    );
    assert!(handoff.payload().is_some());
    let completion = handoff
        .physical_feedback(&mut mac, attempt, Disposition::Complete)
        .unwrap()
        .unwrap();
    assert!(completion.state_applied);
    assert_eq!(completion.receipt, None);
    assert!(!completion.receipt_complete);
    assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 1);
    assert_eq!(mac.reserved_tx.as_ref().unwrap().tx_reporter, Some(7));
    mac.dltime = mac.dltime.add_timeslots(4);
    let attempt = selected(handoff.select_reserved(&mut mac).unwrap());
    let completion = handoff
        .physical_feedback(&mut mac, attempt, Disposition::Complete)
        .unwrap()
        .unwrap();
    assert_eq!(completion.receipt, Some(7));
    assert!(completion.receipt_complete);
    assert!(mac.reserved_tx.is_none());
}

#[test]
fn direct_and_traffic_terminal_failures_return_the_actual_payload() {
    for disposition in [Disposition::Refused, Disposition::PartialUnknown, Disposition::RestoreFailed] {
        let mut mac = mac();
        mac.pending_fragment = Some(UplinkFragment {
            remainder: FragmentBits::from_view(BitView::new(&[0xa5; 8], 40).unwrap()).unwrap(),
            scrambling_code: 123,
            end_kind: FragEndKind::MacEndHu,
            tx_reporter: Some(9),
        });
        let mut handoff = Handoff::default();
        let attempt = selected(
            handoff
                .select_fragment(
                    &mut mac,
                    Some(Grant {
                        next_opportunity: true,
                        capacity: GrantCapacity::FirstSubslot,
                    }),
                )
                .unwrap(),
        );
        let expected = match handoff.payload().unwrap() {
            Payload::Signalling(burst) => burst.block.clone(),
            _ => unreachable!(),
        };
        let completion = handoff.physical_feedback(&mut mac, attempt, disposition).unwrap().unwrap();
        assert_eq!(completion.disposition, disposition);
        assert_eq!(completion.receipt, Some(9));
        match completion.payload {
            Payload::Signalling(burst) => assert_eq!(burst.block.view(), expected.view()),
            _ => unreachable!(),
        }
        mac.assigned_traffic_slots = [true; 4];
        mac.configure_uplane(true, true);
        mac.uplink_audio
            .push_drop_oldest(SpeechFrame::from_view(BitView::new(&[0xa5; 35], 274).unwrap()).unwrap());
        mac.pending_stolen_signalling.push_drop_oldest(StolenSignalling {
            mac_block: wire::stolen_data(1, BitView::new(&[0x80], 1).unwrap()).unwrap(),
            scrambling_code: 123,
            tx_reporter: Some(10),
        });
        let attempt = selected(handoff.select_traffic(&mut mac).unwrap());
        assert_eq!(handoff.select_traffic(&mut mac), Err(FeedbackError::Busy));
        let completion = handoff.physical_feedback(&mut mac, attempt, disposition).unwrap().unwrap();
        assert_eq!(completion.receipt, Some(10));
        match completion.payload {
            Payload::Traffic(burst) => {
                assert_eq!(
                    burst.speech.view(),
                    SpeechFrame::from_view(BitView::new(&[0xa5; 35], 274).unwrap()).unwrap().view()
                );
                assert!(burst.stolen.is_some());
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn old_completion_after_reset_or_cancel_never_advances_new_plan() {
    for reset in [false, true] {
        let mut mac = mac();
        reserved(&mut mac);
        let mut old = Handoff::default();
        let attempt = selected(old.select_reserved(&mut mac).unwrap());
        if reset {
            mac.reset();
        } else {
            old.cancel(&mut mac, attempt).unwrap();
        }
        assert!(!old.is_authorized(&mac, attempt));
        assert_eq!(old.select_reserved(&mut mac), Err(FeedbackError::Busy));
        reserved(&mut mac);
        let mut new = Handoff::default();
        let next = selected(new.select_reserved(&mut mac).unwrap());
        assert_ne!(attempt, next);
        assert_eq!(
            old.physical_feedback(&mut mac, next, Disposition::Complete).err(),
            Some(FeedbackError::StaleAttempt)
        );
        let closed = old.physical_feedback(&mut mac, attempt, Disposition::Complete).unwrap().unwrap();
        assert!(!closed.state_applied && closed.cancelled);
        assert_eq!(closed.receipt, Some(7));
        assert!(new.is_authorized(&mac, next));
        assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 2);
        assert_eq!(
            old.physical_feedback(&mut mac, attempt, Disposition::Complete).err(),
            Some(FeedbackError::StaleAttempt)
        );
    }
}

#[test]
fn missing_feedback_blocks_every_selection_and_reserved_failure_revokes_tail() {
    let mut mac = mac();
    reserved(&mut mac);
    let mut handoff = Handoff::default();
    let attempt = selected(handoff.select_reserved(&mut mac).unwrap());
    let mut another = Handoff::default();
    mac.dltime = mac.dltime.add_timeslots(8);
    assert_eq!(another.select_traffic(&mut mac), Err(FeedbackError::Busy));
    assert_eq!(another.select_fragment(&mut mac, None), Err(FeedbackError::Busy));
    assert_eq!(another.select_reserved(&mut mac), Err(FeedbackError::Busy));
    let closed = handoff
        .physical_feedback(&mut mac, attempt, Disposition::PartialUnknown)
        .unwrap()
        .unwrap();
    assert_eq!(closed.receipt, Some(7));
    assert!(mac.reserved_tx.is_none());
}

#[test]
fn restoration_failure_of_a_continuation_does_not_complete_the_sdu() {
    let mut mac = mac();
    reserved(&mut mac);
    let mut handoff = Handoff::default();
    let attempt = selected(handoff.select_reserved(&mut mac).unwrap());
    let completion = handoff
        .physical_feedback(&mut mac, attempt, Disposition::RestoreFailed)
        .unwrap()
        .unwrap();
    assert_eq!(completion.receipt, Some(7));
    assert!(!completion.receipt_complete);
    assert!(mac.reserved_tx.is_none());
}

#[test]
fn legacy_generation_closure_is_distinct_and_preserves_epoch_ownership() {
    let mut mac = mac();
    reserved(&mut mac);
    let mut handoff = Handoff::default();
    let first = selected(handoff.select_reserved(&mut mac).unwrap());
    let legacy = handoff.legacy_generation_complete(&mut mac, first).unwrap();
    assert!(legacy.state_applied && !legacy.receipt_complete);
    assert_eq!(legacy.receipt, None);
    assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 1);
    mac.dltime = mac.dltime.add_timeslots(4);
    let last = selected(handoff.select_reserved(&mut mac).unwrap());
    let legacy = handoff.legacy_generation_complete(&mut mac, last).unwrap();
    assert_eq!(legacy.receipt, Some(7));
    assert!(legacy.receipt_complete);
    assert!(mac.reserved_tx.is_none());
    reserved(&mut mac);
    let old = selected(handoff.select_reserved(&mut mac).unwrap());
    mac.reset();
    reserved(&mut mac);
    let mut next_handoff = Handoff::default();
    let next = selected(next_handoff.select_reserved(&mut mac).unwrap());
    let legacy = handoff.legacy_generation_complete(&mut mac, old).unwrap();
    assert!(legacy.cancelled && !legacy.state_applied);
    assert!(next_handoff.is_authorized(&mac, next));
    assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 2);
    assert_eq!(
        handoff.legacy_generation_complete(&mut mac, old).err(),
        Some(FeedbackError::StaleAttempt)
    );
}

#[test]
fn receive_only_and_exhausted_generations_fail_without_consuming() {
    let mut mac = mac();
    mac.set_admission_mode(AdmissionMode::ReceiveOnly).unwrap();
    let mut handoff = Handoff::default();
    assert!(matches!(
        handoff.select_traffic(&mut mac).unwrap(),
        Selection::Refused {
            reason: GrantError::ReceiveOnly,
            ..
        }
    ));
    mac.configure_uplane(true, true);
    assert!(!mac.uplink_tx_granted);
    assert_eq!(mac.try_configure_uplane(true, true), Err(GrantError::ReceiveOnly));
    assert!(!mac.uplink_tx_granted);
    assert!(mac.queue_audio(BitView::new(&[0], 1).unwrap()).is_err());
    mac.reset();
    assert_eq!(mac.admission_mode(), AdmissionMode::ReceiveOnly);
    mac.set_admission_mode(AdmissionMode::Active).unwrap();
    mac.physical_sequence = u32::MAX;
    reserved(&mut mac);
    assert_eq!(handoff.select_reserved(&mut mac), Err(FeedbackError::GenerationExhausted));
    assert_eq!(mac.reserved_tx.as_ref().unwrap().remaining_slots().len(), 2);
    mac.physical_epoch = u32::MAX;
    mac.reset();
    assert_eq!(handoff.select_traffic(&mut mac), Err(FeedbackError::GenerationExhausted));
    mac.dltime = TdmaTime {
        t: 0,
        ..TdmaTime::default()
    };
    assert_eq!(handoff.select_reserved(&mut mac), Err(FeedbackError::GenerationExhausted));
}

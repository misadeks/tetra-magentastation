use tetra_ms_core::{
    physical::{Disposition, FeedbackError},
    random_access::*,
    types::{TdmaTime, tdma_time::TIME_INT_WRAP},
};

fn params(imm: u8) -> RandomAccessParams {
    RandomAccessParams {
        imm,
        wt: 1,
        nu: 3,
        fl_factor: false,
        ts_ptr: 0,
        min_pdu_prio: 0,
        subscriber_class: None,
        gssi: None,
    }
}

fn assign(marker: bool) -> SlotAccessAssign {
    SlotAccessAssign {
        subslot1: SubslotAccess {
            access_code: Some(AccessCode::A),
            frame_len: if marker {
                BaseFrameLength::FrameMarker(2)
            } else {
                BaseFrameLength::OngoingFrame
            },
        },
        subslot2: SubslotAccess {
            access_code: Some(AccessCode::A),
            frame_len: BaseFrameLength::OngoingFrame,
        },
    }
}

#[test]
fn entropy_is_requested_without_mutation_and_invalid_choices_are_atomic() {
    let mut core = MsRandomAccess::new();
    let now = TdmaTime::default();
    let params = params(0);
    core.initiate(now, AccessCode::A, &params, 0, false).unwrap();
    assert_eq!(
        core.entropy_needed(now, &assign(true), true, &params),
        Ok(Some(EntropyRequest::SubslotIndex(2)))
    );
    assert_eq!(
        core.poll_downlink_slot(now, &assign(true), true, &params, &mut RaChoices::new(3, Subslot::One)),
        Err(RaFailure::InvalidEntropy)
    );
    assert_eq!(
        core.entropy_needed(now, &assign(true), true, &params),
        Ok(Some(EntropyRequest::SubslotIndex(2)))
    );
    assert_eq!(
        core.poll_downlink_slot(now, &assign(true), true, &params, &mut RaChoices::new(2, Subslot::One)),
        Ok(Some(RaAction::Transmit {
            ul_time: now.add_timeslots(2),
            subslot: Subslot::Two
        }))
    );
    assert_eq!(core.initiate(now, AccessCode::A, &params, 0, false), Err(RaFailure::Busy));
}

#[test]
fn first_try_window_expires_across_hyperframe_wrap() {
    let mut core = MsRandomAccess::new();
    let start = TdmaTime::from_int(TIME_INT_WRAP - 4);
    let params = params(1);
    core.initiate(start, AccessCode::A, &params, 0, false).unwrap();
    let now = start.add_timeslots(8);
    assert_eq!(
        core.poll_downlink_slot(now, &assign(false), true, &params, &mut RaChoices::new(1, Subslot::One)),
        Ok(None)
    );
    assert_eq!(
        core.entropy_needed(now, &assign(true), true, &params),
        Ok(Some(EntropyRequest::SubslotIndex(2)))
    );
}

#[test]
fn changed_pdu_priority_and_non_wire_frame_lengths_are_rejected_atomically() {
    let now = TdmaTime::default();
    let p = params(15);
    let mut core = MsRandomAccess::new();
    let request = AccessRequest {
        priority: 3,
        subscriber_classes: None,
        groups: &[],
    };
    core.initiate_request(now, AccessCode::A, &p, request, false).unwrap();
    assert_eq!(
        core.select_downlink_slot_for(
            now,
            &assign(false),
            true,
            &p,
            &mut RaChoices::new(1, Subslot::One),
            AccessRequest { priority: 7, ..request }
        ),
        Err(RaFailure::InvalidParameters)
    );
    let mut malformed = assign(true);
    malformed.subslot1.frame_len = BaseFrameLength::FrameMarker(7);
    assert_eq!(
        core.select_downlink_slot(now, &malformed, true, &p, &mut RaChoices::new(1, Subslot::One)),
        Err(RaFailure::InvalidParameters)
    );
    assert_eq!(core.status().phase, AccessPhase::FirstTry);
    assert_eq!(core.status().transmissions, 0);
}

#[test]
fn malformed_time_and_parameters_are_rejected_before_starting() {
    let mut core = MsRandomAccess::new();
    let now = TdmaTime::default();
    assert_eq!(
        core.initiate(TdmaTime { t: 0, ..now }, AccessCode::A, &params(15), 0, false),
        Err(RaFailure::InvalidTime)
    );
    let mut invalid = params(15);
    invalid.nu = 255;
    assert_eq!(
        core.initiate(now, AccessCode::A, &invalid, 0, true),
        Err(RaFailure::InvalidParameters)
    );
    assert!(!core.is_active());
}

#[test]
fn selected_deferred_and_refused_attempts_do_not_consume_nu_or_start_wt() {
    let now = TdmaTime::default();
    let p = params(15);
    let mut core = MsRandomAccess::new();
    core.initiate(now, AccessCode::A, &p, 0, false).unwrap();
    let RaAction::Selected { attempt, .. } = core
        .select_downlink_slot(now, &assign(false), true, &p, &mut RaChoices::new(1, Subslot::One))
        .unwrap()
        .unwrap()
    else {
        panic!("selection required")
    };
    assert_eq!(core.status().transmissions, 0);
    assert_eq!(core.status().phase, AccessPhase::Selected);
    assert_eq!(core.on_physical_resource(true, true), None);
    core.physical_feedback(attempt, now, Disposition::Deferred).unwrap();
    assert_eq!(
        core.select_downlink_slot(
            now.add_timeslots(100),
            &assign(true),
            true,
            &p,
            &mut RaChoices::new(1, Subslot::One)
        ),
        Err(RaFailure::Busy)
    );
    assert_eq!(core.status().transmissions, 0);
    core.physical_feedback(attempt, now.add_timeslots(100), Disposition::Refused)
        .unwrap();
    assert_eq!(core.status().phase, AccessPhase::AwaitFrameMarker);
    let retry = now.add_timeslots(104);
    let RaAction::Selected { attempt: next, .. } = core
        .select_downlink_slot(retry, &assign(true), true, &p, &mut RaChoices::new(1, Subslot::One))
        .unwrap()
        .unwrap()
    else {
        panic!("reselection required")
    };
    assert_ne!(attempt, next);
    assert_eq!(
        core.physical_feedback(attempt, retry, Disposition::Complete),
        Err(FeedbackError::StaleAttempt)
    );
    assert_eq!(
        core.physical_feedback(next, retry, Disposition::Complete),
        Err(FeedbackError::InvalidTime)
    );
    assert_eq!(core.status().transmissions, 0);
    core.physical_feedback(next, retry.add_timeslots(2), Disposition::Complete).unwrap();
    assert_eq!(core.status().transmissions, 1);
    assert_eq!(core.status().phase, AccessPhase::AwaitResponse);
    core.cancel();
    core.initiate(retry, AccessCode::A, &p, 0, false).unwrap();
    assert_eq!(
        core.physical_feedback(next, retry, Disposition::RestoreFailed),
        Err(FeedbackError::StaleAttempt)
    );
    assert_eq!(core.status().transmissions, 0);
}

#[test]
fn access_code_class_group_and_emergency_permissions_follow_clause_23_5_1_4_4() {
    let mut p = params(15);
    p.min_pdu_prio = 3;
    p.subscriber_class = Some(0b0101);
    p.gssi = Some(42);
    let allowed = AccessRequest {
        priority: 3,
        subscriber_classes: Some(0b0100),
        groups: &[1, 42],
    };
    assert_eq!(p.permits(AccessCode::B, allowed), Ok(()));
    assert_eq!(
        p.permits(
            AccessCode::B,
            AccessRequest {
                subscriber_classes: None,
                ..allowed
            }
        ),
        Ok(())
    );
    for denied in [
        AccessRequest { priority: 2, ..allowed },
        AccessRequest {
            subscriber_classes: Some(0b0010),
            ..allowed
        },
        AccessRequest { groups: &[1], ..allowed },
    ] {
        assert_eq!(p.permits(AccessCode::B, denied), Err(RaFailure::AccessCodeNotPermitted));
    }
    let emergency = AccessRequest {
        priority: 7,
        subscriber_classes: Some(0),
        groups: &[],
    };
    assert_eq!(p.permits(AccessCode::A, emergency), Ok(()));
    assert_eq!(p.permits(AccessCode::B, emergency), Err(RaFailure::AccessCodeNotPermitted));
    p.nu = 0;
    assert_eq!(p.permits(AccessCode::A, emergency), Err(RaFailure::NoValidAccessCode));
}

#[test]
fn physical_emission_uncertainty_counts_and_frame_factor_and_slot_bitmap_gate_selection() {
    let now = TdmaTime::default();
    for disposition in [Disposition::PartialUnknown, Disposition::RestoreFailed] {
        let mut core = MsRandomAccess::new();
        let p = params(15);
        core.initiate(now, AccessCode::A, &p, 0, false).unwrap();
        let RaAction::Selected { attempt, .. } = core
            .select_downlink_slot(now, &assign(false), true, &p, &mut RaChoices::new(1, Subslot::One))
            .unwrap()
            .unwrap()
        else {
            panic!("selection")
        };
        core.physical_feedback(attempt, now.add_timeslots(2), disposition).unwrap();
        assert_eq!(core.status().transmissions, 1);
    }
    let mut p = params(0);
    p.fl_factor = true;
    p.ts_ptr = 1; // logical paired timeslot4, not the physical +2 label.
    let mut core = MsRandomAccess::new();
    core.initiate(now, AccessCode::A, &p, 0, false).unwrap();
    assert_eq!(
        core.select_downlink_slot(now, &assign(true), true, &p, &mut RaChoices::new(1, Subslot::One)),
        Ok(None)
    );
    let slot4 = TdmaTime { t: 4, ..now };
    assert_eq!(
        core.entropy_needed(slot4, &assign(true), true, &p),
        Ok(Some(EntropyRequest::SubslotIndex(8)))
    );
    assert_eq!(
        core.select_downlink_slot(slot4, &assign(true), true, &p, &mut RaChoices::new(9, Subslot::One)),
        Err(RaFailure::InvalidEntropy)
    );
    assert_eq!(core.status().phase, AccessPhase::AwaitFrameMarker);
}

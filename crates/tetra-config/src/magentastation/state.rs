use std::collections::VecDeque;

use serde::Serialize;
use tetra_core::control::{OperatorOutcome, SurveyProgress};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ServingRfState {
    pub mcc: u16,
    pub mnc: u16,
    pub downlink_hz: u32,
    pub uplink_hz: u32,
    pub duplex_index: u8,
    pub spacing_hz: u32,
    pub override_applied: bool,
}

/// Mutable application state shared by MS entities.
#[derive(Debug, Clone, Default, Serialize)]
pub struct StackState {
    /// Downlink frequency last camped on, used to bias re-acquisition.
    pub last_camped_freq_hz: Option<u32>,
    /// Application-side call activity, refreshed by the router before controls.
    pub call_active: bool,
    pub selection_mode_manual: bool,
    pub survey: SurveyProgress,
    pub pending_camp: Option<tetra_core::control::PendingCamp>,
    #[serde(skip)]
    pub(crate) operator_outcomes: VecDeque<OperatorOutcome>,
    pub operator_outcomes_dropped: u64,
    pub serving_rf: Option<ServingRfState>,
    pub uplink_policy_error: Option<String>,
}

impl StackState {
    pub(crate) fn record_operator_outcome(&mut self, outcome: OperatorOutcome) -> bool {
        let overflow = self.operator_outcomes.len() >= 64;
        if overflow {
            self.operator_outcomes.pop_front();
            self.operator_outcomes_dropped = self.operator_outcomes_dropped.saturating_add(1);
        }
        self.operator_outcomes.push_back(outcome);
        !overflow
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetra_core::control::{OperatorAction, OperatorContext, OperatorStatus};

    #[test]
    fn operator_queue_is_bounded_and_reports_lost_outcomes() {
        let mut state = StackState::default();
        for handle in 0..65 {
            let admitted = state.record_operator_outcome(OperatorOutcome {
                context: OperatorContext {
                    handle,
                    controller_generation: 9,
                },
                action: OperatorAction::StartSurvey,
                status: OperatorStatus::Completed,
                detail: None,
                found: Some(0),
                scanned: Some(0),
            });
            assert_eq!(admitted, handle < 64);
        }
        assert_eq!(state.operator_outcomes.len(), 64);
        assert_eq!(state.operator_outcomes_dropped, 1);
        assert_eq!(state.operator_outcomes.front().unwrap().context.handle, 1);
    }
}

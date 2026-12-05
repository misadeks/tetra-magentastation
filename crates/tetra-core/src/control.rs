//! Application-owned operator operations, not standardized TETRA SAPs.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorContext {
    pub handle: u32,
    pub controller_generation: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCamp {
    pub context: OperatorContext,
    pub carrier_hz: u32,
    pub force_register: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OperatorAction {
    SelectionMode { manual: bool },
    StartSurvey,
    StopSurvey,
    Camp { carrier_hz: u32, force_register: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatorStatus {
    Running,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorOutcome {
    pub context: OperatorContext,
    pub action: OperatorAction,
    pub status: OperatorStatus,
    pub detail: Option<String>,
    pub found: Option<u32>,
    pub scanned: Option<u32>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurveyPhase {
    #[default]
    Idle,
    WaitingForDetach,
    Starting,
    Running,
    Stopping,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurveyProgress {
    pub context: Option<OperatorContext>,
    pub phase: SurveyPhase,
    pub found: u32,
    pub scanned: u32,
}

impl SurveyProgress {
    pub fn is_active(&self) -> bool {
        matches!(
            self.phase,
            SurveyPhase::WaitingForDetach | SurveyPhase::Starting | SurveyPhase::Running | SurveyPhase::Stopping
        )
    }
}

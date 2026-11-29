//! Desktop-only physical ownership envelope. Authorization is checked again
//! before transport work; cancellation never fabricates an emission outcome.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
pub use tetra_ms_core::physical::{AttemptId, Disposition};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionPolicy {
    Physical,
    /// Legacy sample-generation compatibility; never physical completion.
    LegacyGeneration,
}

#[derive(Debug, Clone)]
pub struct TxAttempt {
    pub id: AttemptId,
    completion_policy: CompletionPolicy,
    authorized: Arc<AtomicBool>,
}

impl TxAttempt {
    pub fn new(id: AttemptId) -> Self {
        Self::with_policy(id, CompletionPolicy::Physical)
    }

    pub fn new_legacy(id: AttemptId) -> Self {
        Self::with_policy(id, CompletionPolicy::LegacyGeneration)
    }

    fn with_policy(id: AttemptId, completion_policy: CompletionPolicy) -> Self {
        Self {
            id,
            completion_policy,
            authorized: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn completion_policy(&self) -> CompletionPolicy {
        self.completion_policy
    }

    pub fn is_authorized(&self) -> bool {
        self.authorized.load(Ordering::Acquire)
    }

    pub fn revoke(&self) {
        self.authorized.store(false, Ordering::Release);
    }
}

#[derive(Debug, Clone)]
pub struct TmvPhysicalReq {
    pub attempt: TxAttempt,
    pub request: crate::tmv::TmvUnitdataReqSlot,
}

#[derive(Debug, Clone)]
pub struct TpPhysicalReq {
    pub attempt: TxAttempt,
    pub request: crate::tp::TpUnitdataReqSlot,
}

#[derive(Debug, Clone, Copy)]
pub struct PhysicalFeedback {
    pub attempt: AttemptId,
    pub disposition: Disposition,
}

/// Generation frontier retirement, not a physical disposition or RF proof.
#[derive(Debug, Clone, Copy)]
pub struct GenerationFeedback {
    pub attempt: AttemptId,
}

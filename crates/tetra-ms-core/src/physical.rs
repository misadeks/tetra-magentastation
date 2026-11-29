//! Caller-reported physical outcomes. Selection and queuing are not emission.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub struct AttemptId {
    pub epoch: u32,
    pub sequence: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    /// Ownership remains outstanding; another disposition is required.
    Deferred,
    /// Refused before any emission.
    Refused,
    Complete,
    /// Some emission may have occurred. Never retry as a pre-emission refusal.
    PartialUnknown,
    /// Emission completed, but restoration failed.
    RestoreFailed,
}

impl Disposition {
    pub const fn may_have_emitted(self) -> bool {
        matches!(self, Self::Complete | Self::PartialUnknown | Self::RestoreFailed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackError {
    StaleAttempt,
    InvalidTime,
    GenerationExhausted,
    Busy,
}

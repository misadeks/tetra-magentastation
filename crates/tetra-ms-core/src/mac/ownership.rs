//! One caller-owned physical handoff, separate from MAC's default queues.
//!
//! A selected immutable payload is not an emission. Keep this object alive
//! until terminal feedback, including across cancellation/reset. Missing
//! feedback blocks further selection; dropping/replacing it is not recovery.
//! `Refused` is only valid before emission; uncertain/partial transport work
//! must be closed as `PartialUnknown`. Returned payloads permit caller-driven
//! recovery, not automatic retransmission in an ungranted slot.

#[cfg(test)]
use super::Mac;
use super::{Burst, Channel, FragmentAction, Grant, GrantError, MacEngine, TrafficBurst};
use crate::admission::AdmissionMode;
use crate::physical::{AttemptId, Disposition, FeedbackError};

pub enum Payload<R: Copy> {
    Signalling(Burst<R>),
    Traffic(TrafficBurst<R>),
}

/// Selection admits work to the handoff, never claims physical completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection<R: Copy> {
    Deferred,
    Refused { reason: GrantError, receipt: Option<R> },
    Selected { attempt: AttemptId },
}

enum Source {
    Reserved { index: u8, final_block: bool },
    Direct,
    Traffic,
}

struct Retained<R: Copy> {
    attempt: AttemptId,
    payload: Payload<R>,
    source: Source,
    receipt: Option<R>,
    cancelled: bool,
}

/// Terminal feedback returns the exact immutable selection, even if its
/// epoch was reset/cancelled. Only `state_applied` permits protocol progress.
pub struct Completion<R: Copy> {
    pub attempt: AttemptId,
    pub disposition: Disposition,
    pub payload: Payload<R>,
    pub receipt: Option<R>,
    /// All selected parts of this receipt's transfer physically completed.
    /// Completing only a continuation never completes the whole SDU.
    pub receipt_complete: bool,
    pub cancelled: bool,
    pub state_applied: bool,
}

/// Legacy transport-generation compatibility, not physical emission evidence.
/// This type deliberately has no physical disposition. Progress/receipt
/// completion refer only to the legacy generation contract.
pub struct LegacyCompletion<R: Copy> {
    pub attempt: AttemptId,
    pub payload: Payload<R>,
    pub receipt: Option<R>,
    pub receipt_complete: bool,
    pub cancelled: bool,
    pub state_applied: bool,
}

struct Closed<R: Copy> {
    payload: Payload<R>,
    receipt: Option<R>,
    receipt_complete: bool,
    cancelled: bool,
    state_applied: bool,
}

/// One bounded outstanding payload (speech, stolen block, or signalling).
/// There is no hidden queue and no receipt-only retention substitute.
pub struct Handoff<R: Copy, const TRANSFERS: usize = 16, const STOLEN: usize = 16, const AUDIO: usize = 4, const GROUPS: usize = 256> {
    retained: Option<Retained<R>>,
}

impl<R: Copy, const TRANSFERS: usize, const STOLEN: usize, const AUDIO: usize, const GROUPS: usize> Default
    for Handoff<R, TRANSFERS, STOLEN, AUDIO, GROUPS>
{
    fn default() -> Self {
        Self { retained: None }
    }
}

impl<R: Copy, const TRANSFERS: usize, const STOLEN: usize, const AUDIO: usize, const GROUPS: usize>
    Handoff<R, TRANSFERS, STOLEN, AUDIO, GROUPS>
{
    pub fn attempt(&self) -> Option<AttemptId> {
        self.retained.as_ref().map(|retained| retained.attempt)
    }
}

impl<R: Copy, const TRANSFERS: usize, const STOLEN: usize, const AUDIO: usize, const GROUPS: usize>
    Handoff<R, TRANSFERS, STOLEN, AUDIO, GROUPS>
{
    pub fn payload(&self) -> Option<&Payload<R>> {
        self.retained.as_ref().map(|retained| &retained.payload)
    }

    pub fn receipt(&self) -> Option<R> {
        self.retained.as_ref().and_then(|retained| retained.receipt)
    }

    /// Must be checked again at the transport boundary before future work.
    pub fn is_authorized(&self, mac: &MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>, attempt: AttemptId) -> bool {
        self.retained
            .as_ref()
            .is_some_and(|retained| retained.attempt == attempt && !retained.cancelled && mac.physical_active == Some(attempt))
    }

    fn available(&self, mac: &MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>) -> Result<(), FeedbackError> {
        if self.retained.is_some() || mac.physical_active.is_some() {
            return Err(FeedbackError::Busy);
        }
        if mac.physical_exhausted || mac.physical_sequence == u32::MAX {
            return Err(FeedbackError::GenerationExhausted);
        }
        if !mac.dltime.is_valid() {
            return Err(FeedbackError::InvalidTime);
        }
        Ok(())
    }

    fn retain(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        payload: Payload<R>,
        source: Source,
        receipt: Option<R>,
    ) -> AttemptId {
        mac.physical_sequence += 1;
        let attempt = AttemptId {
            epoch: mac.physical_epoch,
            sequence: mac.physical_sequence,
        };
        mac.physical_active = Some(attempt);
        self.retained = Some(Retained {
            attempt,
            payload,
            source,
            receipt,
            cancelled: false,
        });
        attempt
    }

    pub fn select_reserved(&mut self, mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>) -> Result<Selection<R>, FeedbackError> {
        self.available(mac)?;
        if mac.admission == AdmissionMode::ReceiveOnly {
            return Ok(Selection::Refused {
                reason: GrantError::ReceiveOnly,
                receipt: None,
            });
        }
        let Some(plan) = mac.reserved_tx.as_ref() else {
            return Ok(Selection::Deferred);
        };
        let index = plan.next;
        let final_block = usize::from(index) + 1 == plan.blocks.as_slice().len();
        let time = plan.slots[usize::from(index)];
        let delta = mac.dltime.add_timeslots(2).diff(time);
        if delta < 0 {
            return Ok(Selection::Deferred);
        }
        if delta > 0 {
            let receipt = mac.reserved_tx.take().and_then(|plan| plan.tx_reporter);
            return Ok(Selection::Refused {
                reason: GrantError::MissedSlot,
                receipt,
            });
        }
        let burst = Burst {
            time,
            block: plan.blocks.as_slice()[usize::from(index)].clone(),
            channel: Channel::SchF,
            scrambling_code: plan.scrambling_code,
            receipt: None,
        };
        // The entire transfer's receipt follows the immutable outstanding block,
        // not a mutable future plan that cancellation/reset can replace.
        let receipt = mac.reserved_tx.as_mut().and_then(|plan| plan.tx_reporter.take());
        let attempt = self.retain(mac, Payload::Signalling(burst), Source::Reserved { index, final_block }, receipt);
        Ok(Selection::Selected { attempt })
    }

    /// Installs/selects a fragment grant without consuming anything while busy.
    pub fn select_fragment(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        grant: Option<Grant>,
    ) -> Result<Selection<R>, FeedbackError> {
        self.available(mac)?;
        if mac.admission == AdmissionMode::ReceiveOnly {
            return Ok(Selection::Refused {
                reason: GrantError::ReceiveOnly,
                receipt: None,
            });
        }
        match mac.grant_fragment(grant) {
            None => Ok(Selection::Deferred),
            Some(FragmentAction::Rejected { reason, receipt }) => Ok(Selection::Refused { reason, receipt }),
            Some(FragmentAction::Reserved) => self.select_reserved(mac),
            Some(FragmentAction::Transmit(burst)) => {
                let receipt = burst.receipt;
                let attempt = self.retain(mac, Payload::Signalling(burst), Source::Direct, receipt);
                Ok(Selection::Selected { attempt })
            }
        }
    }

    pub fn select_traffic(&mut self, mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>) -> Result<Selection<R>, FeedbackError> {
        self.available(mac)?;
        if mac.admission == AdmissionMode::ReceiveOnly {
            return Ok(Selection::Refused {
                reason: GrantError::ReceiveOnly,
                receipt: None,
            });
        }
        let Some(burst) = mac.traffic() else {
            return Ok(Selection::Deferred);
        };
        let receipt = burst.stolen.as_ref().and_then(|block| block.tx_reporter);
        let attempt = self.retain(mac, Payload::Traffic(burst), Source::Traffic, receipt);
        Ok(Selection::Selected { attempt })
    }

    /// Adapter bridge for an already selected legacy direct fragment. Failure
    /// returns the entire burst to its caller, rather than losing its payload.
    pub fn retain_direct(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        burst: Burst<R>,
    ) -> Result<AttemptId, (FeedbackError, Burst<R>)> {
        if let Err(error) = self.available(mac) {
            return Err((error, burst));
        }
        if !burst.time.is_valid() {
            return Err((FeedbackError::InvalidTime, burst));
        }
        if mac.admission == AdmissionMode::ReceiveOnly {
            return Err((FeedbackError::Busy, burst));
        }
        let receipt = burst.receipt;
        Ok(self.retain(mac, Payload::Signalling(burst), Source::Direct, receipt))
    }

    /// Revokes further transport/protocol work, but does not free the retained
    /// payload. A later terminal outcome must still close this exact attempt.
    pub fn cancel(&mut self, mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>, attempt: AttemptId) -> Result<(), FeedbackError> {
        let retained = self
            .retained
            .as_mut()
            .filter(|retained| retained.attempt == attempt)
            .ok_or(FeedbackError::StaleAttempt)?;
        retained.cancelled = true;
        if mac.physical_active == Some(attempt) {
            mac.physical_active = None;
            if matches!(retained.source, Source::Reserved { .. }) {
                mac.reserved_tx = None;
            }
        }
        Ok(())
    }

    /// Deferred keeps ownership/backpressure. Every terminal outcome returns
    /// the payload. A stale/cancelled old outcome never mutates a newer MAC.
    pub fn physical_feedback(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        attempt: AttemptId,
        disposition: Disposition,
    ) -> Result<Option<Completion<R>>, FeedbackError> {
        if disposition == Disposition::Deferred {
            self.retained_for(attempt)?;
            return Ok(None);
        }
        let closed = self.close(
            mac,
            attempt,
            disposition == Disposition::Complete,
            matches!(disposition, Disposition::Complete | Disposition::RestoreFailed),
        )?;
        Ok(Some(Completion {
            attempt,
            disposition,
            payload: closed.payload,
            receipt: closed.receipt,
            receipt_complete: closed.receipt_complete,
            cancelled: closed.cancelled,
            state_applied: closed.state_applied,
        }))
    }

    /// Explicit eager desktop-generation bridge. This advances legacy protocol
    /// state after generation, never supplies physical `Complete`, and must not
    /// be used as evidence for the strict physical contract.
    pub fn legacy_generation_complete(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        attempt: AttemptId,
    ) -> Result<LegacyCompletion<R>, FeedbackError> {
        let closed = self.close(mac, attempt, true, true)?;
        Ok(LegacyCompletion {
            attempt,
            payload: closed.payload,
            receipt: closed.receipt,
            receipt_complete: closed.receipt_complete,
            cancelled: closed.cancelled,
            state_applied: closed.state_applied,
        })
    }

    fn retained_for(&self, attempt: AttemptId) -> Result<&Retained<R>, FeedbackError> {
        self.retained
            .as_ref()
            .filter(|retained| retained.attempt == attempt)
            .ok_or(FeedbackError::StaleAttempt)
    }

    fn close(
        &mut self,
        mac: &mut MacEngine<R, TRANSFERS, STOLEN, AUDIO, GROUPS>,
        attempt: AttemptId,
        advance: bool,
        receipt_completed: bool,
    ) -> Result<Closed<R>, FeedbackError> {
        let retained = self.retained_for(attempt)?;
        let state_applied = !retained.cancelled && mac.physical_active == Some(attempt) && mac.physical_epoch == attempt.epoch;
        let receipt_complete = receipt_completed && !matches!(retained.source, Source::Reserved { final_block: false, .. });
        let mut retained = self.retained.take().unwrap();
        if state_applied {
            mac.physical_active = None;
            if let Source::Reserved { index, .. } = retained.source {
                if advance && let Some(plan) = mac.reserved_tx.as_mut().filter(|plan| plan.next == index) {
                    plan.next += 1;
                    if usize::from(plan.next) == plan.blocks.as_slice().len() {
                        mac.reserved_tx = None;
                    } else {
                        plan.tx_reporter = retained.receipt.take();
                    }
                } else {
                    mac.reserved_tx = None;
                }
            }
        }
        Ok(Closed {
            payload: retained.payload,
            receipt: retained.receipt,
            receipt_complete,
            cancelled: retained.cancelled || !state_applied,
            state_applied,
        })
    }
}

#[cfg(test)]
#[path = "ownership_tests.rs"]
mod tests;

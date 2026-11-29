//! Exact decoded-block identities for synchronous early/full receive delivery.
//! Commit only after successful canonical delivery, including downstream
//! backpressure checks. A failed probe is never a consumed block.
use crate::types::TdmaTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlChannel {
    Bsch,
    Aach,
    SchHd,
    SchF,
    Stch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Full,
    First,
    Second,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockIdentity {
    pub receive_epoch: u32,
    pub cell_epoch: u32,
    pub slot: TdmaTime,
    pub channel: ControlChannel,
    pub block: Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveError {
    InvalidIdentity,
    Stale,
    SlotNotBegun,
    AlreadyConsumed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotDisposition {
    Advanced,
    Gap(u32),
    Duplicate,
}

pub struct BlockTracker {
    receive_epoch: u32,
    cell_epoch: u32,
    slot: Option<TdmaTime>,
    consumed: u16,
}

impl BlockTracker {
    pub fn new(receive_epoch: u32, cell_epoch: u32) -> Result<Self, ReceiveError> {
        if receive_epoch == 0 || cell_epoch == 0 {
            return Err(ReceiveError::InvalidIdentity);
        }
        Ok(Self {
            receive_epoch,
            cell_epoch,
            slot: None,
            consumed: 0,
        })
    }

    /// Epochs must advance without reuse. This revokes old delivery tickets.
    pub fn reset(&mut self, receive_epoch: u32, cell_epoch: u32) -> Result<(), ReceiveError> {
        if receive_epoch < self.receive_epoch || (receive_epoch == self.receive_epoch && cell_epoch <= self.cell_epoch) {
            return Err(ReceiveError::Stale);
        }
        *self = Self::new(receive_epoch, cell_epoch)?;
        Ok(())
    }

    /// Advance/tick the protocol stack only on Advanced/Gap, never Duplicate.
    /// Gaps are not synthetic access opportunities.
    pub fn begin_slot(&mut self, receive_epoch: u32, cell_epoch: u32, slot: TdmaTime) -> Result<SlotDisposition, ReceiveError> {
        self.validate_epochs(receive_epoch, cell_epoch)?;
        if !slot.is_valid() {
            return Err(ReceiveError::InvalidIdentity);
        }
        let delta = self.slot.map_or(1, |previous| slot.diff(previous));
        if delta < 0 {
            return Err(ReceiveError::Stale);
        }
        if delta == 0 {
            return Ok(SlotDisposition::Duplicate);
        }
        self.slot = Some(slot);
        self.consumed = 0;
        Ok(if delta == 1 {
            SlotDisposition::Advanced
        } else {
            SlotDisposition::Gap(delta as u32)
        })
    }

    pub fn eligible(&self, identity: BlockIdentity) -> Result<(), ReceiveError> {
        self.validate_epochs(identity.receive_epoch, identity.cell_epoch)?;
        let mask = identity.mask()?;
        if self.slot != Some(identity.slot) {
            return Err(ReceiveError::SlotNotBegun);
        }
        if self.consumed & mask != 0 {
            return Err(ReceiveError::AlreadyConsumed);
        }
        Ok(())
    }

    pub fn commit(&mut self, identity: BlockIdentity) -> Result<(), ReceiveError> {
        self.eligible(identity)?;
        self.consumed |= identity.mask()?;
        Ok(())
    }

    fn validate_epochs(&self, receive_epoch: u32, cell_epoch: u32) -> Result<(), ReceiveError> {
        if (receive_epoch, cell_epoch) != (self.receive_epoch, self.cell_epoch) {
            return Err(ReceiveError::Stale);
        }
        Ok(())
    }
}

impl BlockIdentity {
    fn mask(self) -> Result<u16, ReceiveError> {
        let index = match (self.channel, self.block) {
            (ControlChannel::Bsch, Block::Full) => 0,
            (ControlChannel::Aach, Block::Full) => 1,
            (ControlChannel::SchF, Block::Full) => 2,
            (ControlChannel::SchHd, Block::First) => 3,
            (ControlChannel::SchHd, Block::Second) => 4,
            (ControlChannel::Stch, Block::First) => 5,
            (ControlChannel::Stch, Block::Second) => 6,
            _ => return Err(ReceiveError::InvalidIdentity),
        };
        if !self.slot.is_valid() {
            return Err(ReceiveError::InvalidIdentity);
        }
        Ok(1 << index)
    }

    /// Consult after canonical RESOURCE validation, before decoding half two.
    /// LI63 also starts reassembly; stealing is independent of address routing.
    pub fn second_half_stolen(self, resource: super::downlink::Resource) -> Result<Option<bool>, ReceiveError> {
        self.mask()?;
        Ok((self.channel == ControlChannel::Stch && self.block == Block::First).then_some(matches!(resource.length_ind, 62 | 63)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_success_consumption_epochs_and_full_slot_validation() {
        let slot = TdmaTime::default();
        let mut tracker = BlockTracker::new(1, 1).unwrap();
        assert_eq!(tracker.begin_slot(1, 1, slot), Ok(SlotDisposition::Advanced));
        let first = BlockIdentity {
            receive_epoch: 1,
            cell_epoch: 1,
            slot,
            channel: ControlChannel::Stch,
            block: Block::First,
        };
        assert!(tracker.eligible(first).is_ok());
        // An unsuccessful early decode never commits.
        assert!(super::super::downlink::resource(crate::types::BitView::new(&[0], 8).unwrap()).is_err());
        assert!(tracker.eligible(first).is_ok());
        super::super::downlink::resource(crate::types::BitView::new(&[0, 0], 16).unwrap()).unwrap();
        tracker.commit(first).unwrap();
        assert_eq!(tracker.eligible(first), Err(ReceiveError::AlreadyConsumed));
        assert!(
            tracker
                .eligible(BlockIdentity {
                    block: Block::Second,
                    ..first
                })
                .is_ok()
        );
        assert_eq!(tracker.begin_slot(1, 1, slot), Ok(SlotDisposition::Duplicate));
        assert_eq!(
            tracker.eligible(BlockIdentity {
                channel: ControlChannel::SchF,
                ..first
            }),
            Err(ReceiveError::InvalidIdentity)
        );
        let full = BlockIdentity {
            channel: ControlChannel::SchF,
            block: Block::Full,
            ..first
        };
        tracker.commit(full).unwrap();
        assert_eq!(tracker.eligible(full), Err(ReceiveError::AlreadyConsumed));
        tracker.reset(2, 1).unwrap();
        assert_eq!(tracker.eligible(first), Err(ReceiveError::Stale));
        assert_eq!(tracker.begin_slot(2, 1, slot), Ok(SlotDisposition::Advanced));
        assert_eq!(tracker.begin_slot(2, 1, slot.add_timeslots(3)), Ok(SlotDisposition::Gap(3)));
        assert_eq!(tracker.begin_slot(2, 1, slot), Err(ReceiveError::Stale));
    }
}

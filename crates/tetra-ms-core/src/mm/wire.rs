//! MM wire layouts shared with the application PDU representations.

use super::{
    ClassOfMs, Config, Error, GROUP_CLASS_OF_USAGE, GroupAttachments, GroupList, GroupOperation, GroupRequest, GroupSet,
    LocationUpdateType, MAX_GROUPS, RegistrationConfig,
};
use tetra_ms_types::bits::{BitError, BitView, MAX_PDU_BITS, PackedBits};

pub(super) enum Downlink<'a> {
    Authentication(super::authentication::Message),
    Accept {
        temporary: bool,
        groups: Option<GroupElements<'a>>,
        default_group_lifetime: u8,
        authentication: Option<super::authentication::Message>,
    },
    Command {
        report: bool,
        mni: Option<u32>,
    },
    Reject {
        cause: u8,
    },
    GroupAck {
        all_accepted: bool,
        groups: GroupElements<'a>,
    },
}

/// Validated, borrowed repetitions. Do not copy two complete group arrays through
/// the decoder and dispatcher before the procedure actually needs their values.
pub(super) struct GroupElements<'a> {
    bits: Option<BitView<'a>>,
}

impl<'a> GroupElements<'a> {
    fn empty() -> Self {
        Self { bits: None }
    }

    fn parse(element: Reader<'a>) -> Result<Self, Error> {
        let groups = Self { bits: Some(element.bits) };
        groups.visit(|_, _, _, _| Ok(()))?;
        Ok(groups)
    }

    pub(super) fn attachments(&self, attached: &mut GroupAttachments) -> Result<(), Error> {
        self.visit(|detachment, gssi, lifetime, class| if detachment { Ok(()) } else { attached.push(gssi, lifetime, class) })
    }

    pub(super) fn collect(&self, attached: &mut GroupAttachments, detached: &mut GroupList) -> Result<(), Error> {
        self.visit(|detachment, gssi, lifetime, class| {
            if detachment {
                detached.push(gssi)
            } else {
                attached.push(gssi, lifetime, class)
            }
        })
    }

    fn visit(&self, mut consume: impl FnMut(bool, u32, u8, u8) -> Result<(), Error>) -> Result<(), Error> {
        let Some(bits) = self.bits else { return Ok(()) };
        let mut element = Reader::new(bits);
        let count = element.read(6)?;
        for _ in 0..count {
            let detachment = element.read(1)? != 0;
            let (lifetime, class) = if detachment {
                element.skip(2)?;
                (0, 0)
            } else {
                (element.read(2)? as u8, element.read(3)? as u8)
            };
            let address_type = element.read(2)?;
            let gssi = if address_type != 2 { Some(element.read(24)?) } else { None };
            if address_type == 1 || address_type == 3 {
                element.skip(24)?;
            }
            if address_type == 2 || address_type == 3 {
                element.skip(24)?;
            }
            if let Some(gssi) = gssi {
                consume(detachment, gssi, lifetime, class)?;
            }
        }
        element.exact_end()
    }
}

struct Reader<'a> {
    bits: BitView<'a>,
    pos: u16,
}

impl<'a> Reader<'a> {
    fn new(bits: BitView<'a>) -> Self {
        Self { bits, pos: 0 }
    }

    fn read(&mut self, width: u8) -> Result<u32, Error> {
        let value = self.bits.read(self.pos, width)?;
        self.pos += u16::from(width);
        Ok(value)
    }

    fn skip(&mut self, width: u16) -> Result<(), Error> {
        self.bits.window(self.pos, width)?;
        self.pos += width;
        Ok(())
    }

    fn type2(&mut self, obit: bool, width: u8) -> Result<Option<u32>, Error> {
        if obit && self.read(1)? != 0 {
            Ok(Some(self.read(width)?))
        } else {
            Ok(None)
        }
    }

    fn element(&mut self, obit: bool, id: u32) -> Result<Option<Reader<'a>>, Error> {
        if !obit || self.bits.read(self.pos, 1)? == 0 {
            return Ok(None);
        }
        if self.bits.read(self.pos + 1, 4)? != id {
            return Ok(None);
        }
        self.skip(5)?;
        let len = self.read(11)? as u16;
        let bits = self.bits.window(self.pos, len)?;
        self.pos += len;
        Ok(Some(Reader::new(bits)))
    }

    fn generic(&mut self, obit: bool, id: u32, repeated: bool) -> Result<(), Error> {
        if let Some(mut item) = self.element(obit, id)?
            && repeated
        {
            item.read(6)?;
        }
        Ok(())
    }

    fn end(&mut self, obit: bool) -> Result<(), Error> {
        if obit && self.read(1)? != 0 {
            return Err(Error::InvalidPdu);
        }
        Ok(())
    }

    fn exact_end(&self) -> Result<(), Error> {
        if self.pos == self.bits.len() {
            Ok(())
        } else {
            Err(Error::InvalidPdu)
        }
    }
}

#[inline(never)]
pub(super) fn decode(bits: BitView<'_>) -> Result<Downlink<'_>, Error> {
    let mut r = Reader::new(bits);
    match r.read(4)? as u8 {
        1 => Ok(Downlink::Authentication(super::authentication::decode(bits)?)),
        5 => {
            let temporary = r.read(3)? == 1;
            let obit = r.read(1)? != 0;
            for width in [24, 24, 16, 14, 6] {
                r.type2(obit, width)?;
            }
            let security = r
                .element(obit, 2)?
                .map(|element| super::authentication::registration_result(element.bits, true))
                .transpose()?;
            r.generic(obit, 3, false)?;
            let groups = if let Some(mut item) = r.element(obit, 5)? {
                item.skip(2)?;
                let nested_obit = item.read(1)? != 0;
                let result = if let Some(groups) = item.element(nested_obit, 7)? {
                    GroupElements::parse(groups)?
                } else {
                    GroupElements::empty()
                };
                item.end(nested_obit)?;
                item.exact_end()?;
                Some(result)
            } else {
                None
            };
            let default_group_lifetime = match r.element(obit, 1)? {
                Some(mut item) => {
                    let lifetime = item.read(2)? as u8;
                    item.exact_end()?;
                    lifetime
                }
                None => 0,
            };
            let authentication = r
                .element(obit, 10)?
                .map(|element| super::authentication::registration_result(element.bits, false))
                .transpose()?;
            if authentication.is_some() && security.is_some() {
                return Err(Error::InvalidPdu);
            }
            r.generic(obit, 12, true)?;
            r.generic(obit, 13, false)?;
            r.generic(obit, 15, false)?;
            r.end(obit)?;
            Ok(Downlink::Accept {
                temporary,
                groups,
                default_group_lifetime,
                authentication: authentication.or(security),
            })
        }
        6 | 7 => {
            let kind = bits.read(0, 4)?;
            let (report, cause) = if kind == 6 {
                (r.read(1)? != 0, 0)
            } else {
                r.skip(3)?;
                (false, r.read(5)? as u8)
            };
            if r.read(1)? != 0 {
                r.skip(10)?;
            }
            let obit = r.read(1)? != 0;
            let mni = r.type2(obit, 24)?;
            r.generic(obit, 13, false)?;
            r.generic(obit, 15, false)?;
            r.end(obit)?;
            if kind == 6 {
                Ok(Downlink::Command { report, mni })
            } else {
                Ok(Downlink::Reject { cause })
            }
        }
        11 => {
            let all_accepted = r.read(1)? == 0;
            r.skip(1)?;
            let obit = r.read(1)? != 0;
            r.generic(obit, 15, false)?;
            let groups = if let Some(groups) = r.element(obit, 7)? {
                GroupElements::parse(groups)?
            } else {
                GroupElements::empty()
            };
            r.generic(obit, 12, true)?;
            r.end(obit)?;
            Ok(Downlink::GroupAck { all_accepted, groups })
        }
        other => Err(Error::UnsupportedPdu(other)),
    }
}

fn element_header(bits: &mut PackedBits, id: u32, payload_len: u16) -> Result<(), Error> {
    if payload_len > 2047 {
        return Err(Error::GroupCapacity);
    }
    bits.push(1, 1)?;
    bits.push(4, id)?;
    bits.push(11, u32::from(payload_len))?;
    Ok(())
}

pub(super) fn groups(bits: &mut PackedBits, detach_all: bool, requests: &[GroupRequest]) -> Result<(), Error> {
    if requests.len() > MAX_GROUPS {
        return Err(Error::GroupCapacity);
    }
    // Six-bit count; attach entries are 1+3+2+24 bits, detach 1+2+2+24.
    let payload_len = 6 + requests
        .iter()
        .map(|request| match request.operation {
            GroupOperation::Attach { .. } => 30,
            GroupOperation::Detach { .. } => 29,
        })
        .sum::<u16>();
    bits.push(4, 7)?;
    bits.push(1, 0)?;
    bits.push(1, u32::from(detach_all))?;
    bits.push(1, 1)?;
    element_header(bits, 8, payload_len)?;
    bits.push(6, requests.len() as u32)?;
    for request in requests {
        if request.gssi > 0xff_ffff {
            return Err(Error::InvalidIdentity);
        }
        match request.operation {
            GroupOperation::Attach { class_of_usage } => {
                bits.push(1, 0)?;
                bits.push(3, u32::from(class_of_usage))?;
            }
            GroupOperation::Detach { reason } => {
                bits.push(1, 1)?;
                bits.push(2, u32::from(reason))?;
            }
        }
        bits.push(2, 0)?;
        bits.push(24, request.gssi)?;
    }
    bits.push(1, 0)?;
    Ok(())
}

fn attachments(bits: &mut PackedBits, groups: &[u32]) -> Result<(), Error> {
    if groups.len() > MAX_GROUPS {
        return Err(Error::GroupCapacity);
    }
    element_header(bits, 8, 6 + 30 * groups.len() as u16)?;
    bits.push(6, groups.len() as u32)?;
    for &gssi in groups {
        bits.push(1, 0)?;
        bits.push(3, u32::from(GROUP_CLASS_OF_USAGE))?;
        bits.push(2, 0)?;
        bits.push(24, gssi)?;
    }
    Ok(())
}

pub(super) fn attach_set(bits: &mut PackedBits, groups: &GroupSet) -> Result<(), Error> {
    bits.push(4, 7)?;
    bits.push(3, 0b001)?; // No report, amendment, optional group list present.
    attachments(bits, groups.as_slice())?;
    bits.push(1, 0)?;
    Ok(())
}

pub(super) fn location_update(
    bits: &mut PackedBits,
    lu: LocationUpdateType,
    identity: Option<Config>,
    groups: &[u32],
    report: bool,
) -> Result<(), Error> {
    if let Some(identity) = identity {
        command_location_update(bits, lu, identity, groups, report, ClassOfMs::DEFAULT)
    } else {
        encode_location_update(bits, lu, false, None, None, None, None, &[], false)
    }
}

pub(super) fn initial_location_update(
    bits: &mut PackedBits,
    lu: LocationUpdateType,
    identity: Config,
    groups: &[u32],
    registration: &RegistrationConfig,
) -> Result<(), Error> {
    registration.validate()?;
    identity.validate()?;
    let initial = registration.initial;
    encode_location_update(
        bits,
        lu,
        initial.request_to_append_la,
        initial.class_of_ms.then_some(registration.class_of_ms),
        initial.energy_saving_mode,
        initial.ssi.then_some(identity.issi),
        initial.mni.then_some(u32::from(identity.mcc) << 14 | u32::from(identity.mnc)),
        if initial.groups { groups } else { &[] },
        false,
    )
}

pub(super) fn command_location_update(
    bits: &mut PackedBits,
    lu: LocationUpdateType,
    identity: Config,
    groups: &[u32],
    report: bool,
    class: ClassOfMs,
) -> Result<(), Error> {
    identity.validate()?;
    encode_location_update(
        bits,
        lu,
        false,
        Some(class),
        None,
        Some(identity.issi),
        Some(u32::from(identity.mcc) << 14 | u32::from(identity.mnc)),
        groups,
        report,
    )
}

#[allow(clippy::too_many_arguments)]
fn encode_location_update(
    bits: &mut PackedBits,
    lu: LocationUpdateType,
    append_la: bool,
    class: Option<ClassOfMs>,
    energy: Option<u8>,
    ssi: Option<u32>,
    mni: Option<u32>,
    groups: &[u32],
    report: bool,
) -> Result<(), Error> {
    if groups.len() > MAX_GROUPS {
        return Err(Error::GroupCapacity);
    }
    if groups.iter().any(|&gssi| gssi > 0xff_ffff) {
        return Err(Error::InvalidIdentity);
    }
    let obit = class.is_some() || energy.is_some() || ssi.is_some() || mni.is_some() || !groups.is_empty() || report;
    let mut len = 10;
    if obit {
        len += 6
            + 24 * u16::from(class.is_some())
            + 3 * u16::from(energy.is_some())
            + 24 * u16::from(ssi.is_some())
            + 24 * u16::from(mni.is_some());
        if !groups.is_empty() {
            len += 42 + 30 * groups.len() as u16;
        }
        if report {
            len += 17;
        }
    }
    if u32::from(bits.len()) + u32::from(len) > u32::from(MAX_PDU_BITS) {
        return Err(BitError::Capacity.into());
    }
    bits.push(4, 2)?;
    bits.push(3, lu as u32)?;
    bits.push(1, u32::from(append_la))?;
    bits.push(1, 0)?; // Cipher control remains off.
    bits.push(1, u32::from(obit))?;
    if !obit {
        return Ok(());
    }
    bits.push(1, u32::from(class.is_some()))?;
    if let Some(class) = class {
        bits.push(24, class.raw())?;
    }
    bits.push(1, u32::from(energy.is_some()))?;
    if let Some(energy) = energy {
        bits.push(3, u32::from(energy))?;
    }
    bits.push(1, 0)?; // LA information layout is not yet verified.
    for identity in [ssi, mni] {
        bits.push(1, u32::from(identity.is_some()))?;
        if let Some(identity) = identity {
            bits.push(24, identity)?;
        }
    }
    if !groups.is_empty() {
        // Mandatory 3 bits + nested header 16 + count 6 + final m-bit.
        element_header(bits, 3, 26 + 30 * groups.len() as u16)?;
        bits.push(3, 0b011)?; // Reserved, detach-all mode, optional elements.
        attachments(bits, groups)?;
        bits.push(1, 0)?;
    }
    if report {
        element_header(bits, 4, 1)?;
        bits.push(1, 0)?;
    }
    bits.push(1, 0)?;
    Ok(())
}

pub(super) fn detach() -> Result<PackedBits, Error> {
    let mut bits = PackedBits::new();
    bits.push(4, 1)?;
    bits.push(1, 0)?;
    Ok(bits)
}

#[cfg(test)]
mod registration_tests {
    use super::*;

    #[test]
    fn initial_encoding_checks_remaining_capacity_before_writing() {
        let identity = Config {
            issi: 1,
            mcc: 0,
            mnc: 0,
            initial_la: 0,
        };
        for remaining in [9, 10] {
            let mut bits = PackedBits::new();
            for _ in 0..MAX_PDU_BITS - remaining {
                bits.push(1, 1).unwrap();
            }
            let before = bits.clone();
            let result = initial_location_update(
                &mut bits,
                LocationUpdateType::ItsiAttach,
                identity,
                &[],
                &RegistrationConfig::DEFAULT,
            );
            if remaining == 9 {
                assert_eq!(result, Err(Error::Bits(BitError::Capacity)));
                assert_eq!(bits, before);
            } else {
                result.unwrap();
                assert_eq!(bits.len(), MAX_PDU_BITS);
            }
        }
    }
}

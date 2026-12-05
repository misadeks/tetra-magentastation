//! Borrowed registration encoding policy; no component storage is added.

use super::{Config, Error, LocationUpdateType, wire};
use tetra_ms_types::bits::PackedBits;

/// Validated 24-bit class-of-MS advertisement (clause 16.10.5).
///
/// Clear-mode profiles may advertise voice, a CLCH-needed requirement and AI
/// version 0..2 (TS 100 392-2 V2.1.1, table 167). Version 3 is retained for the
/// existing default's compatibility, not inferred as assigned by that edition.
/// Other capability claims require implementations outside this MM encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassOfMs(u32);

impl ClassOfMs {
    pub const DEFAULT: Self = Self(0x18_0060);
    pub const VOICE: u32 = 1 << 20;
    pub const E2E_ENCRYPTION_NOT_SUPPORTED: u32 = 1 << 19;
    pub const CLCH_NEEDED: u32 = 1 << 14;
    const VERSION_SHIFT: u32 = 5;
    const VERSION_MASK: u32 = 7 << Self::VERSION_SHIFT;

    pub fn from_raw(raw: u32) -> Result<Self, Error> {
        let version = (raw & Self::VERSION_MASK) >> Self::VERSION_SHIFT;
        if raw > 0xff_ffff || raw & (1 << 3) != 0 || version > 3 {
            return Err(Error::InvalidRegistrationConfig);
        }
        let supported = Self::VOICE | Self::E2E_ENCRYPTION_NOT_SUPPORTED | Self::CLCH_NEEDED | Self::VERSION_MASK;
        if raw & Self::E2E_ENCRYPTION_NOT_SUPPORTED == 0 || raw & !supported != 0 {
            return Err(Error::UnsupportedRegistrationConfig);
        }
        Ok(Self(raw))
    }

    /// Construct a clear-mode advertisement without accepting unsupported
    /// capability bits. The caller owns the truth of voice/version/CLCH values;
    /// configuring this element does not implement or enable those procedures.
    pub fn clear_mode(voice: bool, clch_needed: bool, air_interface_version: u8) -> Result<Self, Error> {
        if air_interface_version > 7 {
            return Err(Error::InvalidRegistrationConfig);
        }
        Self::from_raw(
            Self::E2E_ENCRYPTION_NOT_SUPPORTED
                | if voice { Self::VOICE } else { 0 }
                | if clch_needed { Self::CLCH_NEEDED } else { 0 }
                | (u32::from(air_interface_version) << Self::VERSION_SHIFT),
        )
    }

    pub const fn raw(self) -> u32 {
        self.0
    }

    pub(crate) const fn with_authentication(self) -> Self {
        Self(self.0 | (1 << 9))
    }
}

impl Default for ClassOfMs {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Optional fields on a non-retry registration demand. Identities and groups
/// come from the existing MM configuration/desired group set, not duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InitialRegistration {
    pub class_of_ms: bool,
    pub ssi: bool,
    pub mni: bool,
    pub groups: bool,
    pub request_to_append_la: bool,
    /// Only StayAlive (0) is supported; economy-mode operation is not implemented.
    pub energy_saving_mode: Option<u8>,
}

impl InitialRegistration {
    pub fn validate(self) -> Result<(), Error> {
        match self.energy_saving_mode {
            Some(8..) => Err(Error::InvalidRegistrationConfig),
            Some(1..=7) => Err(Error::UnsupportedRegistrationConfig),
            _ => Ok(()),
        }
    }
}

/// Caller-owned encoding policy. Supply it on each call to
/// [`super::MmCore::handle_with_registration`]; it is never retained.
/// Retries remain minimal and command responses always include the class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RegistrationConfig {
    pub class_of_ms: ClassOfMs,
    pub initial: InitialRegistration,
}

impl RegistrationConfig {
    pub const DEFAULT: Self = Self {
        class_of_ms: ClassOfMs::DEFAULT,
        initial: InitialRegistration {
            class_of_ms: false,
            ssi: false,
            mni: false,
            groups: false,
            request_to_append_la: false,
            energy_saving_mode: None,
        },
    };

    pub fn validate(&self) -> Result<(), Error> {
        self.initial.validate()
    }

    /// Encode a non-retry demand with checked identities/groups. This is the
    /// same bounded encoder used by the engine, not an application PDU codec.
    pub fn encode_initial(&self, lu: LocationUpdateType, identity: Config, groups: &[u32]) -> Result<PackedBits, Error> {
        self.validate()?;
        identity.validate()?;
        let mut bits = PackedBits::new();
        wire::initial_location_update(&mut bits, lu, identity, groups, self)?;
        Ok(bits)
    }
}

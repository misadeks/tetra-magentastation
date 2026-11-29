use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use tetra_ms_core::mm::{ClassOfMs, Error, InitialRegistration, RegistrationConfig};
use toml::Value;

/// Mobile Station (MS) specific configuration.
///
/// Only relevant when `stack_mode = "Ms"`. The MS reuses `net_info` (home MCC/MNC)
/// and optional legacy `cell_info` seed values for radio configuration; this
/// section holds the MS identity and affiliation.
///
/// MM capability advertisement is distinct from PHY power class and from the
/// subscriber class used for cell access.
#[derive(Debug, Clone)]
pub struct CfgMs {
    /// Own Individual Short Subscriber Identity (ISSI), 24 bits. The MS address.
    pub issi: u32,

    /// Subscriber class this MS belongs to (1-16). Used to check cell access
    /// permission against the cell `subscriber_class` bitmask advertised in
    /// D-MLE-SYSINFO (ref. EN 300 392-2 clause 18.4.2.2).
    pub subscriber_class: u8,

    /// Group identities (GSSIs) to attach to once registered (ref. clause 16
    /// group identity attachment). Empty does not disable uplink registration.
    pub attach_groups: Vec<u32>,

    pub registration: CfgMmRegistration,
}

/// Device-agnostic MM encoding options, validated by the portable authority.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct CfgMmRegistration {
    pub class_of_ms: u32,
    pub initial_class_of_ms: bool,
    pub initial_ssi: bool,
    pub initial_mni: bool,
    pub initial_groups: bool,
    pub request_to_append_la: bool,
    pub energy_saving_mode: Option<u8>,
}

impl Default for CfgMmRegistration {
    fn default() -> Self {
        Self {
            class_of_ms: ClassOfMs::DEFAULT.raw(),
            initial_class_of_ms: false,
            initial_ssi: false,
            initial_mni: false,
            initial_groups: false,
            request_to_append_la: false,
            energy_saving_mode: None,
        }
    }
}

impl CfgMmRegistration {
    pub fn to_core(&self) -> Result<RegistrationConfig, Error> {
        let config = RegistrationConfig {
            class_of_ms: ClassOfMs::from_raw(self.class_of_ms)?,
            initial: InitialRegistration {
                class_of_ms: self.initial_class_of_ms,
                ssi: self.initial_ssi,
                mni: self.initial_mni,
                groups: self.initial_groups,
                request_to_append_la: self.request_to_append_la,
                energy_saving_mode: self.energy_saving_mode,
            },
        };
        config.validate()?;
        Ok(config)
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct CfgMsDto {
    pub issi: u32,
    pub subscriber_class: Option<u8>,
    pub attach_groups: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registration: Option<CfgMmRegistration>,

    #[serde(flatten, skip_serializing_if = "HashMap::is_empty")]
    pub extra: HashMap<String, Value>,
}

pub fn ms_dto_to_cfg(dto: CfgMsDto) -> CfgMs {
    CfgMs {
        issi: dto.issi,
        subscriber_class: dto.subscriber_class.unwrap_or(1),
        attach_groups: dto.attach_groups.unwrap_or_default(),
        registration: dto.registration.unwrap_or_default(),
    }
}

/// Inverse of [`ms_dto_to_cfg`] for TOML write-back (Plane B, non-standard).
pub fn cfg_to_ms_dto(ms: &CfgMs) -> CfgMsDto {
    CfgMsDto {
        issi: ms.issi,
        subscriber_class: Some(ms.subscriber_class),
        attach_groups: Some(ms.attach_groups.clone()),
        registration: (ms.registration != CfgMmRegistration::default()).then(|| ms.registration.clone()),
        extra: HashMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::magentastation::{from_toml_str, to_toml_string};

    const BASE: &str = r#"
config_version = "0.7"
stack_mode = "Ms"
[phy_io]
backend = "None"
[net_info]
mcc = 2
mnc = 3
[ms]
issi = 1
"#;

    #[test]
    fn mm_registration_defaults_and_configured_writeback_roundtrip() {
        let default = from_toml_str(BASE).unwrap();
        assert_eq!(
            default.ms.as_ref().unwrap().registration.to_core().unwrap(),
            RegistrationConfig::DEFAULT
        );
        assert!(!to_toml_string(&default).unwrap().contains("[ms.registration]"));
        let text = format!(
            "{BASE}\n[ms.registration]\nclass_of_ms = 0x080000\ninitial_class_of_ms = true\n\
            initial_ssi = true\ninitial_mni = true\ninitial_groups = true\nrequest_to_append_la = true\nenergy_saving_mode = 0\n"
        );
        let config = from_toml_str(&text).unwrap();
        assert_eq!(
            config.ms.as_ref().unwrap().registration.to_core().unwrap().class_of_ms.raw(),
            0x08_0000
        );
        let rendered = to_toml_string(&config).unwrap();
        let restored = from_toml_str(&rendered).unwrap();
        assert_eq!(config.ms.unwrap().registration, restored.ms.unwrap().registration);
    }

    #[test]
    fn mm_registration_invalid_or_unsupported_values_are_not_ignored() {
        for field in [
            "class_of_ms = 0x180068",
            "class_of_ms = 0x1000000",
            "class_of_ms = 0x100060",
            "class_of_ms = 0x180061",
            "energy_saving_mode = 1",
            "energy_saving_mode = 8",
            "energy_saving_mode = 256",
            "cipher_control = true",
            "la_information = 1",
        ] {
            assert!(from_toml_str(&format!("{BASE}\n[ms.registration]\n{field}\n")).is_err(), "{field}");
        }
    }
}

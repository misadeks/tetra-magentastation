use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
pub use tetra_config::magentastation::{CfgMmRegistration as Registration, PhyBackend};

pub const DOCUMENT_VERSION: u32 = 2;
pub const MAX_DOCUMENT_BYTES: usize = 768 * 1024;
pub const MAX_OBJECTS: usize = 4096;

/// Radio programming only. Device hardware, listeners, logging and secrets belong to host TOML.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationDocument {
    pub schema_version: u32,
    pub subscriber: Subscriber,
    #[serde(default)]
    pub legacy_seeds: LegacySeeds,
    pub codeplug: Codeplug,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subscriber {
    pub issi: u32,
    pub subscriber_class: u8,
    #[serde(default)]
    pub registration: Registration,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceConfig {
    pub backend: PhyBackend,
    pub soapysdr: Option<SoapyDevice>,
}

/// Compatibility name for host-side consumers; never a StationDocument field.
pub type Device = DeviceConfig;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoapyDevice {
    pub selector: Option<String>,
    pub sample_rate: Option<f64>,
    pub ppm_error: f64,
    pub rx_channel: Option<usize>,
    pub tx_channel: Option<usize>,
    pub rx_antenna: Option<String>,
    pub tx_antenna: Option<String>,
    #[serde(default)]
    pub rx_gains: BTreeMap<String, f64>,
    #[serde(default)]
    pub tx_gains: BTreeMap<String, f64>,
}

/// Authored diagnostic values, not received serving-cell state.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LegacySeeds {
    pub initial_downlink_hz: Option<f64>,
    pub initial_uplink_hz: Option<f64>,
    pub cell: CellSeed,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CellSeed {
    pub main_carrier: u16,
    pub band: u8,
    pub offset_hz: i16,
    pub duplex_index: u8,
    pub custom_duplex_spacing: Option<u32>,
    pub reverse_operation: bool,
    pub location_area: u16,
    pub colour_code: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Codeplug {
    pub id: String,
    pub home_network: String,
    pub networks: Vec<Network>,
    #[serde(default)]
    pub folders: Vec<Folder>,
    #[serde(default)]
    pub talkgroups: Vec<Talkgroup>,
    #[serde(default)]
    pub frequency_lists: Vec<FrequencyList>,
    /// Ordered stable frequency-list IDs; unused lists remain editable programming.
    #[serde(default)]
    pub acquisition: Vec<String>,
    #[serde(default)]
    pub scanlists: Vec<Scanlist>,
    #[serde(default)]
    pub startup: Startup,
    #[serde(default)]
    pub gateways: Vec<Gateway>,
    #[serde(default)]
    pub contacts: Vec<Contact>,
    #[serde(default)]
    pub features: Features,
    #[serde(default)]
    pub legacy: LegacyHints,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub id: String,
    pub name: Option<String>,
    pub order: u32,
    pub mcc: u16,
    pub mnc: u16,
    /// Imported data only. Current cell selection does not rank by this value.
    pub priority_hint: u32,
    /// Network-specific spacing overrides; unlisted indices use standardized band defaults.
    #[serde(default)]
    pub duplex: BTreeMap<u8, u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub order: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Talkgroup {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub gssi: u32,
    pub folder: Option<String>,
    /// Stored only: the current startup affiliation adapter uses its default class.
    pub class_of_usage_hint: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrequencyList {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub source: FrequencySource,
    /// Stored only, not a per-list PHY timer.
    pub dwell_ms_hint: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FrequencySource {
    List {
        frequencies_hz: Vec<u32>,
    },
    Range {
        band: u8,
        start_carrier: u16,
        stop_carrier: u16,
        step: u16,
        offsets_hz: Vec<i16>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scanlist {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub talkgroups: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    pub attach_talkgroups: Vec<String>,
    /// Lossless legacy base membership, including legacy zero. Not a programmed TG.
    pub raw_attach_groups: Vec<u32>,
    pub enabled_scanlists: Vec<String>,
    pub choice: StartupChoice,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HomeSelection {
    pub talkgroup: Option<String>,
    pub folder: Option<String>,
    pub scanlist: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum StartupChoice {
    Programmed { home: HomeSelection },
    LastValid { fallback: HomeSelection },
}

impl Default for StartupChoice {
    fn default() -> Self {
        Self::Programmed {
            home: HomeSelection::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gateway {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub gateway_issi: u32,
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contact {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub callsign: Option<String>,
    pub target: ContactTarget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ContactTarget {
    Issi { issi: u32 },
    External { gateway: String, number: String },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Features {
    pub home_display: Option<HomeDisplay>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeDisplay {
    pub enabled: bool,
    pub pid: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LegacyHints {
    /// All carrier hints are stored-only, including rx_only (NOT a TX inhibit).
    pub carrier_hints: Vec<CarrierHint>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CarrierHint {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub band: u8,
    pub carrier: u16,
    pub offset_hz: i16,
    pub colour_code: Option<u8>,
    pub duplex_index: Option<u8>,
    pub custom_duplex_spacing: Option<u32>,
    pub rx_only_hint: bool,
}

/// Portable projection deliberately excludes subscriber, device, host and shared history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortableCodeplug {
    pub schema_version: u32,
    pub codeplug: Codeplug,
}

impl StationDocument {
    pub fn portable_codeplug(&self) -> PortableCodeplug {
        PortableCodeplug {
            schema_version: DOCUMENT_VERSION,
            codeplug: self.codeplug.clone(),
        }
    }

    pub fn replace_codeplug(&self, portable: PortableCodeplug) -> crate::Result<Self> {
        if portable.schema_version != DOCUMENT_VERSION {
            return Err(crate::invalid("unsupported portable document version"));
        }
        let mut document = self.clone();
        document.codeplug = portable.codeplug;
        Ok(document)
    }
}

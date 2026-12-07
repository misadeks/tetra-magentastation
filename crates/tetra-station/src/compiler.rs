use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tetra_config::magentastation as old;

use crate::{Result, invalid, model::*};

/// Deployment constraints are trusted host input, not remotely editable programming.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetProfile {
    pub target_id: String,
    pub max_scan_candidates: usize,
    pub max_initial_groups: usize,
    pub min_frequency_hz: u32,
    pub max_frequency_hz: u32,
    pub allowed_sample_rates: Vec<u32>,
    pub gain_limits: BTreeMap<String, (f64, f64)>,
}

impl Default for TargetProfile {
    fn default() -> Self {
        Self {
            target_id: "hosted-ms-v1".into(),
            max_scan_candidates: 256,
            max_initial_groups: 63,
            min_frequency_hz: 1,
            max_frequency_hz: u32::MAX,
            allowed_sample_rates: Vec::new(),
            gain_limits: BTreeMap::new(),
        }
    }
}

impl TargetProfile {
    pub fn handset() -> Self {
        Self {
            target_id: "handset-ms-v1".into(),
            max_scan_candidates: 16,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompiledStation {
    /// Internal adapter format only. It never contains host credentials or listener policy.
    pub engine_toml: String,
    /// Normalized radio settings for ordinary value comparison; not persisted or hashed.
    pub engine_settings: serde_json::Value,
    pub target: TargetProfile,
    pub scan_candidates_hz: Vec<u32>,
    pub initial_groups: Vec<u32>,
    pub warnings: Vec<String>,
}

impl CompiledStation {
    pub fn stack_config(&self) -> Result<old::StackConfig> {
        old::from_toml_str(&self.engine_toml).map_err(|_| invalid("compiled engine snapshot failed validation"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult {
    pub document: StationDocument,
    pub contacts: Vec<Contact>,
    /// Explicit migration output, never implicitly installed as host hardware configuration.
    pub host_device: Option<DeviceConfig>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PortableImportResult {
    pub codeplug: Codeplug,
    pub contacts: Vec<Contact>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkDuplex {
    pub mcc: u16,
    pub mnc: u16,
    pub overrides: BTreeMap<u8, u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectiveStation {
    pub engine_toml: String,
    /// Compare with the running engine's settings in host RAM to decide whether restart is needed.
    pub engine_settings: serde_json::Value,
    pub network_duplex: Vec<NetworkDuplex>,
    pub startup_operator: crate::shared::OperatorState,
    pub initial_groups: Vec<u32>,
    pub warnings: Vec<String>,
}

impl EffectiveStation {
    pub fn stack_config(&self) -> Result<old::StackConfig> {
        old::from_toml_str(&self.engine_toml).map_err(|_| invalid("effective engine snapshot failed validation"))
    }

    /// Resolve a serving network explicitly; an unknown MNI is not the home network.
    pub fn duplex_for_network(&self, mcc: u16, mnc: u16) -> Result<old::DuplexTableDto> {
        let network = self
            .network_duplex
            .iter()
            .find(|n| n.mcc == mcc && n.mnc == mnc)
            .ok_or_else(|| invalid("serving network is absent from the compiled codeplug"))?;
        Ok(old::DuplexTableDto {
            overrides: Some(network.overrides.iter().map(|(i, hz)| (*i, *hz)).collect()),
            extra: HashMap::new(),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LegacyExport {
    pub toml: String,
    pub warnings: Vec<String>,
}

/// Explicit compatibility export. Native JSON is required to preserve all stable identities.
pub fn export_legacy(document: &StationDocument) -> Result<LegacyExport> {
    let compiled = compile(document, &TargetProfile::default())?;
    let cp = &document.codeplug;
    if document.legacy_seeds.initial_downlink_hz.is_some() || document.legacy_seeds.initial_uplink_hz.is_some() {
        return Err(invalid(
            "legacy export cannot preserve authored frequency seeds without host hardware; use native StationDocument export",
        ));
    }
    if cp.networks.iter().any(|network| network.duplex != cp.networks[0].duplex) {
        return Err(invalid(
            "legacy 0.7 cannot represent network-specific duplex differences; use native StationDocument export",
        ));
    }
    if cp.startup.choice != StartupChoice::default() {
        return Err(invalid(
            "legacy 0.7 cannot represent home/last-valid startup choices; use native StationDocument export",
        ));
    }
    if cp.acquisition.len() != cp.frequency_lists.len() {
        return Err(invalid(
            "legacy export cannot represent inactive acquisition lists; use native StationDocument export",
        ));
    }
    let mut cfg = compiled.stack_config()?;
    for (i, s) in cfg.codeplug.scanlists.iter_mut().enumerate() {
        let source = cp
            .scanlists
            .iter()
            .find(|source| source.id == s.name)
            .ok_or_else(|| invalid("compiled scanlist identity mismatch"))?;
        s.name = source.name.clone();
        s.order = i as u32;
    }
    cfg.codeplug.frequency_lists = cp
        .acquisition
        .iter()
        .map(|id| {
            let f = cp
                .frequency_lists
                .iter()
                .find(|f| &f.id == id)
                .ok_or_else(|| invalid("acquisition reference is missing"))?;
            let (mode, frequencies, range) = match &f.source {
                FrequencySource::List { frequencies_hz } => (old::FrequencyListMode::List, frequencies_hz.clone(), None),
                FrequencySource::Range {
                    band,
                    start_carrier,
                    stop_carrier,
                    step,
                    offsets_hz,
                } => (
                    old::FrequencyListMode::Range,
                    Vec::new(),
                    Some(old::CfgFrequencyRange {
                        band: *band,
                        start_carrier: *start_carrier,
                        stop_carrier: *stop_carrier,
                        step: *step,
                        offsets: offsets_hz.clone(),
                    }),
                ),
            };
            Ok(old::CfgFrequencyList {
                name: f.name.clone(),
                mode,
                frequencies,
                range,
                dwell_ms: f.dwell_ms_hint,
            })
        })
        .collect::<Result<_>>()?;
    cfg.codeplug.validate().map_err(invalid)?;
    let mut warnings = compiled.warnings;
    warnings.push("shared contacts are not included; export the address book separately".into());
    warnings.push("legacy 0.7 cannot preserve new stable object IDs or separate startup reference forms; native StationDocument JSON is the lossless format".into());
    Ok(LegacyExport {
        toml: old::to_toml_string(&cfg).map_err(invalid)?,
        warnings,
    })
}

fn ids<'a>(values: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for id in values {
        if id.is_empty() || id.len() > 128 || id.trim() != id || id.chars().any(char::is_control) || !seen.insert(id) {
            return Err(invalid(
                "stable IDs must be unique, nonempty, at most 128 bytes and contain no control characters",
            ));
        }
    }
    Ok(())
}

fn unique_refs(values: &[String], exists: impl Fn(&str) -> bool, path: &str) -> Result<()> {
    let mut seen = HashSet::new();
    for value in values {
        if !exists(value) || !seen.insert(value) {
            return Err(invalid(format!("{path}: duplicate or dangling reference")));
        }
    }
    Ok(())
}

fn ordered<T>(items: &[T], key: impl Fn(&T) -> (u32, &str)) -> Vec<&T> {
    let mut result: Vec<_> = items.iter().collect();
    result.sort_by(|a, b| key(a).cmp(&key(b)));
    result
}

/// Validate before materializing any legacy range. Every expansion has a fixed work bound.
fn frequencies(source: &FrequencySource, capacity: usize) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |frequency| {
        if seen.insert(frequency) {
            if out.len() == capacity {
                return Err(invalid("frequency list expansion exceeds target capacity"));
            }
            out.push(frequency);
        }
        Ok(())
    };
    match source {
        FrequencySource::List { frequencies_hz } => {
            if frequencies_hz.is_empty() || frequencies_hz.len() > MAX_OBJECTS || frequencies_hz.contains(&0) {
                return Err(invalid("frequency list must contain 1..=4096 positive frequencies"));
            }
            for frequency in frequencies_hz {
                push(*frequency)?;
            }
        }
        FrequencySource::Range {
            band,
            start_carrier,
            stop_carrier,
            step,
            offsets_hz,
        } => {
            if *band > 8
                || *stop_carrier > 3999
                || start_carrier >= stop_carrier
                || *step == 0
                || offsets_hz.len() > 4
                || offsets_hz.iter().any(|o| !old::LEGAL_FREQ_OFFSETS_HZ.contains(o))
            {
                return Err(invalid("frequency range exceeds band/carrier/step/offset bounds"));
            }
            let offsets: &[i16] = if offsets_hz.is_empty() { &[0] } else { offsets_hz };
            for carrier in (*start_carrier..=*stop_carrier).step_by(usize::from(*step)) {
                for offset in offsets {
                    let hz = i64::from(*band) * 100_000_000 + i64::from(carrier) * 25_000 + i64::from(*offset);
                    push(
                        u32::try_from(hz)
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or_else(|| invalid("nonpositive range frequency"))?,
                    )?;
                }
            }
        }
    }
    Ok(out)
}

pub fn compile(document: &StationDocument, target: &TargetProfile) -> Result<CompiledStation> {
    if document.schema_version != DOCUMENT_VERSION || serde_json::to_vec(document)?.len() > MAX_DOCUMENT_BYTES {
        return Err(invalid("unsupported document version or document exceeds 768 KiB"));
    }
    if target.target_id.is_empty()
        || target.max_scan_candidates == 0
        || target.max_scan_candidates > 256
        || target.max_initial_groups == 0
        || target.max_initial_groups > 63
        || target.min_frequency_hz == 0
        || target.min_frequency_hz > target.max_frequency_hz
    {
        return Err(invalid("invalid target profile or capacity exceeds implemented core"));
    }
    if target.allowed_sample_rates.contains(&0)
        || target
            .gain_limits
            .iter()
            .any(|(name, (min, max))| name.is_empty() || !min.is_finite() || !max.is_finite() || min > max)
    {
        return Err(invalid("target rate/gain constraints are invalid"));
    }
    let cp = &document.codeplug;
    ids(std::iter::once(cp.id.as_str()))?;
    let count = cp.networks.len()
        + cp.folders.len()
        + cp.talkgroups.len()
        + cp.frequency_lists.len()
        + cp.scanlists.len()
        + cp.gateways.len()
        + cp.legacy.carrier_hints.len();
    if count > MAX_OBJECTS {
        return Err(crate::Error::Quota("codeplug objects"));
    }
    ids(cp.networks.iter().map(|x| x.id.as_str()))?;
    ids(cp.folders.iter().map(|x| x.id.as_str()))?;
    ids(cp.talkgroups.iter().map(|x| x.id.as_str()))?;
    ids(cp.frequency_lists.iter().map(|x| x.id.as_str()))?;
    ids(cp.scanlists.iter().map(|x| x.id.as_str()))?;
    ids(cp.gateways.iter().map(|x| x.id.as_str()))?;
    ids(cp.legacy.carrier_hints.iter().map(|x| x.id.as_str()))?;
    let home = cp
        .networks
        .iter()
        .find(|x| x.id == cp.home_network)
        .ok_or_else(|| invalid("codeplug.home_network: dangling reference"))?;
    let tg: HashMap<_, _> = cp.talkgroups.iter().map(|x| (x.id.as_str(), x.gssi)).collect();
    let resolve = |id: &str| tg.get(id).copied().ok_or_else(|| invalid("talkgroup reference is dangling"));
    unique_refs(&cp.acquisition, |id| cp.frequency_lists.iter().any(|x| x.id == id), "acquisition")?;
    unique_refs(&cp.startup.attach_talkgroups, |id| tg.contains_key(id), "startup.attach_talkgroups")?;
    unique_refs(
        &cp.startup.enabled_scanlists,
        |id| cp.scanlists.iter().any(|x| x.id == id),
        "startup.enabled_scanlists",
    )?;

    let mut expanded = HashMap::new();
    for list in &cp.frequency_lists {
        let frequencies = frequencies(&list.source, target.max_scan_candidates)?;
        if frequencies
            .iter()
            .any(|hz| *hz < target.min_frequency_hz || *hz > target.max_frequency_hz)
        {
            return Err(invalid("configured frequency outside deployment target"));
        }
        expanded.insert(list.id.as_str(), frequencies);
    }
    let mut candidates = Vec::new();
    let mut candidate_set = HashSet::new();
    for id in &cp.acquisition {
        for &hz in &expanded[id.as_str()] {
            if candidate_set.insert(hz) {
                if candidates.len() == target.max_scan_candidates {
                    return Err(invalid("deduplicated scan candidates exceed target capacity"));
                }
                candidates.push(hz);
            }
        }
    }
    let seed = &document.legacy_seeds;
    for hz in [seed.initial_downlink_hz, seed.initial_uplink_hz].into_iter().flatten() {
        if !hz.is_finite() || hz < f64::from(target.min_frequency_hz) || hz > f64::from(target.max_frequency_hz) {
            return Err(invalid("authored frequency seed is not finite/positive or outside target"));
        }
    }
    if seed.cell.band > 8
        || seed.cell.main_carrier > 3999
        || seed.cell.duplex_index > 7
        || seed.cell.colour_code > 63
        || !old::LEGAL_FREQ_OFFSETS_HZ.contains(&seed.cell.offset_hz)
    {
        return Err(invalid("legacy cell seed exceeds RF field bounds"));
    }
    let programmed_home = match &cp.startup.choice {
        StartupChoice::Programmed { home } => home,
        StartupChoice::LastValid { fallback } => fallback,
    };
    validate_home(programmed_home, document)?;
    for network in &cp.networks {
        old::duplex_dto_to_cfg(old::DuplexTableDto {
            overrides: Some(network.duplex.iter().map(|(i, hz)| (*i, *hz)).collect()),
            extra: HashMap::new(),
        })
        .map_err(invalid)?;
    }
    let mut base = cp.startup.raw_attach_groups.clone();
    for id in &cp.startup.attach_talkgroups {
        base.push(resolve(id)?);
    }
    if let Some(id) = resolve_home(programmed_home, document)? {
        base.push(resolve(&id)?);
    }
    let lists: Vec<_> = ordered(&cp.scanlists, |x| (x.order, &x.id))
        .into_iter()
        .map(|x| {
            unique_refs(&x.talkgroups, |id| tg.contains_key(id), "scanlist.talkgroups")?;
            Ok(old::CfgScanlist {
                name: x.id.clone(),
                talkgroups: x.talkgroups.iter().map(|id| resolve(id)).collect::<Result<_>>()?,
                active: cp.startup.enabled_scanlists.contains(&x.id) || programmed_home.scanlist.as_ref() == Some(&x.id),
                order: x.order,
            })
        })
        .collect::<Result<_>>()?;
    let codeplug = old::CfgCodeplug {
        folders: cp
            .folders
            .iter()
            .map(|x| old::CfgFolder {
                id: x.id.clone(),
                name: x.name.clone(),
                order: x.order,
            })
            .collect(),
        talkgroups: cp
            .talkgroups
            .iter()
            .map(|x| old::CfgTalkgroup {
                gssi: x.gssi,
                name: x.name.clone(),
                folder: x.folder.clone(),
                class_of_usage: x.class_of_usage_hint,
                order: x.order,
            })
            .collect(),
        networks: ordered(&cp.networks, |x| (x.order, &x.id))
            .into_iter()
            .map(|x| old::CfgNetwork {
                mcc: x.mcc,
                mnc: x.mnc,
                name: x.name.clone(),
                priority: x.priority_hint,
            })
            .collect(),
        frequency_lists: if candidates.is_empty() {
            Vec::new()
        } else {
            vec![old::CfgFrequencyList {
                name: "station-acquisition".into(),
                mode: old::FrequencyListMode::List,
                frequencies: candidates.clone(),
                range: None,
                dwell_ms: 1000,
            }]
        },
        scanlists: lists,
        gateways: cp
            .gateways
            .iter()
            .map(|x| old::CfgGateway {
                id: x.id.clone(),
                name: x.name.clone(),
                gateway_issi: x.gateway_issi,
                prefix: x.prefix.clone(),
            })
            .collect(),
        contacts: Vec::new(),
        home_display: cp.features.home_display.as_ref().map(|x| old::CfgHomeDisplay {
            enabled: x.enabled,
            pid: x.pid,
        }),
        carrier_overrides: cp
            .legacy
            .carrier_hints
            .iter()
            .map(|x| old::CfgCarrierOverride {
                name: x.name.clone(),
                freq_band: x.band,
                main_carrier: x.carrier,
                freq_offset_hz: x.offset_hz,
                colour_code: x.colour_code,
                duplex_index: x.duplex_index,
                custom_duplex_spacing: x.custom_duplex_spacing,
                rx_only: x.rx_only_hint,
            })
            .collect(),
    };
    codeplug.validate().map_err(invalid)?;
    for list in &cp.frequency_lists {
        if list.name.trim().is_empty() || list.dwell_ms_hint == 0 {
            return Err(invalid("frequency list label/dwell hint invalid"));
        }
    }
    let c = &seed.cell;
    let cfg = old::StackConfig {
        stack_mode: old::StackMode::Ms,
        debug_log: None,
        control: None,
        telemetry: None,
        interface: Default::default(),
        phy_io: old::CfgPhyIo {
            backend: PhyBackend::None,
            soapysdr: None,
        },
        net: old::CfgNetInfo {
            mcc: home.mcc,
            mnc: home.mnc,
        },
        cell: old::CfgCellInfo {
            main_carrier: c.main_carrier,
            freq_band: c.band,
            freq_offset_hz: c.offset_hz,
            duplex_spacing_id: c.duplex_index,
            custom_duplex_spacing: c.custom_duplex_spacing,
            reverse_operation: c.reverse_operation,
            location_area: c.location_area,
            colour_code: c.colour_code,
        },
        duplex_table: old::duplex_dto_to_cfg(old::DuplexTableDto {
            overrides: Some(home.duplex.iter().map(|(i, hz)| (*i, *hz)).collect()),
            extra: HashMap::new(),
        })
        .map_err(invalid)?,
        ms: Some(old::CfgMs {
            issi: document.subscriber.issi,
            subscriber_class: document.subscriber.subscriber_class,
            attach_groups: base,
            registration: document.subscriber.registration.clone(),
        }),
        codeplug,
    };
    cfg.validate().map_err(invalid)?;
    let initial_groups: Vec<_> = cfg.initial_groups().map_err(invalid)?.iter().copied().collect();
    if initial_groups.len() > target.max_initial_groups {
        return Err(invalid("initial affiliation exceeds deployment target capacity"));
    }
    // Effective projection is explicit: presentation and stored-only hints never enter it.
    let networks: BTreeSet<_> = cp.networks.iter().map(|n| (n.mcc, n.mnc)).collect();
    let groups: BTreeMap<_, _> = cp.talkgroups.iter().map(|g| (&g.id, g.gssi)).collect();
    let base_policy: BTreeSet<_> = cp
        .startup
        .raw_attach_groups
        .iter()
        .copied()
        .chain(cp.startup.attach_talkgroups.iter().map(|id| tg[id.as_str()]))
        .collect();
    let scanlists: Vec<_> = cfg.codeplug.scanlists.iter().map(|s| (&s.name, &s.talkgroups)).collect();
    let semantics = serde_json::json!({
        "target":target,"subscriber":document.subscriber,
        "seeds":seed,"duplex":network_duplex(document),
        "home":[home.mcc,home.mnc],"networks":networks,"candidates":candidates,
        "groups":groups,"scanlists":scanlists,
        "base_groups":base_policy,
        "base_enabled_scanlists":cp.startup.enabled_scanlists.iter().collect::<BTreeSet<_>>()
    });
    let mut warnings = Vec::new();
    if cp.networks.iter().any(|n| n.priority_hint != 0)
        || cp.frequency_lists.iter().any(|f| f.dwell_ms_hint != 1000)
        || !cp.legacy.carrier_hints.is_empty()
        || cp.talkgroups.iter().any(|g| g.class_of_usage_hint.is_some())
    {
        warnings.push("priority/dwell/carrier/class-of-usage hints are stored only; rx_only is not TX inhibition".into());
    }
    if cp.startup.raw_attach_groups.contains(&0) {
        warnings.push("legacy raw startup GSSI zero is retained (core accepts it); it is not a valid programmed talkgroup".into());
    }
    Ok(CompiledStation {
        engine_toml: old::to_toml_string(&cfg).map_err(invalid)?,
        engine_settings: semantics,
        target: target.clone(),
        scan_candidates_hz: candidates,
        initial_groups,
        warnings,
    })
}

fn network_duplex(document: &StationDocument) -> Vec<NetworkDuplex> {
    let mut networks: Vec<_> = document
        .codeplug
        .networks
        .iter()
        .map(|n| NetworkDuplex {
            mcc: n.mcc,
            mnc: n.mnc,
            overrides: n.duplex.clone(),
        })
        .collect();
    networks.sort_by_key(|n| (n.mcc, n.mnc));
    networks
}

pub fn validate_device(device: &DeviceConfig, target: &TargetProfile) -> Result<()> {
    match (device.backend, &device.soapysdr) {
        (PhyBackend::None, None) => return Ok(()),
        (PhyBackend::SoapySdr, Some(_)) => {}
        _ => {
            return Err(invalid(
                "host device must be explicit None without SDR settings, or SoapySdr with settings",
            ));
        }
    }
    let d = device.soapysdr.as_ref().expect("validated backend");
    if !d.ppm_error.is_finite() || d.sample_rate.is_some_and(|v| !v.is_finite() || v <= 0.0) {
        return Err(invalid("device rate/calibration must be finite and rate positive"));
    }
    if !target.allowed_sample_rates.is_empty()
        && !d
            .sample_rate
            .is_some_and(|rate| target.allowed_sample_rates.iter().any(|v| f64::from(*v) == rate))
    {
        return Err(invalid("sample rate is not explicitly allowed by deployment target"));
    }
    for (direction, gains) in [("rx", &d.rx_gains), ("tx", &d.tx_gains)] {
        for (name, value) in gains {
            if name.is_empty() || name != &name.to_lowercase() || !value.is_finite() {
                return Err(invalid("gain names must be nonempty/lowercase and values finite"));
            }
            if let Some((min, max)) = target.gain_limits.get(&format!("{direction}:{name}"))
                && (!min.is_finite() || !max.is_finite() || min > max || value < min || value > max)
            {
                return Err(invalid("gain violates deployment restriction"));
            }
        }
    }
    Ok(())
}

pub fn validate_home(home: &HomeSelection, document: &StationDocument) -> Result<()> {
    resolve_home(home, document).map(|_| ())
}

fn resolve_home(home: &HomeSelection, document: &StationDocument) -> Result<Option<String>> {
    let cp = &document.codeplug;
    if home.folder.as_ref().is_some_and(|id| !cp.folders.iter().any(|f| &f.id == id))
        || home.scanlist.as_ref().is_some_and(|id| !cp.scanlists.iter().any(|s| &s.id == id))
    {
        return Err(invalid("startup home folder/scanlist reference is missing"));
    }
    if let Some(id) = &home.talkgroup {
        let group = cp
            .talkgroups
            .iter()
            .find(|g| &g.id == id)
            .ok_or_else(|| invalid("startup home talkgroup reference is missing"))?;
        if home.folder.is_some() && group.folder != home.folder {
            return Err(invalid("startup home talkgroup is not in the selected folder"));
        }
        if home
            .scanlist
            .as_ref()
            .is_some_and(|id| !cp.scanlists.iter().any(|s| &s.id == id && s.talkgroups.contains(&group.id)))
        {
            return Err(invalid("startup home talkgroup is not in the selected scanlist"));
        }
        return Ok(Some(id.clone()));
    }
    let scanlist = home.scanlist.as_ref().and_then(|id| cp.scanlists.iter().find(|s| &s.id == id));
    if let Some(folder) = &home.folder {
        return ordered(&cp.talkgroups, |g| (g.order, &g.id))
            .into_iter()
            .find(|g| g.folder.as_ref() == Some(folder) && scanlist.is_none_or(|s| s.talkgroups.contains(&g.id)))
            .map(|g| Some(g.id.clone()))
            .ok_or_else(|| invalid("startup home folder/scanlist scope has no talkgroup"));
    }
    if let Some(scanlist) = scanlist {
        let id = scanlist
            .talkgroups
            .first()
            .ok_or_else(|| invalid("startup home scanlist has no members"))?;
        if !cp.talkgroups.iter().any(|g| &g.id == id) {
            return Err(invalid("startup home scanlist references missing talkgroup"));
        }
        return Ok(Some(id.clone()));
    }
    Ok(None)
}

/// Resolve explicit boot policy. Last-valid uses a complete valid remembered intent or the declared fallback.
pub fn resolve_startup(
    document: &StationDocument,
    remembered: Option<&crate::shared::OperatorState>,
) -> Result<(crate::shared::OperatorState, Vec<String>)> {
    use crate::shared::{OperatorState, validate_operator};
    let (home, warning) = match &document.codeplug.startup.choice {
        StartupChoice::Programmed { home } => (home, None),
        StartupChoice::LastValid { fallback } => {
            validate_home(fallback, document)?;
            if let Some(remembered) = remembered
                && validate_operator(remembered, document).is_ok()
                && validate_home(
                    &HomeSelection {
                        talkgroup: remembered.selected_talkgroup.clone(),
                        folder: remembered.selected_folder.clone(),
                        scanlist: None,
                    },
                    document,
                )
                .is_ok()
            {
                return Ok((remembered.clone(), Vec::new()));
            }
            (
                fallback,
                Some("last-valid startup setting is unavailable or invalid; explicit programmed fallback selected".into()),
            )
        }
    };
    validate_home(home, document)?;
    let mut enabled = document.codeplug.startup.enabled_scanlists.clone();
    if let Some(scanlist) = &home.scanlist
        && !enabled.contains(scanlist)
    {
        enabled.push(scanlist.clone());
    }
    let selected_talkgroup = resolve_home(home, document)?;
    let state = OperatorState {
        manual_talkgroups: selected_talkgroup.iter().cloned().collect(),
        selected_talkgroup,
        selected_folder: home.folder.clone(),
        enabled_scanlists: enabled,
        ..OperatorState::default()
    };
    validate_operator(&state, document)?;
    Ok((state, warning.into_iter().collect()))
}

/// Materialize real host hardware and resolved cold-start intent.
pub fn materialize_engine(
    document: &StationDocument,
    target: &TargetProfile,
    device: &DeviceConfig,
    remembered: Option<&crate::shared::OperatorState>,
) -> Result<EffectiveStation> {
    let (startup_operator, mut warnings) = resolve_startup(document, remembered)?;
    let mut effective = materialize_with_intent(document, target, device, &startup_operator)?;
    warnings.extend(effective.warnings);
    effective.warnings = warnings;
    Ok(effective)
}

/// Same-host restart/Apply preserves explicitly supplied current intent, not cold-boot defaults.
pub fn materialize_with_intent(
    document: &StationDocument,
    target: &TargetProfile,
    device: &DeviceConfig,
    current: &crate::shared::OperatorState,
) -> Result<EffectiveStation> {
    validate_device(device, target)?;
    crate::shared::validate_operator(current, document)?;
    validate_home(
        &HomeSelection {
            talkgroup: current.selected_talkgroup.clone(),
            folder: current.selected_folder.clone(),
            scanlist: None,
        },
        document,
    )?;
    let programming = compile(document, target)?;
    let startup_operator = current.clone();
    let mut resolved = document.clone();
    resolved.codeplug.startup.choice = StartupChoice::default();
    resolved.codeplug.startup.enabled_scanlists = startup_operator.enabled_scanlists.clone();
    for group in &startup_operator.manual_talkgroups {
        if !resolved.codeplug.startup.attach_talkgroups.contains(group) {
            resolved.codeplug.startup.attach_talkgroups.push(group.clone());
        }
    }
    let compiled = compile(&resolved, target)?;
    let mut cfg = compiled.stack_config()?;
    // Operator contributions must remain removable; MM owns this field as permanent base policy.
    let ms = cfg.ms.as_mut().ok_or_else(|| invalid("compiled subscriber is missing"))?;
    ms.attach_groups = document.codeplug.startup.raw_attach_groups.clone();
    for id in &document.codeplug.startup.attach_talkgroups {
        let group = document
            .codeplug
            .talkgroups
            .iter()
            .find(|group| &group.id == id)
            .ok_or_else(|| invalid("base affiliation references missing talkgroup"))?;
        ms.attach_groups.push(group.gssi);
    }
    let seed = &document.legacy_seeds;
    cfg.phy_io = old::CfgPhyIo {
        backend: device.backend,
        soapysdr: device.soapysdr.as_ref().map(|d| old::CfgSoapySdr {
            ul_freq: seed.initial_uplink_hz.unwrap_or(0.0),
            dl_freq: seed
                .initial_downlink_hz
                .unwrap_or_else(|| compiled.scan_candidates_hz.first().copied().map(f64::from).unwrap_or(0.0)),
            dl_freq_seeded: seed.initial_downlink_hz.is_none() && !compiled.scan_candidates_hz.is_empty(),
            ppm_err: d.ppm_error,
            device: d.selector.clone(),
            fs: d.sample_rate,
            rx_ch: d.rx_channel,
            tx_ch: d.tx_channel,
            rx_ant: d.rx_antenna.clone(),
            tx_ant: d.tx_antenna.clone(),
            rx_gains: d.rx_gains.clone().into_iter().collect(),
            tx_gains: d.tx_gains.clone().into_iter().collect(),
        }),
    };
    cfg.validate().map_err(invalid)?;
    let engine_settings = serde_json::json!({"programming":programming.engine_settings,"host_device":device});
    Ok(EffectiveStation {
        engine_toml: old::to_toml_string(&cfg).map_err(invalid)?,
        engine_settings,
        network_duplex: network_duplex(document),
        startup_operator,
        initial_groups: compiled.initial_groups,
        warnings: compiled.warnings,
    })
}

/// Legacy parsing is migration only, never a fallback for an absent store.
pub fn import_legacy(text: &str) -> Result<ImportResult> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(crate::Error::Quota("legacy import bytes"));
    }
    let raw: toml::Value = toml::from_str(text)?;
    if let Some(soapy) = raw.get("phy_io").and_then(|p| p.get("soapysdr")) {
        for field in ["tx_freq", "rx_freq"] {
            if let Some(value) = soapy.get(field) {
                let hz = value.as_float().or_else(|| value.as_integer().map(|v| v as f64));
                if hz.is_none_or(|v| !v.is_finite() || v <= 0.0) {
                    return Err(invalid("authored legacy frequency must be finite and positive; omit an unset seed"));
                }
            }
        }
    }
    if let Some(lists) = raw.get("frequency_list").and_then(toml::Value::as_array) {
        for list in lists {
            let range_mode = list.get("mode").and_then(toml::Value::as_str) == Some("Range");
            if range_mode && list.get("frequencies").is_some() || !range_mode && list.get("range").is_some() {
                return Err(invalid(
                    "legacy list/range fields are mutually exclusive in the typed model; resolve the mixed source explicitly",
                ));
            }
            if let Some(offsets) = list.get("range").and_then(|r| r.get("offsets")).and_then(toml::Value::as_array)
                && offsets.len() > 4
            {
                return Err(invalid("legacy range offset count exceeds bounded compiler input"));
            }
        }
    }
    let cfg = old::from_toml_str(text).map_err(|_| invalid("legacy 0.6/0.7 configuration failed validation"))?;
    let ms = cfg.ms.as_ref().ok_or_else(|| invalid("legacy subscriber is required"))?;
    let c = &cfg.codeplug;
    let group_id = |gssi: u32| format!("tg-{gssi:06x}");
    let legacy_duplex: BTreeMap<_, _> = cfg
        .duplex_table
        .entries()
        .iter()
        .enumerate()
        .filter_map(|(i, hz)| hz.map(|hz| (i as u8, hz)))
        .collect();
    let mut networks: Vec<_> = c
        .networks
        .iter()
        .enumerate()
        .map(|(i, n)| Network {
            id: format!("net-{}-{}", n.mcc, n.mnc),
            name: n.name.clone(),
            order: i as u32,
            mcc: n.mcc,
            mnc: n.mnc,
            priority_hint: n.priority,
            duplex: legacy_duplex.clone(),
        })
        .collect();
    let home_network = format!("net-{}-{}", cfg.net.mcc, cfg.net.mnc);
    if !networks.iter().any(|n| n.id == home_network) {
        networks.push(Network {
            id: home_network.clone(),
            name: None,
            order: networks.len() as u32,
            mcc: cfg.net.mcc,
            mnc: cfg.net.mnc,
            priority_hint: 0,
            duplex: legacy_duplex.clone(),
        });
    }
    let frequency_lists: Vec<_> = c
        .frequency_lists
        .iter()
        .enumerate()
        .map(|(i, f)| FrequencyList {
            id: format!("fl-{i}"),
            name: f.name.clone(),
            order: i as u32,
            dwell_ms_hint: f.dwell_ms,
            source: match f.mode {
                old::FrequencyListMode::List => FrequencySource::List {
                    frequencies_hz: f.frequencies.clone(),
                },
                old::FrequencyListMode::Range => {
                    let r = f.range.as_ref().expect("legacy validated range");
                    FrequencySource::Range {
                        band: r.band,
                        start_carrier: r.start_carrier,
                        stop_carrier: r.stop_carrier,
                        step: r.step,
                        offsets_hz: r.offsets.clone(),
                    }
                }
            },
        })
        .collect();
    let scanlists: Vec<_> = c
        .scanlists_sorted()
        .into_iter()
        .enumerate()
        .map(|(i, s)| Scanlist {
            id: format!("sl-{i}"),
            name: s.name.clone(),
            order: i as u32,
            talkgroups: s.talkgroups.iter().map(|g| group_id(*g)).collect(),
        })
        .collect();
    let enabled_scanlists = c
        .scanlists_sorted()
        .into_iter()
        .enumerate()
        .filter(|(_, s)| s.active)
        .map(|(i, _)| format!("sl-{i}"))
        .collect();
    let s = cfg.phy_io.soapysdr.as_ref();
    let seed = &cfg.cell;
    let host_device = DeviceConfig {
        backend: cfg.phy_io.backend,
        soapysdr: s.map(|s| SoapyDevice {
            selector: s.device.clone(),
            sample_rate: s.fs,
            ppm_error: s.ppm_err,
            rx_channel: s.rx_ch,
            tx_channel: s.tx_ch,
            rx_antenna: s.rx_ant.clone(),
            tx_antenna: s.tx_ant.clone(),
            rx_gains: s.rx_gains.clone().into_iter().collect(),
            tx_gains: s.tx_gains.clone().into_iter().collect(),
        }),
    };
    let document = StationDocument {
        schema_version: DOCUMENT_VERSION,
        subscriber: Subscriber {
            issi: ms.issi,
            subscriber_class: ms.subscriber_class,
            registration: ms.registration.clone(),
        },
        legacy_seeds: LegacySeeds {
            initial_downlink_hz: s.and_then(|s| (s.dl_freq > 0.0 && !s.dl_freq_seeded).then_some(s.dl_freq)),
            initial_uplink_hz: s.and_then(|s| (s.ul_freq > 0.0).then_some(s.ul_freq)),
            cell: CellSeed {
                main_carrier: seed.main_carrier,
                band: seed.freq_band,
                offset_hz: seed.freq_offset_hz,
                duplex_index: seed.duplex_spacing_id,
                custom_duplex_spacing: seed.custom_duplex_spacing,
                reverse_operation: seed.reverse_operation,
                location_area: seed.location_area,
                colour_code: seed.colour_code,
            },
        },
        codeplug: Codeplug {
            id: "legacy-codeplug".into(),
            home_network,
            networks,
            folders: c
                .folders_sorted()
                .into_iter()
                .enumerate()
                .map(|(i, f)| Folder {
                    id: f.id.clone(),
                    name: f.name.clone(),
                    order: i as u32,
                })
                .collect(),
            talkgroups: {
                let mut groups: Vec<_> = c.talkgroups.iter().collect();
                groups.sort_by_key(|g| (g.order, &g.name, g.gssi));
                groups
                    .into_iter()
                    .enumerate()
                    .map(|(i, g)| Talkgroup {
                        id: group_id(g.gssi),
                        name: g.name.clone(),
                        order: i as u32,
                        gssi: g.gssi,
                        folder: g.folder.clone(),
                        class_of_usage_hint: g.class_of_usage,
                    })
                    .collect()
            },
            acquisition: frequency_lists.iter().map(|f| f.id.clone()).collect(),
            frequency_lists,
            scanlists,
            startup: Startup {
                attach_talkgroups: Vec::new(),
                raw_attach_groups: ms.attach_groups.clone(),
                enabled_scanlists,
                choice: StartupChoice::default(),
            },
            gateways: c
                .gateways
                .iter()
                .enumerate()
                .map(|(i, g)| Gateway {
                    id: g.id.clone(),
                    name: g.name.clone(),
                    order: i as u32,
                    gateway_issi: g.gateway_issi,
                    prefix: g.prefix.clone(),
                })
                .collect(),
            features: Features {
                home_display: c.home_display.map(|h| HomeDisplay {
                    enabled: h.enabled,
                    pid: h.pid,
                }),
            },
            legacy: LegacyHints {
                carrier_hints: c
                    .carrier_overrides
                    .iter()
                    .enumerate()
                    .map(|(i, h)| CarrierHint {
                        id: format!("hint-{i}"),
                        name: h.name.clone(),
                        order: i as u32,
                        band: h.freq_band,
                        carrier: h.main_carrier,
                        offset_hz: h.freq_offset_hz,
                        colour_code: h.colour_code,
                        duplex_index: h.duplex_index,
                        custom_duplex_spacing: h.custom_duplex_spacing,
                        rx_only_hint: h.rx_only,
                    })
                    .collect(),
            },
        },
    };
    let compiled = compile(&document, &TargetProfile::default())?;
    let contacts: Vec<_> = c
        .contacts_sorted()
        .into_iter()
        .enumerate()
        .map(|(index, contact)| Contact {
            id: format!("contact-{index}"),
            name: contact.name.clone(),
            callsign: contact.callsign.clone(),
            target: match &contact.target {
                old::CfgContactTarget::Issi(issi) => ContactTarget::Issi { issi: *issi },
                old::CfgContactTarget::Phone { number, gateway } => ContactTarget::External {
                    number: number.clone(),
                    gateway: gateway.clone(),
                },
            },
        })
        .collect();
    let mut warnings = compiled.warnings;
    warnings.push(
        "legacy SDR hardware was extracted as host_device; explicitly provision host TOML, never import it through programming edits"
            .into(),
    );
    if !legacy_duplex.is_empty() {
        warnings.push("legacy global duplex overrides were copied explicitly into every programmed network".into());
    }
    if cfg.control.is_some() || cfg.telemetry.is_some() || raw.get("interface").is_some() || cfg.debug_log.is_some() {
        warnings.push("host listener/logging/legacy transport and credentials are excluded; provision host TOML and protected credential references separately".into());
    }
    if !contacts.is_empty() {
        warnings.push("contacts were returned separately for the shared address book; old display order is not used".into());
    }
    Ok(ImportResult {
        document,
        contacts,
        host_device: Some(host_device),
        warnings,
    })
}

/// Authoritative host-device fragment for an explicit offline converter, never an HTTP programming write.
pub fn host_device_toml(device: &DeviceConfig) -> Result<String> {
    validate_device(device, &TargetProfile::default())?;
    #[derive(Serialize)]
    struct Fragment<'a> {
        device: &'a DeviceConfig,
    }
    Ok(toml::to_string(&Fragment { device })?)
}

/// Explicit migration preserves old hardware as a separate receipt, never as v2 programming.
pub fn migrate_document_v1(text: &str) -> Result<ImportResult> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(crate::Error::Quota("v1 document bytes"));
    }
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    let root = value
        .as_object_mut()
        .ok_or_else(|| invalid("v1 station document must be an object"))?;
    if root.get("schema_version").and_then(serde_json::Value::as_u64) != Some(1) {
        return Err(invalid("expected explicit station document version 1"));
    }
    let device = root.remove("device").ok_or_else(|| invalid("v1 station device is missing"))?;
    let host_device: DeviceConfig = serde_json::from_value(device)?;
    validate_device(&host_device, &TargetProfile::default())?;
    root.insert("schema_version".into(), DOCUMENT_VERSION.into());
    let cp = root.get_mut("codeplug").ok_or_else(|| invalid("v1 codeplug missing"))?;
    migrate_codeplug_value(cp)?;
    let contacts = extract_contacts(cp)?;
    let document: StationDocument = serde_json::from_value(value)?;
    compile(&document, &TargetProfile::default())?;
    for contact in &contacts {
        crate::address_book::validate_contact(contact, &document)?;
    }
    Ok(ImportResult {
        document,
        contacts,
        host_device: Some(host_device),
        warnings: vec![
            "v1 hardware extracted as host_device; host TOML must explicitly adopt it".into(),
            "v1 global duplex copied explicitly into every network; stable IDs and empty startup choices preserved".into(),
        ],
    })
}

/// Convert only portable programming; the host validates it against the real base subscriber/target.
pub fn migrate_codeplug_v1(text: &str) -> Result<PortableImportResult> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(crate::Error::Quota("v1 codeplug bytes"));
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyPortable {
        schema_version: u32,
        codeplug: serde_json::Value,
    }
    let mut portable: LegacyPortable = serde_json::from_str(text)?;
    if portable.schema_version != 1 {
        return Err(invalid("expected explicit portable codeplug version 1"));
    }
    migrate_codeplug_value(&mut portable.codeplug)?;
    let contacts = extract_contacts(&mut portable.codeplug)?;
    Ok(PortableImportResult {codeplug:serde_json::from_value(portable.codeplug)?,contacts,
        warnings:vec!["v1 global duplex copied into every network; validate this codeplug with the station's real subscriber and target before saving".into()]})
}

/// Read old or current full JSON and return any old embedded contacts separately.
pub fn import_document(text: &str) -> Result<ImportResult> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(crate::Error::Quota("station import bytes"));
    }
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    if value.get("schema_version").and_then(serde_json::Value::as_u64) == Some(1) {
        return migrate_document_v1(text);
    }
    let contacts = extract_contacts(value.get_mut("codeplug").ok_or_else(|| invalid("codeplug missing"))?)?;
    let document: StationDocument = serde_json::from_value(value)?;
    compile(&document, &TargetProfile::default())?;
    for contact in &contacts {
        crate::address_book::validate_contact(contact, &document)?;
    }
    Ok(ImportResult {
        document,
        contacts,
        host_device: None,
        warnings: vec![
            "embedded contacts, if present, were returned separately; importing programming does not save the address book".into(),
        ],
    })
}

/// Read portable JSON without adding a fake subscriber or hardware.
pub fn import_codeplug(text: &str) -> Result<PortableImportResult> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(crate::Error::Quota("codeplug import bytes"));
    }
    let mut value: serde_json::Value = serde_json::from_str(text)?;
    if value.get("schema_version").and_then(serde_json::Value::as_u64) == Some(1) {
        return migrate_codeplug_v1(text);
    }
    let contacts = extract_contacts(value.get_mut("codeplug").ok_or_else(|| invalid("codeplug missing"))?)?;
    let portable: PortableCodeplug = serde_json::from_value(value)?;
    if portable.schema_version != DOCUMENT_VERSION {
        return Err(invalid("unsupported portable codeplug version"));
    }
    Ok(PortableImportResult {
        codeplug: portable.codeplug,
        contacts,
        warnings: vec!["contacts are separate address book changes; check both against the actual station before saving".into()],
    })
}

pub(crate) fn extract_contacts(codeplug: &mut serde_json::Value) -> Result<Vec<Contact>> {
    let object = codeplug.as_object_mut().ok_or_else(|| invalid("codeplug must be an object"))?;
    let Some(value) = object.remove("contacts") else {
        return Ok(Vec::new());
    };
    let entries = value.as_array().ok_or_else(|| invalid("old codeplug contacts must be an array"))?;
    if entries.len() > MAX_OBJECTS {
        return Err(crate::Error::Quota("imported contacts"));
    }
    let mut ids = HashSet::new();
    entries
        .iter()
        .cloned()
        .map(|mut entry| {
            let fields = entry.as_object_mut().ok_or_else(|| invalid("old contact must be an object"))?;
            fields.remove("order");
            let contact: Contact = serde_json::from_value(entry)?;
            if !ids.insert(contact.id.clone()) {
                return Err(invalid(format!("duplicate imported contact ID '{}'", contact.id)));
            }
            Ok(contact)
        })
        .collect()
}

fn migrate_codeplug_value(value: &mut serde_json::Value) -> Result<()> {
    let cp = value.as_object_mut().ok_or_else(|| invalid("v1 codeplug missing"))?;
    let duplex = cp.remove("duplex").unwrap_or_else(|| serde_json::json!({}));
    let networks = cp
        .get_mut("networks")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| invalid("v1 network list missing"))?;
    if networks.is_empty() {
        return Err(invalid(
            "v1 migration needs an explicit home network before global duplex can be scoped; original document is unchanged",
        ));
    }
    for network in networks {
        let fields = network.as_object_mut().ok_or_else(|| invalid("v1 network must be an object"))?;
        if fields.contains_key("duplex") {
            return Err(invalid("v1 network unexpectedly contains a duplex policy"));
        }
        fields.insert("duplex".into(), duplex.clone());
    }
    Ok(())
}

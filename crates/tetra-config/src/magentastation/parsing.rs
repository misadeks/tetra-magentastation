use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};
use toml::Value;

use crate::magentastation::{
    CarrierOverrideDto, CellInfoDto, CfgControlDto, CfgMsDto, CodeplugSettingsDto, ContactDto, DuplexTableDto, FolderDto, FrequencyListDto,
    GatewayDto, NetInfoDto, NetworkDto, ScanlistDto, TalkgroupDto, apply_control_patch, cell_dto_to_cfg, cfg_control_to_dto,
    cfg_to_carrier_override_dtos, cfg_to_codeplug_settings_dto, cfg_to_contact_dtos, cfg_to_duplex_dto, cfg_to_folder_dtos,
    cfg_to_frequency_list_dtos, cfg_to_gateway_dtos, cfg_to_ms_dto, cfg_to_net_dto, cfg_to_network_dtos, cfg_to_phy_dto,
    cfg_to_scanlist_dtos, cfg_to_talkgroup_dtos, codeplug_dto_to_cfg, duplex_dto_to_cfg, duplex_table_is_default, ms_dto_to_cfg,
    net_dto_to_cfg,
};

use super::config::{StackConfig, StackMode};
use super::sec_telemetry::{CfgTelemetryDto, apply_telemetry_patch, cfg_telemetry_to_dto};
use super::{PhyIoDto, phy_dto_to_cfg};

/// Current on-disk config schema version emitted by the serializer.
pub const CURRENT_CONFIG_VERSION: &str = "0.7";

/// Config schema versions this build can load. `0.6` is the legacy (pre-codeplug)
/// schema and is accepted for backward compatibility; it migrates trivially since
/// the codeplug is an optional additive section (a legacy config simply has none).
pub const SUPPORTED_CONFIG_VERSIONS: &[&str] = &["0.6", "0.7"];

/// Build `StackConfig` from a TOML configuration file
pub fn from_toml_str(toml_str: &str) -> Result<StackConfig, Box<dyn std::error::Error>> {
    let root: TomlConfigRoot = toml::from_str(toml_str)?;

    // Various sanity checks
    if !SUPPORTED_CONFIG_VERSIONS.contains(&root.config_version.as_str()) {
        return Err(format!(
            "Unrecognized config_version: {}, expected one of {:?}",
            root.config_version, SUPPORTED_CONFIG_VERSIONS
        )
        .into());
    }
    if !root.extra.is_empty() {
        return Err(format!("Unrecognized top-level fields: {:?}", sorted_keys(&root.extra)).into());
    }

    if !root.phy_io.extra.is_empty() {
        return Err(format!("Unrecognized fields: phy_io::{:?}", sorted_keys(&root.phy_io.extra)).into());
    }
    if let Some(ref soapy) = root.phy_io.soapysdr {
        let extra_keys = sorted_keys(&soapy.extra);
        let extra_keys_filtered = extra_keys
            .iter()
            .filter(|key| !(key.starts_with("rx_gain_") || key.starts_with("tx_gain_")))
            .collect::<Vec<&&str>>();
        if !extra_keys_filtered.is_empty() {
            return Err(format!("Unrecognized fields: phy_io.soapysdr::{:?}", extra_keys_filtered).into());
        }
    }
    if !root.net_info.extra.is_empty() {
        return Err(format!("Unrecognized fields in net_info: {:?}", sorted_keys(&root.net_info.extra)).into());
    }
    if let Some(ref ci) = root.cell_info
        && !ci.extra.is_empty()
    {
        return Err(format!("Unrecognized fields in cell_info: {:?}", sorted_keys(&ci.extra)).into());
    }

    // Optional telemetry section
    if let Some(ref telemetry) = root.telemetry
        && !telemetry.extra.is_empty()
    {
        return Err(format!("Unrecognized fields in telemetry config: {:?}", sorted_keys(&telemetry.extra)).into());
    }

    // Optional ms section (required when stack_mode = Ms; presence checked in validate())
    if let Some(ref ms) = root.ms
        && !ms.extra.is_empty()
    {
        return Err(format!("Unrecognized fields in ms config: {:?}", sorted_keys(&ms.extra)).into());
    }

    // Optional duplex_table section
    if let Some(ref dt) = root.duplex_table
        && !dt.extra.is_empty()
    {
        return Err(format!("Unrecognized fields in duplex_table config: {:?}", sorted_keys(&dt.extra)).into());
    }

    // Build the codeplug (Plane B, optional). RF resolution + validation errors
    // surface here with a descriptive message.
    let codeplug = codeplug_dto_to_cfg(
        root.folder,
        root.talkgroup,
        root.network,
        root.carrier_override,
        root.frequency_list,
        root.scanlist,
        root.gateway,
        root.contact,
        root.codeplug,
    )?;
    codeplug.validate()?;

    // Build config from required and optional values
    let mut cfg = StackConfig {
        stack_mode: root.stack_mode,
        debug_log: root.debug_log,
        phy_io: phy_dto_to_cfg(root.phy_io)?,
        net: net_dto_to_cfg(root.net_info),
        cell: cell_dto_to_cfg(root.cell_info.unwrap_or_default()),
        duplex_table: match root.duplex_table {
            Some(dt) => duplex_dto_to_cfg(dt)?,
            None => Default::default(),
        },
        codeplug,
        ms: root.ms.map(ms_dto_to_cfg),
        telemetry: None,
        control: None,
        interface: root.interface.map(Into::into).unwrap_or_default(),
    };

    // Radio-style MS: seed the SDR's initial RX (downlink) center from the first
    // programmed scan candidate when no explicit tx_freq was authored. The MLE
    // scan/cell-selection engine retunes it at runtime; the uplink is left unset
    // until the MS camps and derives it from the cell's SYSINFO (EN 300 392-2
    // cl. 18.4.2.2), at which point the UMAC issues a runtime TX retune.
    if cfg.stack_mode == StackMode::Ms
        && let Some(soapy) = cfg.phy_io.soapysdr.as_mut()
        && soapy.dl_freq == 0.0
        && let Some(first) = cfg.codeplug.scan_candidate_frequencies().first().copied()
    {
        soapy.dl_freq = first as f64;
        soapy.dl_freq_seeded = true;
    }

    if let Some(telemetry) = root.telemetry {
        cfg.telemetry = Some(apply_telemetry_patch(telemetry)?);
    }

    if let Some(command) = root.command {
        cfg.control = Some(apply_control_patch(command)?);
    }

    cfg.validate()?;
    Ok(cfg)
}

/// Summarize a configuration error for logs/replies without echoing input values.
pub fn config_error_summary(toml_str: &str, error: &(dyn std::error::Error + 'static)) -> String {
    let Some(error) = error.downcast_ref::<toml::de::Error>() else {
        return "configuration validation failed".to_string();
    };
    let mut summary = "invalid TOML syntax or field value".to_string();
    if let Some(span) = error.span() {
        let (line, column) =
            toml_str
                .char_indices()
                .take_while(|(offset, _)| *offset < span.start)
                .fold(
                    (1usize, 1usize),
                    |(line, column), (_, ch)| {
                        if ch == '\n' { (line + 1, 1) } else { (line, column + 1) }
                    },
                );
        summary.push_str(&format!(" at line {line}, column {column}"));
    }
    summary
}

/// Build `SharedConfig` from any reader.
pub fn from_reader<R: Read>(reader: R) -> Result<StackConfig, Box<dyn std::error::Error>> {
    let mut contents = String::new();
    let mut reader = BufReader::new(reader);
    reader.read_to_string(&mut contents)?;
    from_toml_str(&contents)
}

/// Build `SharedConfig` from a file path.
pub fn from_file<P: AsRef<Path>>(path: P) -> Result<StackConfig, Box<dyn std::error::Error>> {
    let f = File::open(path)?;
    let r = BufReader::new(f);
    let cfg = from_reader(r)?;
    Ok(cfg)
}

fn sorted_keys(map: &HashMap<String, Value>) -> Vec<&str> {
    let mut v: Vec<&str> = map.keys().map(|s| s.as_str()).collect();
    v.sort_unstable();
    v
}

pub(super) fn reject_unknown_fields(section: &str, extra: &HashMap<String, Value>) -> Result<(), String> {
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("Unrecognized fields in {section}: {:?}", sorted_keys(extra)))
    }
}

/// ----------------------- DTOs for input shape -----------------------

#[derive(Deserialize, Serialize)]
struct TomlConfigRoot {
    config_version: String,
    stack_mode: StackMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    debug_log: Option<String>,

    phy_io: PhyIoDto,
    net_info: NetInfoDto,
    /// Legacy optional seed values; MS learns cell identity and RF over the air from
    /// SYNC / SYSINFO (EN 300 392-2 cl. 18.4.2), so an MS config may omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cell_info: Option<CellInfoDto>,

    #[serde(skip_serializing_if = "Option::is_none")]
    telemetry: Option<CfgTelemetryDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<CfgControlDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interface: Option<super::InterfaceDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ms: Option<CfgMsDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duplex_table: Option<DuplexTableDto>,

    // Codeplug sections (Plane B, arrays-of-tables). All optional/additive.
    #[serde(skip_serializing_if = "Option::is_none")]
    folder: Option<Vec<FolderDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    talkgroup: Option<Vec<TalkgroupDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    network: Option<Vec<NetworkDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    carrier_override: Option<Vec<CarrierOverrideDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frequency_list: Option<Vec<FrequencyListDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    scanlist: Option<Vec<ScanlistDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gateway: Option<Vec<GatewayDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    contact: Option<Vec<ContactDto>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    codeplug: Option<CodeplugSettingsDto>,

    #[serde(flatten, skip_serializing_if = "HashMap::is_empty")]
    extra: HashMap<String, Value>,
}

/// Redaction sentinel written in place of secret values by
/// [`to_toml_string_redacted`] and recognised by [`restore_redacted_secrets`]
/// (**NON-STANDARD**, Plane B). A secret arriving from the wire equal to this
/// token means "unchanged" — the current on-disk value is preserved rather than
/// overwritten with the token. Matches `SecretField`'s log redaction string.
pub const REDACTED_SECRET: &str = "********";

fn cfg_to_root(cfg: &StackConfig) -> TomlConfigRoot {
    TomlConfigRoot {
        config_version: CURRENT_CONFIG_VERSION.to_string(),
        stack_mode: cfg.stack_mode,
        debug_log: cfg.debug_log.clone(),
        phy_io: cfg_to_phy_dto(&cfg.phy_io),
        net_info: cfg_to_net_dto(&cfg.net),
        cell_info: super::cfg_to_cell_dto(&cfg.cell),
        telemetry: cfg.telemetry.as_ref().map(cfg_telemetry_to_dto),
        command: cfg.control.as_ref().map(cfg_control_to_dto),
        interface: Some((&cfg.interface).into()),
        ms: cfg.ms.as_ref().map(cfg_to_ms_dto),
        duplex_table: if duplex_table_is_default(&cfg.duplex_table) {
            None
        } else {
            Some(cfg_to_duplex_dto(&cfg.duplex_table))
        },
        folder: cfg_to_folder_dtos(&cfg.codeplug),
        talkgroup: cfg_to_talkgroup_dtos(&cfg.codeplug),
        network: cfg_to_network_dtos(&cfg.codeplug),
        carrier_override: cfg_to_carrier_override_dtos(&cfg.codeplug),
        frequency_list: cfg_to_frequency_list_dtos(&cfg.codeplug),
        scanlist: cfg_to_scanlist_dtos(&cfg.codeplug),
        gateway: cfg_to_gateway_dtos(&cfg.codeplug),
        contact: cfg_to_contact_dtos(&cfg.codeplug),
        codeplug: cfg_to_codeplug_settings_dto(&cfg.codeplug),
        extra: HashMap::new(),
    }
}

/// Serialize a runtime [`StackConfig`] back to a canonical TOML string
/// (**NON-STANDARD**, Plane B config write-back).
///
/// This is the inverse of [`from_toml_str`]: it projects the runtime config
/// through the DTO layer (`cfg_to_*_dto`) — the single on-disk schema source of
/// truth — and renders it with `toml`. The result re-parses through
/// [`from_toml_str`] to an equivalent `StackConfig` (round-trip closed), so a
/// GetConfig -> edit -> SetConfig -> reload cycle is stable. `config_version` is
/// emitted verbatim so the file stays loadable.
///
/// **This is the on-disk path and writes real secret values as plaintext** (the
/// DTO secret fields are plain `String`s and the TOML file is their canonical
/// store; `SecretField` redaction applies to logs only and is not routed through
/// here). For the over-the-wire read path use [`to_toml_string_redacted`].
pub fn to_toml_string(cfg: &StackConfig) -> Result<String, String> {
    let root = cfg_to_root(cfg);
    toml::to_string_pretty(&root).map_err(|e| format!("TOML serialization failed: {e}"))
}

/// Classify a configuration change as **operational-only** (Plane B): `true` iff
/// `incoming` differs from `current` **only** in the codeplug (folders,
/// talkgroups, networks, carrier overrides, frequency lists, scan lists,
/// gateways, contacts, and codeplug settings). Such a change can be hot-swapped
/// live ([`super::SharedConfig::apply_config_live`]) with no restart. Any difference in
/// a structural section (`stack_mode`, `[phy_io]`, `[net_info]`, `[cell_info]`,
/// `[ms]`, `[duplex_table]`, `[control]`, `[telemetry]`, `debug_log`)
/// returns `false` — those still require a restart.
///
/// Implemented by comparing the canonical serialization of each config with its
/// codeplug cleared, so it is robust without requiring `PartialEq` on every
/// nested config type (including secret-bearing sections).
pub fn is_operational_only_change(current: &StackConfig, incoming: &StackConfig) -> bool {
    // Legacy cell seeds initialize MM/PHY and are structural even when omitted by default.
    if current.cell != incoming.cell {
        return false;
    }
    let mut a = current.clone();
    let mut b = incoming.clone();
    a.codeplug = crate::magentastation::CfgCodeplug::default();
    b.codeplug = crate::magentastation::CfgCodeplug::default();
    // Serialize both structural (codeplug-cleared) configs and compare them as
    // parsed TOML values rather than raw strings: some structural fields (e.g.
    // SoapySDR gain elements) are backed by a HashMap whose serialized key order
    // is not stable across instances, so a textual comparison yields false
    // negatives. `toml::Value` table equality is order-independent.
    match (to_toml_string(&a), to_toml_string(&b)) {
        (Ok(sa), Ok(sb)) => match (sa.parse::<toml::Value>(), sb.parse::<toml::Value>()) {
            (Ok(va), Ok(vb)) => va == vb,
            _ => sa == sb,
        },
        // If either fails to serialize, be conservative and require a restart.
        _ => false,
    }
}

/// Like [`to_toml_string`] but with every secret value replaced by
/// [`REDACTED_SECRET`] (**NON-STANDARD**, Plane B GetConfig wire path).
///
/// Used when serving the config to a (possibly remote) UI: plaintext
/// credentials must never leave the process. The UI edits the redacted document
/// and sends it back; [`restore_redacted_secrets`] then preserves the real
/// secrets on write-back so the round-trip does not clobber them with the token.
/// Redacted fields: control/telemetry HTTP Basic passwords.
pub fn to_toml_string_redacted(cfg: &StackConfig) -> Result<String, String> {
    let mut root = cfg_to_root(cfg);
    if let Some(interface) = root.interface.as_mut()
        && interface.token.is_some()
    {
        interface.token = Some(REDACTED_SECRET.to_string());
    }
    if let Some(c) = root.command.as_mut()
        && c.password.is_some()
    {
        c.password = Some(REDACTED_SECRET.to_string());
    }
    if let Some(t) = root.telemetry.as_mut()
        && t.password.is_some()
    {
        t.password = Some(REDACTED_SECRET.to_string());
    }
    toml::to_string_pretty(&root).map_err(|e| format!("TOML serialization failed: {e}"))
}

/// Restore secrets that a UI sent back unchanged (equal to [`REDACTED_SECRET`])
/// from the currently-active `current` config into `incoming`
/// (**NON-STANDARD**, Plane B SetConfig write path).
///
/// A UI reads a redacted config ([`to_toml_string_redacted`]), edits unrelated
/// fields and posts it back; the secret fields still carry the sentinel. This
/// substitutes the real current value for each sentinel so a benign round-trip
/// never overwrites a live secret with the token. A genuinely new secret value
/// (not the sentinel) is kept as supplied. Removing a section entirely is an
/// honest edit and is left as-is (the secret is dropped with its section).
pub fn restore_redacted_secrets(mut incoming: StackConfig, current: &StackConfig) -> StackConfig {
    if incoming.interface.token.as_ref().is_some_and(|s| s.as_ref() == REDACTED_SECRET) {
        incoming.interface.token = current.interface.token.clone();
    }
    if let Some(ctrl) = incoming.control.as_mut()
        && let Some((user, pass)) = ctrl.credentials.clone()
        && pass == REDACTED_SECRET
    {
        let restored = current
            .control
            .as_ref()
            .and_then(|c| c.credentials.as_ref())
            .map(|(_, cp)| cp.clone())
            .unwrap_or(pass);
        ctrl.credentials = Some((user, restored));
    }
    if let Some(tel) = incoming.telemetry.as_mut()
        && let Some((user, pass)) = tel.credentials.clone()
        && pass == REDACTED_SECRET
    {
        let restored = current
            .telemetry
            .as_ref()
            .and_then(|t| t.credentials.as_ref())
            .map(|(_, cp)| cp.clone())
            .unwrap_or(pass);
        tel.credentials = Some((user, restored));
    }
    incoming
}

#[cfg(test)]
mod tests {
    use super::*;

    // A representative MS config exercising phy/net/cell/ms sections
    // (mirrors example_config/config-ms.toml).
    const MS_TOML: &str = r#"
config_version = "0.6"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
tx_freq = 439825000
rx_freq = 430425000
ppm_err = 0
device = "driver=sx"
sample_rate = 600000
rx_antenna = "RX"
tx_antenna = "TX"
rx_gain_lna = 48.0
rx_gain_pga = 8.0
tx_gain_dac = 0.0
tx_gain_mixer = 0.0

[net_info]
mcc = 901
mnc = 9999

[cell_info]
freq_band = 4
main_carrier = 1593
duplex_spacing = 7
custom_duplex_spacing = 9400000
freq_offset = 0
reverse_operation = false
location_area = 1
colour_code = 1

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []
"#;

    #[test]
    fn config_error_summary_preserves_character_location_without_source() {
        let input = "# comment\npassword = \"\u{e9}\" @\n";
        let error = from_toml_str(input).unwrap_err();
        assert_eq!(
            config_error_summary(input, error.as_ref()),
            "invalid TOML syntax or field value at line 2, column 16"
        );
    }

    #[test]
    fn gains_accept_numbers_and_reject_other_toml_types_without_values_in_errors() {
        for key in ["rx_gain_lna", "tx_gain_dac"] {
            let original = if key == "rx_gain_lna" { "48.0" } else { "0.0" };
            for number in ["-12", "1.25"] {
                let input = MS_TOML.replace(&format!("{key} = {original}"), &format!("{key} = {number}"));
                assert!(from_toml_str(&input).is_ok());
            }
            for invalid in ["\"dummy-gain-secret\"", "true", "[1, 2]", "{ x = 1 }"] {
                let input = MS_TOML.replace(&format!("{key} = {original}"), &format!("{key} = {invalid}"));
                let error = from_toml_str(&input).unwrap_err();
                assert_eq!(error.to_string(), "SoapySDR gain must be a number");
                assert!(!config_error_summary(&input, error.as_ref()).contains("dummy-gain-secret"));
            }
        }
    }

    #[test]
    fn startup_validator_matches_portable_identity_and_combined_group_limits() {
        for (original, replacement) in [
            ("mcc = 901", "mcc = 65535"),
            ("mnc = 9999", "mnc = 16384"),
            ("location_area = 1", "location_area = 16384"),
            ("attach_groups = []", "attach_groups = [16777216]"),
        ] {
            assert!(from_toml_str(&MS_TOML.replace(original, replacement)).is_err());
        }
        let boundary = MS_TOML
            .replace("mcc = 901", "mcc = 1023")
            .replace("mnc = 9999", "mnc = 16383")
            .replace("location_area = 1", "location_area = 16383")
            .replace("attach_groups = []", "attach_groups = [0, 16777215]");
        assert!(from_toml_str(&boundary).is_ok());
        let groups = (1..=63).map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
        let base = MS_TOML.replace("attach_groups = []", &format!("attach_groups = [{groups}]"));
        let mut input = format!(
            "{base}\n[[talkgroup]]\ngssi = 64\nname = \"extra\"\n\
            [[scanlist]]\nname = \"active\"\ntalkgroups = [64]\nactive = true\n"
        );
        assert!(from_toml_str(&input).is_err());
        input = input
            .replace("gssi = 64", "gssi = 63")
            .replace("talkgroups = [64]", "talkgroups = [63]");
        assert_eq!(from_toml_str(&input).unwrap().initial_groups().unwrap().as_slice().len(), 63);
    }

    #[test]
    fn all_codeplug_and_command_unknown_keys_are_rejected() {
        for section in [
            "[command]\nhost = \"localhost\"\nport = 9102\n",
            "[[folder]]\nid = \"f\"\nname = \"f\"\n",
            "[[talkgroup]]\ngssi = 1\nname = \"g\"\n",
            "[[network]]\nmcc = 1\nmnc = 1\n",
            "[[carrier_override]]\nname = \"c\"\ndl_freq = 439825000\n",
            "[[frequency_list]]\nname = \"f\"\nfrequencies = [439825000]\n",
            "[[frequency_list]]\nname = \"f\"\nmode = \"Range\"\n[frequency_list.range]\nband = 4\nstart_carrier = 1\nstop_carrier = 2\n",
            "[[scanlist]]\nname = \"s\"\ntalkgroups = []\n",
            "[[gateway]]\nid = \"g\"\nname = \"g\"\ngateway_issi = 1\n",
            "[[contact]]\nname = \"c\"\nissi = 1\n",
            "[codeplug]\n",
            "[codeplug.home_display]\nenabled = true\n",
        ] {
            let error = from_toml_str(&format!("{MS_TOML}\n{section}typo = \"dummy-secret\"\n")).unwrap_err();
            assert!(error.to_string().contains("Unrecognized fields"), "{section}: {error}");
            assert!(!error.to_string().contains("dummy-secret"));
        }
    }

    #[test]
    fn legacy_cell_changes_are_structural_and_survive_canonical_write_back() {
        let current = from_toml_str(MS_TOML).unwrap();
        for incoming in [
            MS_TOML.replace("location_area = 1", "location_area = 2"),
            MS_TOML.replace("colour_code = 1", "colour_code = 2"),
        ] {
            let incoming = from_toml_str(&incoming).unwrap();
            assert!(!is_operational_only_change(&current, &incoming));
            let restored = from_toml_str(&to_toml_string(&incoming).unwrap()).unwrap();
            assert_eq!(restored.cell, incoming.cell);
        }
        let restored = from_toml_str(&to_toml_string_redacted(&current).unwrap()).unwrap();
        assert!(is_operational_only_change(&current, &restored));
    }

    #[test]
    fn unified_interface_defaults_validation_and_secret_roundtrip() {
        let default = from_toml_str(MS_TOML).unwrap();
        assert_eq!(default.interface.port, 9100);
        assert_eq!(default.interface.mode, super::super::InterfaceMode::Server);
        for section in [
            "[interface]\nbind = \"0.0.0.0\"\n",
            "[interface]\nport = 0\n",
            "[interface]\ntoken = \"short\"\n",
            "[interface]\nallowed_origins = [\"*\"]\n",
            "[interface]\nunrecognized = true\n",
            "[command]\nhost = \"localhost\"\nport = 9102\n",
        ] {
            assert!(from_toml_str(&format!("{MS_TOML}\n{section}")).is_err());
        }
        let secret = "local-test-token-at-least-32-bytes-long";
        let current = from_toml_str(&format!("{MS_TOML}\n[interface]\ntoken = \"{secret}\"\n")).unwrap();
        let redacted = to_toml_string_redacted(&current).unwrap();
        assert!(!redacted.contains(secret));
        let restored = restore_redacted_secrets(from_toml_str(&redacted).unwrap(), &current);
        assert!(to_toml_string(&restored).unwrap().contains(secret));
        assert!(!is_operational_only_change(&default, &current));
    }

    #[test]
    fn documented_toml_snippets_parse_and_radio_sections_validate() {
        let base = "config_version = \"0.7\"\nstack_mode = \"Ms\"\n\
            [phy_io]\nbackend = \"None\"\n[net_info]\nmcc = 901\nmnc = 9999\n\
            [ms]\nissi = 1000001\nattach_groups = []\n";
        for document in [
            include_str!("../../../../docs/MS_CONFIG.md"),
            include_str!("../../../../docs/MS_GETTING_STARTED.md"),
        ] {
            for section in document.split("```toml\n").skip(1) {
                let snippet = section.split("```").next().unwrap();
                let value: toml::Value = toml::from_str(snippet).expect("documented TOML syntax");
                if value.get("audio").is_some() {
                    continue; // External MMI schema, not radio configuration.
                }
                let companion = if snippet.contains("[[scanlist]]") {
                    "\n[[talkgroup]]\ngssi = 101\nname = \"companion\"\n"
                } else {
                    ""
                };
                from_toml_str(&format!("{base}\n{snippet}{companion}")).expect("documented radio configuration");
            }
        }
    }

    #[test]
    fn to_toml_string_roundtrips_ms_config() {
        let cfg = from_toml_str(MS_TOML).expect("initial parse");
        let rendered = to_toml_string(&cfg).expect("serialize");
        // The rendered string must re-parse through the exact same validator.
        let reparsed = from_toml_str(&rendered).expect("reparse rendered config");

        assert_eq!(cfg.stack_mode, reparsed.stack_mode);
        assert_eq!(cfg.net.mcc, reparsed.net.mcc);
        assert_eq!(cfg.net.mnc, reparsed.net.mnc);
        assert_eq!(cfg.cell, reparsed.cell, "nondefault legacy seeds must survive write-back");
        let soapy_a = cfg.phy_io.soapysdr.as_ref().expect("soapy");
        let soapy_b = reparsed.phy_io.soapysdr.as_ref().expect("soapy reparsed");
        assert_eq!(soapy_a.dl_freq, soapy_b.dl_freq);
        assert_eq!(soapy_a.ul_freq, soapy_b.ul_freq);
        assert_eq!(soapy_a.rx_gains, soapy_b.rx_gains);
        assert_eq!(soapy_a.tx_gains, soapy_b.tx_gains);
        let ms_a = cfg.ms.as_ref().expect("ms section");
        let ms_b = reparsed.ms.as_ref().expect("ms section reparsed");
        assert_eq!(ms_a.issi, ms_b.issi);
        assert_eq!(ms_a.subscriber_class, ms_b.subscriber_class);
        assert_eq!(ms_a.attach_groups, ms_b.attach_groups);
    }

    // A radio-style MS that omits tx_freq/rx_freq and the [cell_info] RF block:
    // the RX is seeded from the scan list and the UL is derived over the air.
    const MS_TOML_NO_FIXED_RF: &str = r#"
config_version = "0.6"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
ppm_err = 0
device = "driver=sx"
sample_rate = 600000

[net_info]
mcc = 901
mnc = 9999

[cell_info]
location_area = 1
colour_code = 1

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []

[[frequency_list]]
name = "primary"
mode = "List"
frequencies = [439825000, 439850000]
dwell_ms = 800
"#;

    #[test]
    fn ms_without_any_cell_info_section_parses_and_validates() {
        // A radio-style MS may omit the [cell_info] table entirely — cell
        // identity/RF is learned over the air (SYNC/SYSINFO, cl. 18.4.2).
        let toml = r#"
config_version = "0.7"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
device = "driver=sx"
sample_rate = 600000

[net_info]
mcc = 901
mnc = 9999

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []

[[frequency_list]]
name = "primary"
mode = "List"
frequencies = [439825000]
dwell_ms = 800
"#;
        let cfg = from_toml_str(toml).expect("parse MS without [cell_info]");
        cfg.validate().expect("validate MS without [cell_info]");
        // Cell defaults are harmless for MS (unused / seed values).
        assert_eq!(cfg.cell.location_area, 0);
        assert_eq!(cfg.cell.main_carrier, 0);
        // Rendered canonical MS config still omits [cell_info].
        let rendered = to_toml_string(&cfg).expect("serialize");
        assert!(!rendered.contains("[cell_info]"));
    }

    #[test]
    fn ms_without_fixed_rf_seeds_rx_and_validates() {
        let cfg = from_toml_str(MS_TOML_NO_FIXED_RF).expect("parse radio-style MS");
        cfg.validate().expect("validate radio-style MS");

        let soapy = cfg.phy_io.soapysdr.as_ref().expect("soapy");
        // RX seeded from the first scan candidate; UL left unset until camp.
        assert_eq!(soapy.dl_freq, 439_825_000.0);
        assert!(soapy.dl_freq_seeded);
        assert_eq!(soapy.ul_freq, 0.0);

        // cell_info RF fields are absent -> default to zero (unused for MS).
        assert_eq!(cfg.cell.freq_band, 0);
        assert_eq!(cfg.cell.main_carrier, 0);
        // Non-RF identity fields still parse.
        assert_eq!(cfg.cell.location_area, 1);
    }

    #[test]
    fn ms_without_fixed_rf_roundtrips_without_reintroducing_rf() {
        let cfg = from_toml_str(MS_TOML_NO_FIXED_RF).expect("parse");
        let rendered = to_toml_string(&cfg).expect("serialize");
        // The seeded RX and unset UL must NOT be written back as fixed freqs,
        // and unset cell RF fields must stay omitted (nondefault identity seeds survive).
        assert!(!rendered.contains("tx_freq"), "seeded RX must not serialize as tx_freq");
        assert!(!rendered.contains("rx_freq"), "unset UL must not serialize as rx_freq");
        assert!(!rendered.contains("main_carrier"), "MS cell RF must stay omitted");
        assert!(!rendered.contains("freq_band"), "MS cell RF must stay omitted");
        // Re-parses through the same validator.
        from_toml_str(&rendered).expect("reparse").validate().expect("revalidate");
    }

    #[test]
    fn unsupported_roles_and_bs_integration_are_rejected() {
        for role in ["Bs", "Mon"] {
            let input = MS_TOML.replace("stack_mode = \"Ms\"", &format!("stack_mode = \"{role}\""));
            let error = from_toml_str(&input).unwrap_err().to_string();
            assert!(error.contains("unknown variant"), "{error}");
        }
        let input = format!("{MS_TOML}\n[brew]\nhost = \"localhost\"\n");
        let error = from_toml_str(&input).unwrap_err().to_string();
        assert!(error.contains("Unrecognized top-level fields"), "{error}");
    }

    #[test]
    fn to_toml_string_emits_config_version() {
        let cfg = from_toml_str(MS_TOML).expect("initial parse");
        let rendered = to_toml_string(&cfg).expect("serialize");
        assert!(rendered.contains(&format!("config_version = \"{}\"", CURRENT_CONFIG_VERSION)));
    }

    // An MS config whose duplex spacing comes from a programmed [duplex_table]
    // override (index 7) instead of a per-channel custom_duplex_spacing.
    const MS_TOML_DUPLEX_TABLE: &str = r#"
config_version = "0.6"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
tx_freq = 439825000
rx_freq = 430425000
device = "driver=sx"
sample_rate = 600000
rx_antenna = "RX"
tx_antenna = "TX"
rx_gain_lna = 48.0
tx_gain_dac = 0.0

[net_info]
mcc = 901
mnc = 9999

[cell_info]
freq_band = 4
main_carrier = 1593
duplex_spacing = 7
freq_offset = 0
reverse_operation = false
location_area = 1
colour_code = 1

[duplex_table]
overrides = [[7, 9400000]]

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []
"#;

    #[test]
    fn duplex_table_section_drives_resolution_and_roundtrips() {
        // Parsing succeeds only because the [duplex_table] override supplies the
        // spacing for index 7 (which has no ETSI default), letting validate()'s
        // derived DL/UL match the configured soapy freqs.
        let cfg = from_toml_str(MS_TOML_DUPLEX_TABLE).expect("parse with duplex_table");
        assert_eq!(cfg.duplex_table.entries()[7], Some(9_400_000));

        // Round-trip: the section must survive serialize -> reparse.
        let rendered = to_toml_string(&cfg).expect("serialize");
        assert!(rendered.contains("[duplex_table]"));
        let reparsed = from_toml_str(&rendered).expect("reparse");
        assert_eq!(reparsed.duplex_table.entries()[7], Some(9_400_000));
    }

    #[test]
    fn default_config_omits_duplex_table_section() {
        // MS_TOML has no [duplex_table]; the serialized form must not invent one.
        let cfg = from_toml_str(MS_TOML).expect("parse");
        assert!(super::duplex_table_is_default(&cfg.duplex_table));
        let rendered = to_toml_string(&cfg).expect("serialize");
        assert!(!rendered.contains("[duplex_table]"));
    }

    #[test]
    fn duplex_table_rejects_bad_index() {
        let bad = MS_TOML_DUPLEX_TABLE.replace("[[7, 9400000]]", "[[9, 9400000]]");
        assert!(from_toml_str(&bad).is_err());
    }

    #[test]
    fn legacy_config_version_still_accepted() {
        // MS_TOML declares config_version = "0.6" (legacy, pre-codeplug).
        assert!(MS_TOML.contains("config_version = \"0.6\""));
        let cfg = from_toml_str(MS_TOML).expect("legacy 0.6 config must still load");
        assert!(cfg.codeplug.is_empty());
    }

    #[test]
    fn unsupported_config_version_rejected() {
        let bad = MS_TOML.replace("config_version = \"0.6\"", "config_version = \"9.9\"");
        assert!(from_toml_str(&bad).is_err());
    }

    // A radio-style MS config carrying a codeplug: folders, talkgroups, allowed
    // networks, carrier overrides (both RF forms), and a list-mode scan set.
    const MS_TOML_CODEPLUG: &str = r#"
config_version = "0.7"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
tx_freq = 439825000
rx_freq = 430425000
device = "driver=sx"
sample_rate = 600000
rx_antenna = "RX"
tx_antenna = "TX"
rx_gain_lna = 48.0
tx_gain_dac = 0.0

[net_info]
mcc = 901
mnc = 9999

[cell_info]
freq_band = 4
main_carrier = 1593
duplex_spacing = 7
custom_duplex_spacing = 9400000
freq_offset = 0
reverse_operation = false
location_area = 1
colour_code = 1

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []

[[folder]]
id = "work"
name = "Work"
order = 1

[[talkgroup]]
gssi = 101
name = "Dispatch"
folder = "work"
class_of_usage = 0
order = 1

[[talkgroup]]
gssi = 102
name = "Ops"
folder = "work"
order = 2

[[network]]
mcc = 901
mnc = 9999
name = "Home"
priority = 0

[[carrier_override]]
name = "BS-1"
band = 4
carrier = 1593
freq_offset = 0
colour_code = 1
duplex_index = 7
custom_duplex_spacing = 9400000
rx_only = true

[[carrier_override]]
name = "BS-2-byfreq"
dl_freq = 439850000

[[frequency_list]]
name = "primary"
mode = "List"
frequencies = [439825000, 439850000]
dwell_ms = 800

[[scanlist]]
name = "Alpha"
talkgroups = [101, 102]
active = true
order = 1

[[scanlist]]
name = "Bravo"
talkgroups = [102]
active = false
order = 2
"#;

    #[test]
    fn codeplug_parses_and_roundtrips() {
        let cfg = from_toml_str(MS_TOML_CODEPLUG).expect("parse codeplug config");
        assert_eq!(cfg.codeplug.carrier_overrides.len(), 2);
        assert_eq!(cfg.codeplug.folders.len(), 1);
        assert_eq!(cfg.codeplug.talkgroups.len(), 2);
        assert_eq!(cfg.codeplug.networks.len(), 1);
        assert_eq!(cfg.codeplug.frequency_lists.len(), 1);
        assert_eq!(cfg.codeplug.scanlists.len(), 2);
        // Only the default-active scanlist ("Alpha") contributes GSSIs.
        assert_eq!(cfg.codeplug.default_active_scanlist_gssis(), vec![101, 102]);
        assert!(cfg.codeplug.scanlist("Alpha").expect("Alpha").active);
        assert!(!cfg.codeplug.scanlist("Bravo").expect("Bravo").active);
        // dl_freq form resolved to band/carrier.
        let co2 = cfg.codeplug.carrier_override("BS-2-byfreq").expect("carrier_override");
        assert_eq!(co2.dl_freq_hz(), 439_850_000);
        assert_eq!((co2.freq_band, co2.main_carrier, co2.freq_offset_hz), (4, 1594, 0));

        // Round-trip: serialize -> reparse must preserve the codeplug.
        let rendered = to_toml_string(&cfg).expect("serialize");
        assert!(rendered.contains("[[carrier_override]]"));
        assert!(rendered.contains("[[frequency_list]]"));
        assert!(rendered.contains("[[scanlist]]"));
        let reparsed = from_toml_str(&rendered).expect("reparse");
        assert_eq!(reparsed.codeplug, cfg.codeplug);
    }

    #[test]
    fn codeplug_invalid_reference_rejected() {
        // Talkgroup references a folder that does not exist.
        let bad = MS_TOML_CODEPLUG.replace(r#"folder = "work""#, r#"folder = "ghost""#);
        assert!(from_toml_str(&bad).is_err());
    }

    #[test]
    fn shipped_example_configs_parse_and_validate() {
        // The example configs at the repo root must always load and validate.
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../example_config/");
        for name in ["config-ms.toml", "config-offline.toml"] {
            let path = format!("{root}{name}");
            let cfg = from_file(&path).unwrap_or_else(|e| panic!("failed to parse {name}: {e}"));
            cfg.validate().unwrap_or_else(|e| panic!("failed to validate {name}: {e}"));
        }
    }

    // An MS config that additionally configures a control endpoint with HTTP
    // Basic credentials, so the secret redaction/restore paths have a secret.
    const MS_TOML_WITH_SECRET: &str = r#"
config_version = "0.6"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
tx_freq = 439825000
rx_freq = 430425000
device = "driver=sx"
sample_rate = 600000
rx_antenna = "RX"
tx_antenna = "TX"
rx_gain_lna = 48.0
tx_gain_dac = 0.0

[net_info]
mcc = 901
mnc = 9999

[cell_info]
freq_band = 4
main_carrier = 1593
duplex_spacing = 7
custom_duplex_spacing = 9400000
freq_offset = 0
reverse_operation = false
location_area = 1
colour_code = 1

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []

[command]
host = "127.0.0.1"
port = 9000
username = "ui-operator"
password = "supersecret"

[interface]
mode = "Legacy"
"#;

    #[test]
    fn to_toml_string_redacted_hides_secrets_but_keeps_username() {
        let cfg = from_toml_str(MS_TOML_WITH_SECRET).expect("parse");
        let disk = to_toml_string(&cfg).expect("disk serialize");
        let wire = to_toml_string_redacted(&cfg).expect("wire serialize");

        // On-disk keeps the real secret; the wire form must not leak it.
        assert!(disk.contains("supersecret"));
        assert!(!wire.contains("supersecret"), "wire form must not leak the password");
        assert!(wire.contains(REDACTED_SECRET), "wire form carries the sentinel");
        // Non-secret fields still travel so the UI can display/edit them.
        assert!(wire.contains("ui-operator"));
        assert!(wire.contains("127.0.0.1"));
    }

    #[test]
    fn restore_redacted_secrets_preserves_unchanged_secret() {
        let current = from_toml_str(MS_TOML_WITH_SECRET).expect("current");
        // Simulate a UI that read the redacted config and posted it back verbatim.
        let wire = to_toml_string_redacted(&current).expect("wire");
        let incoming = from_toml_str(&wire).expect("reparse wire");
        assert_eq!(
            incoming.control.as_ref().unwrap().credentials.as_ref().unwrap().1,
            REDACTED_SECRET,
            "sanity: incoming carries the sentinel"
        );

        let merged = restore_redacted_secrets(incoming, &current);
        // The real secret is restored, never persisted as the sentinel.
        assert_eq!(merged.control.as_ref().unwrap().credentials.as_ref().unwrap().1, "supersecret");
        let disk = to_toml_string(&merged).expect("disk");
        assert!(disk.contains("supersecret"));
        assert!(!disk.contains(REDACTED_SECRET));
    }

    #[test]
    fn restore_redacted_secrets_keeps_a_genuinely_new_secret() {
        let current = from_toml_str(MS_TOML_WITH_SECRET).expect("current");
        // UI supplies a brand-new password (not the sentinel).
        let updated = MS_TOML_WITH_SECRET.replace("supersecret", "rotated-pass");
        let incoming = from_toml_str(&updated).expect("parse updated");

        let merged = restore_redacted_secrets(incoming, &current);
        assert_eq!(merged.control.as_ref().unwrap().credentials.as_ref().unwrap().1, "rotated-pass");
    }

    #[test]
    fn operational_only_change_detects_codeplug_edits() {
        let base = from_toml_str(MS_TOML).expect("base MS config");

        // A codeplug-only edit (add a contact) is operational -> hot-swappable.
        let mut with_contact = base.clone();
        with_contact.codeplug.contacts.push(crate::magentastation::CfgContact {
            name: "New".to_string(),
            callsign: None,
            target: crate::magentastation::CfgContactTarget::Issi(2_000_777),
            order: 1,
        });
        assert!(
            is_operational_only_change(&base, &with_contact),
            "adding a contact is an operational (codeplug) change"
        );

        // Home-display setting is also codeplug -> operational.
        let mut with_hd = base.clone();
        with_hd.codeplug.home_display = Some(crate::magentastation::CfgHomeDisplay { enabled: true, pid: 130 });
        assert!(is_operational_only_change(&base, &with_hd), "home_display is operational");

        // No change at all is trivially operational-only.
        assert!(is_operational_only_change(&base, &base.clone()));
    }

    #[test]
    fn structural_change_requires_restart() {
        let base = from_toml_str(MS_TOML).expect("base MS config");

        // Changing the home network (structural) is NOT operational.
        let mut net_changed = base.clone();
        net_changed.net.mnc = base.net.mnc.wrapping_add(1);
        assert!(
            !is_operational_only_change(&base, &net_changed),
            "changing [net_info] must require a restart"
        );

        // Changing the MS ISSI (structural) is NOT operational.
        let mut issi_changed = base.clone();
        if let Some(ms) = issi_changed.ms.as_mut() {
            ms.issi += 1;
        }
        assert!(
            !is_operational_only_change(&base, &issi_changed),
            "changing [ms].issi must require a restart"
        );
    }

    #[test]
    fn shared_config_apply_live_is_observed_by_all_clones() {
        use crate::magentastation::SharedConfig;
        let base = from_toml_str(MS_TOML).expect("base");
        let shared = SharedConfig::from_parts(base.clone(), None);
        let clone = shared.clone(); // mirrors how each entity holds its own clone

        assert!(shared.config().codeplug.contacts.is_empty());
        assert!(clone.config().codeplug.contacts.is_empty());

        let mut updated = base;
        updated.codeplug.contacts.push(crate::magentastation::CfgContact {
            name: "Live".to_string(),
            callsign: None,
            target: crate::magentastation::CfgContactTarget::Issi(2_000_999),
            order: 1,
        });
        shared.apply_config_live(updated);

        // Both the original and the clone observe the hot-swapped config.
        assert_eq!(shared.config().codeplug.contacts.len(), 1);
        assert_eq!(clone.config().codeplug.contacts.len(), 1, "a clone observes the live swap");
        assert_eq!(clone.config().codeplug.contacts[0].name, "Live");
    }
}

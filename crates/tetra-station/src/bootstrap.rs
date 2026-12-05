use std::{
    net::IpAddr,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::model::DeviceConfig;
use crate::{Result, TargetProfile, invalid};

/// Authoritative host settings. Credential files contain secrets; this document only references them.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostConfig {
    pub schema_version: u32,
    pub storage: StorageConfig,
    /// Required for engine startup; absent legacy host files must be migrated explicitly.
    #[serde(default)]
    pub device: Option<DeviceConfig>,
    /// Trusted deployment limits. The host checks these before SDR saves or startup.
    #[serde(default)]
    pub radio_limits: Option<TargetProfile>,
    pub management: ManagementConfig,
    #[serde(default)]
    pub logging: LoggingConfig,
    #[serde(default)]
    pub recovery: RecoveryConfig,
    #[serde(default)]
    pub supervisor: SupervisorConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radio_authentication: Option<RadioAuthenticationConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RadioAuthenticationConfig {
    pub key_file: PathBuf,
    pub issi: u32,
    pub mcc: u16,
    pub mnc: u16,
    #[serde(default = "authenticate_network_default")]
    pub authenticate_network: bool,
    #[serde(default)]
    pub allow_insecure_provisioning: bool,
}

fn authenticate_network_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StorageConfig {
    pub database: PathBuf,
    pub binding: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagementConfig {
    pub bind: IpAddr,
    pub port: u16,
    pub editor_enabled: bool,
    /// Plaintext exposes credentials and station data. Only for an explicitly trusted private link.
    #[serde(default)]
    pub allow_insecure_http: bool,
    /// Allows anyone on the selected private link to manage and control this station.
    #[serde(default)]
    pub allow_unauthenticated: bool,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    pub served_authorities: Vec<String>,
    pub token_file: Option<PathBuf>,
    pub tls: Option<TlsConfig>,
    #[serde(default)]
    pub discovery: DiscoveryConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DiscoveryConfig {
    pub enabled: bool,
    pub name: String,
    pub authority: Option<String>,
}

impl Default for DiscoveryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            name: "MagentaStation".into(),
            authority: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TlsConfig {
    pub certificate_file: PathBuf,
    pub private_key_file: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingConfig {
    pub filter: String,
    pub directory: Option<PathBuf>,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            filter: "info".into(),
            directory: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RecoveryConfig {
    pub allow_last_good_fallback: bool,
    pub backup_directory: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SupervisorConfig {
    pub max_fault_restarts: u32,
    pub restart_delay_ms: u64,
    pub init_timeout_ms: u64,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            max_fault_restarts: 3,
            restart_delay_ms: 1000,
            init_timeout_ms: 30_000,
        }
    }
}

/// Safe status projection. Secret contents and credential locations are not exposed.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapStatus {
    pub schema_version: u32,
    pub bind: IpAddr,
    pub port: u16,
    pub editor_enabled: bool,
    pub authentication_configured: bool,
    pub tls_configured: bool,
}

impl HostConfig {
    pub fn load(path: &Path) -> Result<Self> {
        let location = path.canonicalize()?;
        let text = std::fs::read_to_string(&location)?;
        if text.len() > 64 * 1024 {
            return Err(invalid("host TOML exceeds 64 KiB"));
        }
        let mut config: Self =
            toml::from_str(&text).map_err(|error| invalid(tetra_config::magentastation::config_error_summary(&text, &error)))?;
        config.validate()?;
        let directory = location.parent().ok_or_else(|| invalid("host TOML has no parent directory"))?;
        let resolve = |path: &mut PathBuf| {
            if path.is_relative() {
                *path = directory.join(&*path);
            }
        };
        resolve(&mut config.storage.database);
        resolve(&mut config.storage.binding);
        if let Some(path) = &mut config.management.token_file {
            resolve(path);
        }
        if let Some(tls) = &mut config.management.tls {
            resolve(&mut tls.certificate_file);
            resolve(&mut tls.private_key_file);
        }
        if let Some(path) = &mut config.logging.directory {
            resolve(path);
        }
        if let Some(path) = &mut config.recovery.backup_directory {
            resolve(path);
        }
        if let Some(authentication) = &mut config.radio_authentication {
            resolve(&mut authentication.key_file);
        }
        if config.storage.database == config.storage.binding {
            return Err(invalid("database and binding paths must differ"));
        }
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
        if let Some(authentication) = &self.radio_authentication
            && (authentication.key_file.as_os_str().is_empty()
                || authentication.issi == 0
                || authentication.issi > 0xff_ffff
                || authentication.mcc > 1023
                || authentication.mnc > 16383)
        {
            return Err(invalid("radio authentication requires a key-file reference and valid ITSI"));
        }
        if let Some(device) = &self.device {
            crate::compiler::validate_device(device, &crate::TargetProfile::default())?;
        }
        let m = &self.management;
        if self.schema_version != 1
            || m.port == 0
            || m.served_authorities.is_empty()
            || m.served_authorities.len() > 32
            || m.allowed_origins.len() > 32
        {
            return Err(invalid("invalid host version, port, authority or origin count"));
        }
        if self.storage.database.as_os_str().is_empty() || self.storage.binding.as_os_str().is_empty() {
            return Err(invalid("storage database/binding paths are required"));
        }
        let private = match m.bind {
            IpAddr::V4(address) => address.is_private() || address.is_link_local(),
            IpAddr::V6(address) => address.is_unique_local() || address.is_unicast_link_local(),
        };
        if self
            .radio_authentication
            .as_ref()
            .is_some_and(|authentication| authentication.allow_insecure_provisioning)
            && !m.bind.is_loopback()
            && !private
        {
            return Err(invalid(
                "insecure radio-key commissioning requires a concrete private or loopback listener",
            ));
        }
        if m.allow_unauthenticated && (!m.bind.is_loopback() && !private || m.token_file.is_some()) {
            return Err(invalid(
                "unauthenticated management requires a concrete private, link-local or loopback bind and no token_file",
            ));
        }
        if !m.bind.is_loopback() && m.token_file.is_none() && !m.allow_unauthenticated {
            return Err(invalid("non-loopback management requires a protected authentication reference"));
        }
        if !m.bind.is_loopback() && m.tls.is_none() && (!m.allow_insecure_http || !private) {
            return Err(invalid(
                "non-loopback management requires TLS unless allow_insecure_http is explicitly enabled on a concrete private or link-local bind",
            ));
        }
        for authority in &m.served_authorities {
            if authority.is_empty()
                || authority.len() > 255
                || authority.chars().any(|c| c.is_whitespace() || c.is_control())
                || authority.contains(['*', '/', '\\', '@', '?', '#'])
            {
                return Err(invalid("served authorities must be exact host[:port] values"));
            }
        }
        if m.discovery.name.trim().is_empty() || m.discovery.name.len() > 63 || m.discovery.name.chars().any(char::is_control) {
            return Err(invalid("discovery name must be 1..63 bytes without control characters"));
        }
        if let Some(authority) = &m.discovery.authority
            && !m.served_authorities.iter().any(|allowed| allowed.eq_ignore_ascii_case(authority))
        {
            return Err(invalid("discovery authority must be one of the served authorities"));
        }
        for origin in &m.allowed_origins {
            if !(origin.starts_with("https://") || origin.starts_with("http://"))
                || origin.contains(['*', '\r', '\n', '@', '?', '#'])
                || origin[origin.find("://").unwrap() + 3..].contains('/')
            {
                return Err(invalid("allowed origins must be exact HTTP(S) scheme/authority origins"));
            }
        }
        if self.supervisor.max_fault_restarts > 100
            || self.supervisor.restart_delay_ms == 0
            || self.supervisor.init_timeout_ms == 0
            || self.supervisor.init_timeout_ms > 300_000
        {
            return Err(invalid("supervisor policy must have finite nonzero deadlines and bounded retries"));
        }
        Ok(())
    }

    pub fn status(&self) -> BootstrapStatus {
        BootstrapStatus {
            schema_version: self.schema_version,
            bind: self.management.bind,
            port: self.management.port,
            editor_enabled: self.management.editor_enabled,
            authentication_configured: self.management.token_file.is_some(),
            tls_configured: self.management.tls.is_some(),
        }
    }
}

#[cfg(test)]
mod discovery_tests {
    use super::*;

    fn config() -> HostConfig {
        toml::from_str(include_str!("../../../example_config/host.toml")).unwrap()
    }

    #[test]
    fn existing_host_files_get_compatible_discovery_defaults() {
        let config = config();
        assert!(config.management.discovery.enabled);
        assert_eq!(config.management.discovery.name, "MagentaStation");
        assert!(config.management.discovery.authority.is_none());
        config.validate().unwrap();
    }

    #[test]
    fn discovery_name_and_authority_are_bounded_and_explicit() {
        let mut config = config();
        for name in ["".into(), " ".into(), "bad\nname".into(), "x".repeat(64), "\u{e9}".repeat(32)] {
            config.management.discovery.name = name;
            assert!(config.validate().is_err());
        }
        config.management.discovery.name = "x".repeat(63);
        config.validate().unwrap();
        config.management.discovery.authority = Some("unlisted.local:9100".into());
        assert!(config.validate().is_err());
        config.management.discovery.authority = Some("127.0.0.1:9100".into());
        config.validate().unwrap();
    }
}

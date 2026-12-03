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
    #[serde(default)]
    pub allowed_origins: Vec<String>,
    pub served_authorities: Vec<String>,
    pub token_file: Option<PathBuf>,
    pub tls: Option<TlsConfig>,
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
        if config.storage.database == config.storage.binding {
            return Err(invalid("database and binding paths must differ"));
        }
        Ok(config)
    }

    pub fn validate(&self) -> Result<()> {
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
        if !m.bind.is_loopback() && (m.tls.is_none() || m.token_file.is_none()) {
            return Err(invalid(
                "non-loopback management requires explicit TLS and protected authentication reference",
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

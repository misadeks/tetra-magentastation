use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use super::SecretField;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum InterfaceMode {
    #[default]
    Server,
    Legacy,
}

#[derive(Debug, Clone)]
pub struct CfgInterface {
    pub mode: InterfaceMode,
    pub bind: IpAddr,
    pub port: u16,
    pub token: Option<SecretField>,
    pub allowed_origins: Vec<String>,
}

impl Default for CfgInterface {
    fn default() -> Self {
        Self {
            mode: InterfaceMode::Server,
            bind: "127.0.0.1".parse().unwrap(),
            port: 9100,
            token: None,
            allowed_origins: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InterfaceDto {
    pub mode: InterfaceMode,
    pub bind: IpAddr,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub allowed_origins: Vec<String>,
}

impl Default for InterfaceDto {
    fn default() -> Self {
        Self::from(&CfgInterface::default())
    }
}

impl From<InterfaceDto> for CfgInterface {
    fn from(dto: InterfaceDto) -> Self {
        Self {
            mode: dto.mode,
            bind: dto.bind,
            port: dto.port,
            token: dto.token.map(Into::into),
            allowed_origins: dto.allowed_origins,
        }
    }
}

impl From<&CfgInterface> for InterfaceDto {
    fn from(cfg: &CfgInterface) -> Self {
        Self {
            mode: cfg.mode,
            bind: cfg.bind,
            port: cfg.port,
            token: cfg.token.as_ref().map(|s| s.as_ref().to_string()),
            allowed_origins: cfg.allowed_origins.clone(),
        }
    }
}

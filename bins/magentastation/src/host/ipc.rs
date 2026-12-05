//! Private host/radio messages, limited in size and checked against the current host and engine.
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};
use tetra_entities::{
    ms_interface::ServerFrame,
    net_control::{ControlCommand, ControlResponse},
};

pub const MAX_IPC_BYTES: usize = 4 << 20;
pub const IPC_VERSION: u16 = 3;
pub const SPEECH_MAX_AGE_MS: u64 = 120;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub host_lifetime: String,
    pub engine_generation: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packet<T> {
    pub version: u16,
    pub fence: Fence,
    pub body: T,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authenticate {
    pub token: String,
    pub lane: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EngineIdentity {
    pub revision: serde_json::Value,
    pub operation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkDuplex {
    pub mcc: u16,
    pub mnc: u16,
    // Pairs avoid integer JSON map keys inside the tagged initialization message.
    pub overrides: Vec<(u8, u32)>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ToEngine {
    Initialize {
        engine_toml: String,
        network_duplex: Vec<NetworkDuplex>,
        frequency_limits: (u32, u32),
        intent: Option<tetra_entities::net_control::channel::HostOperatorIntent>,
        identity: EngineIdentity,
        logging: tetra_station::bootstrap::LoggingConfig,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        radio_authentication: Option<tetra_station::bootstrap::RadioAuthenticationConfig>,
    },
    Controller {
        lease: u64,
    },
    Command {
        lease: u64,
        id: String,
        payload: ControlCommand,
    },
    Submit {
        id: String,
        payload: ControlCommand,
        #[serde(default)]
        report_protocol: Option<u8>,
    },
    Snapshot,
    PrepareStop {
        id: String,
        allow_disruption: bool,
    },
    Intent {
        id: String,
        intent: tetra_entities::net_control::channel::HostOperatorIntent,
    },
    Stop,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromEngine {
    Ready {
        backend: String,
        identity: EngineIdentity,
    },
    Frame {
        payload: ServerFrame,
    },
    Response {
        id: String,
        lease: u64,
        payload: ControlResponse,
    },
    Rejected {
        id: String,
        code: String,
    },
    Record {
        payload: tetra_entities::net_telemetry::channel::RecordingEvent,
        observed_ms: u64,
    },
    Gap {
        count: u64,
    },
    Fault {
        reason: String,
    },
    Stopped,
    StopAdmission {
        id: String,
        accepted: bool,
        reason: Option<String>,
    },
    Operation {
        payload: tetra_core::control::OperatorOutcome,
        operation_id: Option<String>,
    },
    OperatorSnapshot {
        state: serde_json::Value,
    },
    IntentOutcome {
        id: String,
        accepted: bool,
        reason: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Speech {
    pub lease: u64,
    pub created_ms: u64,
    pub payload: ControlCommand,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DownlinkSpeech {
    pub lease: u64,
    pub engine_generation: u64,
    pub created_ms: u64,
    pub payload: ServerFrame,
}

pub fn write<T: Serialize>(stream: &mut impl Write, fence: &Fence, body: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(&Packet {
        version: IPC_VERSION,
        fence: fence.clone(),
        body,
    })
    .map_err(io::Error::other)?;
    if bytes.len() > MAX_IPC_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "IPC packet exceeds limit"));
    }
    stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()
}

pub fn read<T: DeserializeOwned>(stream: &mut impl Read, expected: &Fence) -> io::Result<T> {
    let mut length = [0; 4];
    stream.read_exact(&mut length)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_IPC_BYTES {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid IPC packet length"));
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes)?;
    let packet: Packet<T> = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if packet.version != IPC_VERSION || packet.fence != *expected {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "stale engine IPC generation"));
    }
    Ok(packet.body)
}

/// OS monotonic uptime is shared by processes on this host. Rust Instant is
/// deliberately never serialized, and wall-clock/NTP changes cannot age speech.
#[cfg(windows)]
pub fn monotonic_ms() -> u64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount64() -> u64;
    }
    unsafe { GetTickCount64() }
}

#[cfg(unix)]
pub fn monotonic_ms() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // CLOCK_MONOTONIC is a process-independent clock on supported hosted targets.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    assert_eq!(result, 0, "monotonic clock unavailable");
    (time.tv_sec as u64) * 1000 + (time.tv_nsec as u64) / 1_000_000
}

pub fn fresh(created_ms: u64) -> bool {
    monotonic_ms().checked_sub(created_ms).is_some_and(|age| age <= SPEECH_MAX_AGE_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initialization_roundtrips_nonempty_network_duplex_overrides() {
        let fence = Fence {
            host_lifetime: "host".into(),
            engine_generation: 1,
        };
        let mut bytes = Vec::new();
        write(
            &mut bytes,
            &fence,
            &ToEngine::Initialize {
                engine_toml: "offline".into(),
                network_duplex: vec![NetworkDuplex {
                    mcc: 901,
                    mnc: 9999,
                    overrides: vec![(7, 9_400_000)],
                }],
                frequency_limits: (400_000_000, 450_000_000),
                intent: None,
                identity: EngineIdentity {
                    revision: serde_json::json!({"revision_id":"one"}),
                    operation_id: "start".into(),
                },
                logging: Default::default(),
                radio_authentication: None,
            },
        )
        .unwrap();
        let ToEngine::Initialize { network_duplex, .. } = read::<ToEngine>(&mut &bytes[..], &fence).unwrap() else {
            panic!("initialization")
        };
        assert_eq!(network_duplex[0].overrides, vec![(7, 9_400_000)]);
    }

    #[test]
    fn ipc_rejects_stale_generations_and_unbounded_allocations() {
        let fence = Fence {
            host_lifetime: "host".into(),
            engine_generation: 1,
        };
        let mut bytes = Vec::new();
        write(&mut bytes, &fence, &ToEngine::Stop).unwrap();
        let stale = Fence {
            engine_generation: 2,
            ..fence
        };
        assert!(read::<ToEngine>(&mut &bytes[..], &stale).is_err());
        assert!(read::<ToEngine>(&mut &u32::MAX.to_be_bytes()[..], &stale).is_err());
        assert!(!fresh(monotonic_ms() + 10_000));
        assert!(!fresh(monotonic_ms().saturating_sub(121)));
    }
}

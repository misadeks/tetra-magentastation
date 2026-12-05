//! Private host key records. No key-read API or public serialization of record bytes.
//! Legacy 16-byte TAA1 files remain readable; explicit writes upgrade to format 1.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use subtle::ConstantTimeEq;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const MAGIC: &[u8; 4] = b"MSAK";
const SIZE: usize = 80;

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("radio key storage is unavailable")]
    Io(#[from] std::io::Error),
    #[error("radio key record is corrupt or unsupported; explicit recovery is required")]
    InvalidRecord,
    #[error("key must contain exactly 32 hexadecimal characters")]
    InvalidKey,
    #[error("radio key storage is busy")]
    Busy,
    #[error("radio key version or operation changed")]
    Conflict,
    #[error("radio key storage already exists")]
    AlreadyExists,
    #[error("radio key is not provisioned")]
    NotConfigured,
    #[error("radio key commit outcome is uncertain; reread metadata before any new write")]
    CommitUncertain,
    #[error("unfinished radio-key staging files require local recovery")]
    PendingFile,
}

type Result<T> = std::result::Result<T, KeyError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Initialize,
    Import,
    Generate,
    Enable,
}

impl Operation {
    fn byte(self) -> u8 {
        match self {
            Self::Initialize => 0,
            Self::Import => 1,
            Self::Generate => 2,
            Self::Enable => 3,
        }
    }
    fn from_byte(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Initialize),
            1 => Ok(Self::Import),
            2 => Ok(Self::Generate),
            3 => Ok(Self::Enable),
            _ => Err(KeyError::InvalidRecord),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Metadata {
    pub format_version: u8,
    pub generation: u64,
    pub configured: bool,
    pub enabled: bool,
    pub last_operation: Option<String>,
    pub last_operation_kind: Option<Operation>,
}

pub struct KeyInput([u8; 16]);
impl Drop for KeyInput {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
impl KeyInput {
    pub fn from_bytes(bytes: &mut [u8; 16]) -> Self {
        let key = Self(*bytes);
        bytes.zeroize();
        key
    }
    pub fn from_hex(text: String) -> Result<Self> {
        let text = Zeroizing::new(text);
        if text.len() != 32 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(KeyError::InvalidKey);
        }
        let mut bytes = Zeroizing::new([0; 16]);
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).map_err(|_| KeyError::InvalidKey)?;
        }
        Ok(Self::from_bytes(&mut bytes))
    }
    /// Only newly supplied/generated input can be displayed, never a stored record.
    pub fn display_once(self) -> String {
        self.0.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

struct Record {
    metadata: Metadata,
    operation: Uuid,
    key: [u8; 16],
}
impl Drop for Record {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn private_file(path: &Path) -> Result<File> {
    crate::store::restricted_file(path).map_err(|error| match error {
        crate::Error::Io(error) => KeyError::Io(error),
        _ => KeyError::InvalidRecord,
    })
}

fn sync_parent(path: &Path) -> Result<()> {
    crate::store::sync_parent(path).map_err(|error| match error {
        crate::Error::Io(error) => KeyError::Io(error),
        _ => KeyError::InvalidRecord,
    })
}

fn read(path: &Path) -> Result<Record> {
    let mut file = File::open(path)?;
    let length = file.metadata()?.len();
    if !file.metadata()?.is_file() || !matches!(length, 16 | 80) {
        return Err(KeyError::InvalidRecord);
    }
    let mut bytes = Zeroizing::new([0u8; SIZE]);
    file.read_exact(&mut bytes[..length as usize])?;
    if file.read(&mut [0u8; 1])? != 0 {
        return Err(KeyError::InvalidRecord);
    }
    if length == 16 {
        let mut key = [0; 16];
        key.copy_from_slice(&bytes[..16]);
        return Ok(Record {
            key,
            operation: Uuid::nil(),
            metadata: Metadata {
                format_version: 0,
                generation: 0,
                configured: true,
                enabled: true,
                last_operation: None,
                last_operation_kind: None,
            },
        });
    }
    if &bytes[..4] != MAGIC || bytes[4] != 1 || bytes[5] & !3 != 0 || bytes[7] != 0 || Sha256::digest(&bytes[..48])[..] != bytes[48..] {
        return Err(KeyError::InvalidRecord);
    }
    let generation = u64::from_be_bytes(bytes[8..16].try_into().map_err(|_| KeyError::InvalidRecord)?);
    let operation = Uuid::from_slice(&bytes[16..32]).map_err(|_| KeyError::InvalidRecord)?;
    let configured = bytes[5] & 1 != 0;
    let enabled = bytes[5] & 2 != 0;
    if generation == 0 || operation.is_nil() || (enabled && !configured) || (!configured && bytes[32..48].iter().any(|byte| *byte != 0)) {
        return Err(KeyError::InvalidRecord);
    }
    let kind = Operation::from_byte(bytes[6])?;
    let mut key = [0; 16];
    key.copy_from_slice(&bytes[32..48]);
    Ok(Record {
        key,
        operation,
        metadata: Metadata {
            format_version: 1,
            generation,
            configured,
            enabled,
            last_operation: Some(operation.to_string()),
            last_operation_kind: Some(kind),
        },
    })
}

fn encode(record: &Record) -> Zeroizing<[u8; SIZE]> {
    let mut bytes = Zeroizing::new([0; SIZE]);
    bytes[..4].copy_from_slice(MAGIC);
    bytes[4] = 1;
    bytes[5] = u8::from(record.metadata.configured) | (u8::from(record.metadata.enabled) << 1);
    bytes[6] = record.metadata.last_operation_kind.expect("new records have an operation").byte();
    bytes[8..16].copy_from_slice(&record.metadata.generation.to_be_bytes());
    bytes[16..32].copy_from_slice(record.operation.as_bytes());
    bytes[32..48].copy_from_slice(&record.key);
    let digest = Sha256::digest(&bytes[..48]);
    bytes[48..].copy_from_slice(&digest);
    bytes
}

fn lock(path: &Path) -> Result<File> {
    let target = sibling(path, ".lock");
    let file = match OpenOptions::new().read(true).write(true).open(&target) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => match private_file(&target) {
            Ok(file) => {
                file.sync_all()?;
                sync_parent(&target)?;
                file
            }
            Err(KeyError::Io(error)) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                OpenOptions::new().read(true).write(true).open(&target)?
            }
            Err(error) => return Err(error),
        },
        Err(error) => return Err(error.into()),
    };
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(KeyError::Busy),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

fn publish(path: &Path, record: &Record, create: bool) -> Result<()> {
    let temporary = sibling(path, ".pending");
    let backup = sibling(path, ".previous");
    let saved = sibling(&backup, ".pending");
    if temporary.exists() || saved.exists() {
        return Err(KeyError::PendingFile);
    }
    let bytes = encode(record);
    let mut created_key = false;
    let mut created_backup = false;
    let result = (|| {
        let mut file = private_file(&temporary)?;
        created_key = true;
        #[cfg(test)]
        test_fault(false)?;
        file.write_all(&*bytes)?;
        file.sync_all()?;
        drop(file);
        if create && path.exists() {
            return Err(KeyError::AlreadyExists);
        }
        if path.exists() {
            let previous = read(path)?;
            let mut file = private_file(&saved)?;
            created_backup = true;
            if previous.metadata.format_version == 0 {
                file.write_all(&previous.key)?;
            } else {
                file.write_all(&*encode(&previous))?;
            }
            file.sync_all()?;
            drop(file);
            std::fs::rename(&saved, &backup)?;
            sync_parent(&backup)?;
        }
        std::fs::rename(&temporary, path)?;
        #[cfg(test)]
        test_fault(true).map_err(|_| KeyError::CommitUncertain)?;
        sync_parent(path).map_err(|_| KeyError::CommitUncertain)?;
        Ok(())
    })();
    for (temporary, created) in [(&temporary, created_key), (&saved, created_backup)] {
        if created && temporary.exists() {
            std::fs::remove_file(temporary)?;
        }
    }
    result
}

pub fn metadata(path: &Path) -> Result<Metadata> {
    Ok(read(path)?.metadata.clone())
}

pub fn initialize_disabled(path: &Path) -> Result<Metadata> {
    let _lock = lock(path)?;
    if path.exists() {
        return Err(KeyError::AlreadyExists);
    }
    let operation = Uuid::new_v4();
    let record = Record {
        key: [0; 16],
        operation,
        metadata: Metadata {
            format_version: 1,
            generation: 1,
            configured: false,
            enabled: false,
            last_operation: Some(operation.to_string()),
            last_operation_kind: Some(Operation::Initialize),
        },
    };
    publish(path, &record, true)?;
    Ok(record.metadata.clone())
}

pub struct WriteOutcome {
    pub metadata: Metadata,
    pub replayed: bool,
}

fn confirm_published(path: &Path) -> Result<()> {
    OpenOptions::new().read(true).write(true).open(path)?.sync_all()?;
    sync_parent(path).map_err(|_| KeyError::CommitUncertain)
}

pub fn confirm_generation_replay(path: &Path, operation: Uuid) -> Result<Metadata> {
    let _lock = lock(path)?;
    let record = read(path)?;
    if record.operation != operation || record.metadata.last_operation_kind != Some(Operation::Generate) {
        return Err(KeyError::Conflict);
    }
    confirm_published(path)?;
    Ok(record.metadata.clone())
}

pub fn provision(path: &Path, expected: u64, operation: Uuid, kind: Operation, key: &KeyInput) -> Result<WriteOutcome> {
    if operation.is_nil() || !matches!(kind, Operation::Import | Operation::Generate) {
        return Err(KeyError::Conflict);
    }
    let _lock = lock(path)?;
    let previous = read(path)?;
    if previous.operation == operation {
        if previous.metadata.last_operation_kind != Some(kind) || (kind == Operation::Import && !bool::from(previous.key.ct_eq(&key.0))) {
            return Err(KeyError::Conflict);
        }
        confirm_published(path)?;
        return Ok(WriteOutcome {
            metadata: previous.metadata.clone(),
            replayed: true,
        });
    }
    if previous.metadata.generation != expected {
        return Err(KeyError::Conflict);
    }
    let record = Record {
        key: key.0,
        operation,
        metadata: Metadata {
            format_version: 1,
            generation: expected.checked_add(1).ok_or(KeyError::Conflict)?,
            configured: true,
            enabled: false,
            last_operation: Some(operation.to_string()),
            last_operation_kind: Some(kind),
        },
    };
    publish(path, &record, false)?;
    Ok(WriteOutcome {
        metadata: record.metadata.clone(),
        replayed: false,
    })
}

pub fn set_enabled(path: &Path, expected: u64, operation: Uuid, enabled: bool) -> Result<Metadata> {
    if operation.is_nil() {
        return Err(KeyError::Conflict);
    }
    let _lock = lock(path)?;
    let mut record = read(path)?;
    if record.operation == operation {
        if record.metadata.last_operation_kind == Some(Operation::Enable) && record.metadata.enabled == enabled {
            confirm_published(path)?;
            return Ok(record.metadata.clone());
        }
        return Err(KeyError::Conflict);
    }
    if record.metadata.generation != expected {
        return Err(KeyError::Conflict);
    }
    if enabled && !record.metadata.configured {
        return Err(KeyError::NotConfigured);
    }
    record.operation = operation;
    record.metadata.generation = expected.checked_add(1).ok_or(KeyError::Conflict)?;
    record.metadata.enabled = enabled;
    record.metadata.last_operation = Some(operation.to_string());
    record.metadata.last_operation_kind = Some(Operation::Enable);
    publish(path, &record, false)?;
    Ok(record.metadata.clone())
}

pub fn load_runtime(path: &Path, authenticate_network: bool) -> Result<Option<tetra_config::magentastation::config::RadioAuthentication>> {
    let mut record = read(path)?;
    if !record.metadata.enabled {
        return Ok(None);
    }
    Ok(Some(tetra_config::magentastation::config::RadioAuthentication::from_key_bytes(
        &mut record.key,
        authenticate_network,
    )))
}

#[cfg(test)]
thread_local! {
    static FAULT: std::cell::Cell<Option<(bool, std::io::ErrorKind)>> = const { std::cell::Cell::new(None) };
}
#[cfg(test)]
fn test_fault(after_rename: bool) -> Result<()> {
    FAULT.with(|fault| {
        if let Some((stage, kind)) = fault.get()
            && stage == after_rename
        {
            fault.set(None);
            return Err(std::io::Error::from(kind).into());
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture {
        directory: PathBuf,
        path: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            let directory = std::env::temp_dir().join(format!("ms-radio-key-{}", Uuid::new_v4()));
            std::fs::create_dir(&directory).unwrap();
            let path = directory.join("key");
            Self { directory, path }
        }
        fn input() -> KeyInput {
            KeyInput::from_hex("0123456789abcdef0123456789abcdef".into()).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.directory).unwrap();
        }
    }

    #[test]
    fn explicit_initialization_import_activation_and_legacy_upgrade() {
        let fixture = Fixture::new();
        assert!(matches!(metadata(&fixture.path), Err(KeyError::Io(_))));
        let initial = initialize_disabled(&fixture.path).unwrap();
        assert!(!initial.configured && !initial.enabled);
        assert!(load_runtime(&fixture.path, true).unwrap().is_none());
        assert!(matches!(initialize_disabled(&fixture.path), Err(KeyError::AlreadyExists)));
        assert!(matches!(
            set_enabled(&fixture.path, initial.generation, Uuid::new_v4(), true),
            Err(KeyError::NotConfigured)
        ));
        let imported = provision(
            &fixture.path,
            initial.generation,
            Uuid::new_v4(),
            Operation::Import,
            &Fixture::input(),
        )
        .unwrap();
        assert!(imported.metadata.configured && !imported.metadata.enabled);
        let enabled = set_enabled(&fixture.path, imported.metadata.generation, Uuid::new_v4(), true).unwrap();
        assert!(enabled.enabled);
        assert!(load_runtime(&fixture.path, true).unwrap().is_some());
        let replacement = provision(
            &fixture.path,
            enabled.generation,
            Uuid::new_v4(),
            Operation::Import,
            &Fixture::input(),
        )
        .unwrap();
        assert!(!replacement.metadata.enabled);
        assert!(load_runtime(&fixture.path, true).unwrap().is_none());

        let legacy = fixture.directory.join("legacy");
        std::fs::write(&legacy, [0xfe; 16]).unwrap();
        assert!(metadata(&legacy).unwrap().enabled);
        assert!(load_runtime(&legacy, true).unwrap().is_some());
        provision(&legacy, 0, Uuid::new_v4(), Operation::Import, &Fixture::input()).unwrap();
        assert_eq!(std::fs::read(sibling(&legacy, ".previous")).unwrap(), [0xfe; 16]);
        assert_eq!(metadata(&legacy).unwrap().format_version, 1);
    }

    #[test]
    fn writes_are_versioned_locked_and_replays_do_not_return_stored_keys() {
        let fixture = Fixture::new();
        let initial = initialize_disabled(&fixture.path).unwrap();
        let held = lock(&fixture.path).unwrap();
        assert!(matches!(
            provision(
                &fixture.path,
                initial.generation,
                Uuid::new_v4(),
                Operation::Import,
                &Fixture::input()
            ),
            Err(KeyError::Busy)
        ));
        drop(held);
        let operation = Uuid::new_v4();
        let saved = provision(&fixture.path, initial.generation, operation, Operation::Generate, &Fixture::input()).unwrap();
        assert!(!saved.replayed);
        let replay = confirm_generation_replay(&fixture.path, operation).unwrap();
        let public = serde_json::to_string(&replay).unwrap();
        assert!(!public.contains("0123456789abcdef") && !public.contains("digest"));
        assert!(matches!(
            provision(
                &fixture.path,
                initial.generation,
                Uuid::new_v4(),
                Operation::Import,
                &Fixture::input()
            ),
            Err(KeyError::Conflict)
        ));
        assert!(matches!(
            provision(&fixture.path, initial.generation, operation, Operation::Import, &Fixture::input()),
            Err(KeyError::Conflict)
        ));
        let imported_op = Uuid::new_v4();
        provision(
            &fixture.path,
            saved.metadata.generation,
            imported_op,
            Operation::Import,
            &Fixture::input(),
        )
        .unwrap();
        assert!(
            provision(
                &fixture.path,
                saved.metadata.generation,
                imported_op,
                Operation::Import,
                &Fixture::input()
            )
            .unwrap()
            .replayed
        );
        let different = KeyInput::from_hex("ffffffffffffffffffffffffffffffff".into()).unwrap();
        assert!(matches!(
            provision(&fixture.path, saved.metadata.generation, imported_op, Operation::Import, &different),
            Err(KeyError::Conflict)
        ));
        assert!(matches!(
            confirm_generation_replay(&fixture.path, operation),
            Err(KeyError::Conflict)
        ));
    }

    #[test]
    fn corrupt_records_never_become_default_or_disabled_credentials() {
        let fixture = Fixture::new();
        initialize_disabled(&fixture.path).unwrap();
        let original = std::fs::read(&fixture.path).unwrap();
        for index in [0, 4, 5, 6, 7, 8, 16, 32, 79] {
            let mut damaged = original.clone();
            damaged[index] ^= 0xff;
            std::fs::write(&fixture.path, damaged).unwrap();
            assert!(matches!(load_runtime(&fixture.path, true), Err(KeyError::InvalidRecord)));
        }
        std::fs::write(&fixture.path, &original[..79]).unwrap();
        assert!(matches!(metadata(&fixture.path), Err(KeyError::InvalidRecord)));
        assert!(KeyInput::from_hex("not a key".into()).is_err());
    }

    #[test]
    fn failed_full_or_read_only_writes_preserve_current_key_and_clean_staging() {
        let fixture = Fixture::new();
        let initial = initialize_disabled(&fixture.path).unwrap();
        let original = std::fs::read(&fixture.path).unwrap();
        for kind in [std::io::ErrorKind::StorageFull, std::io::ErrorKind::ReadOnlyFilesystem] {
            FAULT.with(|fault| fault.set(Some((false, kind))));
            assert!(matches!(
                provision(
                    &fixture.path,
                    initial.generation,
                    Uuid::new_v4(),
                    Operation::Import,
                    &Fixture::input()
                ),
                Err(KeyError::Io(_))
            ));
            assert_eq!(std::fs::read(&fixture.path).unwrap(), original);
            assert!(!sibling(&fixture.path, ".pending").exists());
        }
        std::fs::create_dir(sibling(&fixture.path, ".previous")).unwrap();
        assert!(
            provision(
                &fixture.path,
                initial.generation,
                Uuid::new_v4(),
                Operation::Import,
                &Fixture::input()
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&fixture.path).unwrap(), original);
        assert!(!sibling(&fixture.path, ".pending").exists());
        assert!(!sibling(&fixture.path, ".previous.pending").exists());
    }

    #[test]
    fn uncertain_commit_can_be_confirmed_without_redisplaying_a_generated_key() {
        let fixture = Fixture::new();
        let initial = initialize_disabled(&fixture.path).unwrap();
        let operation = Uuid::new_v4();
        FAULT.with(|fault| fault.set(Some((true, std::io::ErrorKind::Other))));
        assert!(matches!(
            provision(&fixture.path, initial.generation, operation, Operation::Generate, &Fixture::input()),
            Err(KeyError::CommitUncertain)
        ));
        let confirmed = confirm_generation_replay(&fixture.path, operation).unwrap();
        assert!(confirmed.configured && !confirmed.enabled);
        assert_eq!(confirmed.last_operation.as_deref(), Some(operation.to_string().as_str()));
    }

    #[test]
    fn interrupted_staging_is_bounded_and_preserved_for_explicit_recovery() {
        let fixture = Fixture::new();
        let initial = initialize_disabled(&fixture.path).unwrap();
        let pending = sibling(&fixture.path, ".pending");
        std::fs::write(&pending, b"unfinished private record").unwrap();
        for _ in 0..2 {
            assert!(matches!(
                provision(
                    &fixture.path,
                    initial.generation,
                    Uuid::new_v4(),
                    Operation::Import,
                    &Fixture::input()
                ),
                Err(KeyError::PendingFile)
            ));
        }
        assert_eq!(std::fs::read(&pending).unwrap(), b"unfinished private record");
        assert_eq!(metadata(&fixture.path).unwrap().generation, initial.generation);
    }
}

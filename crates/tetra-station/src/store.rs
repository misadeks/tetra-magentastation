use std::{
    fs::{File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    Error, Result, StationDocument,
    compiler::{CompiledStation, TargetProfile, compile},
    invalid,
    model::*,
};

#[path = "migration.rs"]
mod migration;
#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;

pub const SCHEMA_VERSION: i64 = 4;
const MAX_REVISIONS: i64 = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionToken {
    pub store_id: String,
    pub recovery_epoch: String,
    pub revision_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingState {
    Pending,
    Ready,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreBinding {
    pub store_id: String,
    pub recovery_epoch: String,
    pub state: BindingState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Heads {
    pub saved: RevisionToken,
    pub boot_selected: RevisionToken,
    pub last_good: Option<RevisionToken>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplySelection {
    pub operation_id: String,
    pub revision: RevisionToken,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LegacyDeviceRevision {
    pub revision: RevisionToken,
    pub device: DeviceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoreMigration {
    pub backup: PathBuf,
    pub legacy_devices: Vec<LegacyDeviceRevision>,
    pub warnings: Vec<String>,
}

/// One connection/writer, deliberately !Sync. Move it into a bounded host worker.
pub struct Store {
    pub(crate) connection: Connection,
    pub(crate) binding: StoreBinding,
    live_pin: Option<String>,
}

pub(crate) fn restricted_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

pub(crate) fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn write_binding(path: &Path, binding: &StoreBinding, create: bool) -> Result<()> {
    let temporary = path.with_extension(format!("{}.binding", Uuid::new_v4()));
    let destination = if create { path } else { temporary.as_path() };
    let mut file = restricted_file(destination)?;
    file.write_all(&serde_json::to_vec(binding)?)?;
    file.sync_all()?;
    drop(file);
    if !create {
        std::fs::rename(&temporary, path)?;
    }
    sync_parent(path)
}

fn read_binding(path: &Path) -> Result<StoreBinding> {
    let bytes = std::fs::read(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::BindingMismatch
        } else {
            e.into()
        }
    })?;
    if bytes.len() > 4096 {
        return Err(Error::BindingMismatch);
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn connection(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        return Err(Error::MissingStore);
    }
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    connection.busy_timeout(Duration::from_secs(2))?;
    connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
    Ok(connection)
}

fn configure(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA journal_mode=DELETE; PRAGMA synchronous=EXTRA; PRAGMA trusted_schema=OFF;
        PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; COMMIT;",
    )?;
    let fk: i64 = connection.query_row("PRAGMA foreign_keys", [], |r| r.get(0))?;
    let sync: i64 = connection.query_row("PRAGMA synchronous", [], |r| r.get(0))?;
    let journal: String = connection.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
    if fk != 1 || sync != 3 || !journal.eq_ignore_ascii_case("delete") {
        return Err(invalid("SQLite did not accept required foreign_keys/DELETE/EXTRA safety profile"));
    }
    Ok(())
}

fn verify(connection: &Connection, binding: &StoreBinding) -> Result<()> {
    verify_version(connection, binding, SCHEMA_VERSION)
}

fn snapshot_schema(c: &Connection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('revisions') WHERE name='document')",
        [],
        |r| r.get(0),
    )?)
}

fn table_exists(c: &Connection, name: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
        [name],
        |r| r.get(0),
    )?)
}

fn legacy_resume_flag(c: &Connection) -> Result<Option<bool>> {
    Ok(c.query_row(
        "SELECT json_extract(body,'$.resume_on_cold_boot') FROM operator_state WHERE singleton=1",
        [],
        |r| r.get::<_, Option<bool>>(0),
    )
    .optional()?
    .flatten())
}

fn verify_version(connection: &Connection, binding: &StoreBinding, expected: i64) -> Result<()> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version != expected {
        return Err(Error::Schema(version));
    }
    let (store, epoch): (String, String) =
        connection.query_row("SELECT store_id,recovery_epoch FROM identity WHERE singleton=1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    if store != binding.store_id || epoch != binding.recovery_epoch {
        return Err(Error::BindingMismatch);
    }
    let integrity: String = connection.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if integrity != "ok" {
        return Err(invalid("SQLite integrity check failed"));
    }
    let violations: i64 = connection.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
    if violations != 0 {
        return Err(invalid("SQLite foreign key check failed"));
    }
    Ok(())
}

fn parse<T: serde::de::DeserializeOwned>(value: String) -> Result<T> {
    Ok(serde_json::from_str(&value)?)
}

impl Store {
    /// Explicit offline migration of supported old schemas to the current relational format.
    /// A protected SQLite backup precedes the transaction; shared data and revision IDs survive.
    pub fn migrate_v1(database: &Path, binding_path: &Path, target: &TargetProfile) -> Result<StoreMigration> {
        let binding = read_binding(binding_path)?;
        if binding.state != BindingState::Ready {
            return Err(Error::ProvisioningPending);
        }
        let mut c = connection(database)?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if !matches!(version, 1..=3) {
            return Err(Error::Schema(version));
        }
        verify_version(&c, &binding, version)?;
        let snapshot = snapshot_schema(&c)?;
        let legacy_resume = if version == 3 { None } else { legacy_resume_flag(&c)? };
        let archive = table_exists(&c, "legacy_host_devices")?;
        configure(&c)?;
        let mut backup_name = database.as_os_str().to_os_string();
        backup_name.push(format!(".schema{version}-{}.backup", Uuid::new_v4()));
        let backup = PathBuf::from(backup_name);
        restricted_file(&backup)?.sync_all()?;
        let mut destination = connection(&backup)?;
        {
            let job = rusqlite::backup::Backup::new(&c, &mut destination)?;
            job.run_to_completion(64, Duration::from_millis(5), None)?;
        }
        verify_version(&destination, &binding, version)?;
        drop(destination);
        OpenOptions::new().read(true).write(true).open(&backup)?.sync_all()?;
        sync_parent(&backup)?;
        if version == 3 {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("schema_v4_upgrade.sql"))?;
            #[cfg(test)]
            tests::crash_at("migration-before-commit");
            tx.commit()?;
            #[cfg(test)]
            tests::crash_at("migration-after-commit");
            verify(&c, &binding)?;
            return Ok(StoreMigration {
                backup,
                legacy_devices: Vec::new(),
                warnings: vec![
                    "added typed SDS report requests and durable read receipts; existing messages have unknown report-request flags".into(),
                ],
            });
        }
        let old_tables = migration::tables(&c)?;
        let shared = migration::SharedData::read(&c)?;
        let (store_id, recovery_epoch, journal_floor, submission_epoch): (String, String, i64, String) = c.query_row(
            "SELECT store_id,recovery_epoch,journal_floor,submission_epoch FROM identity WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let (saved_head, boot_head, good_head): (String, String, Option<String>) = c.query_row(
            "SELECT saved,boot_selected,last_good FROM station_head WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let operations: Vec<(String, String, bool)> = if table_exists(&c, "applies")? {
            c.prepare("SELECT operation_id,revision_id,initialized FROM applies")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            Vec::new()
        };
        if operations.len() > 1 {
            return Err(invalid("old store has multiple activation operations; no operation was discarded"));
        }
        let receipts: Vec<(String, String, String, String)> = if table_exists(&c, "commits")? {
            c.prepare("SELECT revision_id,submission_key,payload_digest,base_id FROM commits")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<_>>()?
        } else {
            Vec::new()
        };
        let saved_id: String = c.query_row("SELECT saved FROM station_head WHERE singleton=1", [], |row| row.get(0))?;
        let ids = c
            .prepare("SELECT id,ordinal,parent FROM revisions ORDER BY ordinal")?
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut snapshots = Vec::new();
        let mut legacy_devices = Vec::new();
        let mut saved_contacts = Vec::new();
        let mut saved_document = None;
        for (id, ordinal, parent) in ids {
            let (mut document, contacts, revision_target) = if snapshot {
                let (text, metadata): (String, String) = c.query_row("SELECT document,target FROM revisions WHERE id=?", [&id], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
                let mut value: serde_json::Value = serde_json::from_str(&text)?;
                let contacts =
                    crate::compiler::extract_contacts(value.get_mut("codeplug").ok_or_else(|| invalid("stored codeplug missing"))?)?;
                (serde_json::from_value(value)?, contacts, parse::<TargetProfile>(metadata)?)
            } else {
                (read_legacy_revision(&c, &id)?, read_legacy_contacts(&c, &id)?, target.clone())
            };
            if version == 1 && legacy_resume == Some(true) {
                document.codeplug.startup.choice = StartupChoice::LastValid {
                    fallback: HomeSelection::default(),
                };
            }
            // Migration does not discard historical programming to match today's hardware.
            // The host revalidates the selected version against current limits before Apply.
            compile(&document, &TargetProfile::default())?;
            if version == 1 {
                let (backend, programming): (String, Option<String>) =
                    c.query_row("SELECT backend,programming FROM device WHERE revision_id=?", [&id], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?;
                let device = DeviceConfig {
                    backend: match backend.as_str() {
                        "None" => PhyBackend::None,
                        "SoapySdr" => PhyBackend::SoapySdr,
                        _ => return Err(invalid("invalid v1 stored device backend")),
                    },
                    soapysdr: programming.map(parse).transpose()?,
                };
                crate::compiler::validate_device(&device, &TargetProfile::default())?;
                legacy_devices.push(LegacyDeviceRevision {
                    revision: RevisionToken {
                        store_id: binding.store_id.clone(),
                        recovery_epoch: binding.recovery_epoch.clone(),
                        revision_id: id.clone(),
                    },
                    device,
                });
            }
            if id == saved_id {
                saved_document = Some(document.clone());
                saved_contacts = contacts;
            }
            snapshots.push((id, ordinal, parent, document, revision_target));
        }
        if archive {
            legacy_devices = c
                .prepare("SELECT revision_id,programming FROM legacy_host_devices ORDER BY revision_id")?
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .into_iter()
                .map(|(id, device)| {
                    Ok(LegacyDeviceRevision {
                        revision: RevisionToken {
                            store_id: binding.store_id.clone(),
                            recovery_epoch: binding.recovery_epoch.clone(),
                            revision_id: id,
                        },
                        device: parse(device)?,
                    })
                })
                .collect::<Result<_>>()?;
        }
        // SQLite's documented table rebuild requires FKs off outside the transaction; verify before re-enabling.
        c.pragma_update(None, "foreign_keys", false)?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        migration::rename_tables(&tx, &old_tables)?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute(
            "INSERT INTO identity VALUES(1,?,?,?,?)",
            params![store_id, recovery_epoch, journal_floor, submission_epoch],
        )?;
        for (id, ordinal, parent, document, revision_target) in &snapshots {
            tx.execute(
                "INSERT INTO revisions(id,ordinal,parent,model_version) VALUES(?,?,?,2)",
                params![id, ordinal, parent],
            )?;
            crate::programming::write(&tx, id, document, revision_target)?;
        }
        for (id, key, digest, base) in receipts {
            if tx.execute(
                "UPDATE revisions SET submission_key=?,payload_digest=?,base_id=? WHERE id=? AND submission_key IS NULL",
                params![key, digest, base, id],
            )? != 1
            {
                return Err(invalid(
                    "old save receipt cannot be attached to exactly one version; original data preserved",
                ));
            }
        }
        tx.execute(
            "INSERT INTO station_head(singleton,saved,boot_selected,last_good) VALUES(1,?,?,?)",
            params![saved_head, boot_head, good_head],
        )?;
        if let Some((operation, revision, initialized)) = operations.first() {
            tx.execute(
                "UPDATE station_head SET operation_id=?,operation_revision=?,operation_initialized=?",
                params![operation, revision, initialized],
            )?;
        }
        shared.write(&tx)?;
        let saved_document = saved_document.ok_or_else(|| invalid("saved programming version is missing"))?;
        let seeded = crate::address_book::seed_contacts(&tx, &saved_contacts, &saved_document)?;
        for table in old_tables {
            tx.execute_batch(&format!("DROP TABLE \"migration_old_{table}\";"))?;
        }
        let violations: i64 = tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
        if violations != 0 {
            return Err(invalid("schema 4 migration foreign-key validation failed"));
        }
        #[cfg(test)]
        tests::crash_at("migration-before-commit");
        tx.commit()?;
        #[cfg(test)]
        tests::crash_at("migration-after-commit");
        c.pragma_update(None, "foreign_keys", true)?;
        verify(&c, &binding)?;
        let mut warnings = vec![
            "stored JSON was replaced by typed SQL rows; version IDs, selected versions, retry results and shared data were preserved"
                .into(),
            "legacy hardware retained only in protected backup and migration receipt; explicitly configure host TOML".into(),
            format!(
                "moved {seeded} contacts from the saved revision into the shared address book; older contact versions remain only in the backup"
            ),
        ];
        if let Some(resume) = legacy_resume {
            warnings.push(format!(
                "removed legacy operator resume_on_cold_boot={resume}; {}",
                if version == 1 && resume {
                    "v1 cold-start behavior preserved as startup.choice=last_valid with legacy defaults as fallback"
                } else if version == 1 {
                    "v1 programmed cold-start defaults preserved"
                } else {
                    "authored v2 startup.choice preserved unchanged"
                }
            ));
        }
        Ok(StoreMigration {
            backup,
            legacy_devices,
            warnings,
        })
    }

    /// Explicit provisioning only. On interruption the pending binding must be finalized explicitly.
    pub fn initialize(database: &Path, binding_path: &Path, document: &StationDocument, target: &TargetProfile) -> Result<Self> {
        if database.exists() || binding_path.exists() {
            return Err(Error::BindingMismatch);
        }
        compile(document, target)?;
        let binding = StoreBinding {
            store_id: Uuid::new_v4().to_string(),
            recovery_epoch: Uuid::new_v4().to_string(),
            state: BindingState::Pending,
        };
        write_binding(binding_path, &binding, true)?;
        Self::complete_initialization(database, binding_path, binding, document, target)
    }

    /// Explicitly resume provisioning interrupted before the first DB transaction committed.
    /// Never overwrites an existing nonempty database or allocates another station identity.
    pub fn resume_initialization(database: &Path, binding_path: &Path, document: &StationDocument, target: &TargetProfile) -> Result<Self> {
        let binding = read_binding(binding_path)?;
        if binding.state != BindingState::Pending {
            return Err(Error::BindingMismatch);
        }
        if database.exists() && std::fs::metadata(database)?.len() != 0 {
            let c = connection(database)?;
            let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version != 0 {
                drop(c);
                return Self::finalize_initialization(database, binding_path);
            }
        }
        compile(document, target)?;
        Self::complete_initialization(database, binding_path, binding, document, target)
    }

    fn complete_initialization(
        database: &Path,
        binding_path: &Path,
        mut binding: StoreBinding,
        document: &StationDocument,
        target: &TargetProfile,
    ) -> Result<Self> {
        if !database.exists() {
            restricted_file(database)?.sync_all()?;
            sync_parent(database)?;
        } else if std::fs::metadata(database)?.len() != 0 {
            let c = connection(database)?;
            let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            let tables: i64 = c.query_row("SELECT count(*) FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%'", [], |r| {
                r.get(0)
            })?;
            if version != 0 || tables != 0 {
                return Err(Error::BindingMismatch);
            }
        }
        let mut c = connection(database)?;
        configure(&c)?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute(
            "INSERT INTO identity(singleton,store_id,recovery_epoch,submission_epoch) VALUES(1,?,?,?)",
            params![binding.store_id, binding.recovery_epoch, Uuid::new_v4().to_string()],
        )?;
        let id = Uuid::new_v4().to_string();
        insert_revision(&tx, &id, None, document, target)?;
        tx.execute(
            "INSERT INTO station_head(singleton,saved,boot_selected) VALUES(1,?,?)",
            params![id, id],
        )?;
        tx.commit()?;
        verify(&c, &binding)?;
        binding.state = BindingState::Ready;
        write_binding(binding_path, &binding, false)?;
        Ok(Self {
            connection: c,
            binding,
            live_pin: None,
        })
    }

    /// Never creates, imports, repairs or falls back to another identity.
    pub fn open(database: &Path, binding_path: &Path) -> Result<Self> {
        let binding = read_binding(binding_path)?;
        if binding.state != BindingState::Ready {
            return Err(Error::ProvisioningPending);
        }
        let c = connection(database)?;
        verify(&c, &binding)?;
        configure(&c)?;
        Ok(Self {
            connection: c,
            binding,
            live_pin: None,
        })
    }

    /// Explicit recovery for a DB committed before its pending external binding was published.
    pub fn finalize_initialization(database: &Path, binding_path: &Path) -> Result<Self> {
        let mut binding = read_binding(binding_path)?;
        if binding.state != BindingState::Pending {
            return Err(Error::BindingMismatch);
        }
        let c = connection(database)?;
        verify(&c, &binding)?;
        configure(&c)?;
        binding.state = BindingState::Ready;
        write_binding(binding_path, &binding, false)?;
        Ok(Self {
            connection: c,
            binding,
            live_pin: None,
        })
    }

    /// Explicit adoption preserves the station ID, rotates recovery identity and quarantines pending sends.
    pub fn adopt(database: &Path, binding_path: &Path) -> Result<Self> {
        if binding_path.exists() {
            return Err(Error::BindingMismatch);
        }
        let mut c = connection(database)?;
        let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(Error::Schema(version));
        }
        let (store_id, recovery_epoch) = c.query_row("SELECT store_id,recovery_epoch FROM identity", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let previous = StoreBinding {
            store_id,
            recovery_epoch,
            state: BindingState::Ready,
        };
        verify(&c, &previous)?;
        configure(&c)?;
        let mut binding = StoreBinding {
            store_id: previous.store_id,
            recovery_epoch: Uuid::new_v4().to_string(),
            state: BindingState::Pending,
        };
        write_binding(binding_path, &binding, true)?;
        recover_dataset(&mut c, &binding)?;
        verify(&c, &binding)?;
        binding.state = BindingState::Ready;
        write_binding(binding_path, &binding, false)?;
        Ok(Self {
            connection: c,
            binding,
            live_pin: None,
        })
    }

    /// Resume interrupted adoption; an unbound copy is conservatively treated as recovery.
    pub fn resume_adoption(database: &Path, binding_path: &Path) -> Result<Self> {
        let mut binding = read_binding(binding_path)?;
        if binding.state != BindingState::Pending {
            return Err(Error::BindingMismatch);
        }
        let mut c = connection(database)?;
        let epoch: String = c.query_row("SELECT recovery_epoch FROM identity WHERE singleton=1", [], |r| r.get(0))?;
        verify(
            &c,
            &StoreBinding {
                store_id: binding.store_id.clone(),
                recovery_epoch: epoch,
                state: BindingState::Ready,
            },
        )?;
        configure(&c)?;
        recover_dataset(&mut c, &binding)?;
        binding.state = BindingState::Ready;
        write_binding(binding_path, &binding, false)?;
        Ok(Self {
            connection: c,
            binding,
            live_pin: None,
        })
    }

    pub fn identity(&self) -> &StoreBinding {
        &self.binding
    }
    pub(crate) fn token(&self, id: String) -> RevisionToken {
        RevisionToken {
            store_id: self.binding.store_id.clone(),
            recovery_epoch: self.binding.recovery_epoch.clone(),
            revision_id: id,
        }
    }
    pub(crate) fn check_token(&self, token: &RevisionToken) -> Result<()> {
        if token.store_id != self.binding.store_id || token.recovery_epoch != self.binding.recovery_epoch {
            return Err(Error::BindingMismatch);
        }
        Ok(())
    }
    pub fn heads(&self) -> Result<Heads> {
        let (saved, boot, good): (String, String, Option<String>) = self.connection.query_row(
            "SELECT saved,boot_selected,last_good FROM station_head WHERE singleton=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok(Heads {
            saved: self.token(saved),
            boot_selected: self.token(boot),
            last_good: good.map(|id| self.token(id)),
        })
    }

    /// Retention protection only, never readiness evidence. Host pins its actual engine-loaded revision.
    pub fn pin_engine_revision(&mut self, revision: Option<&RevisionToken>) -> Result<()> {
        if let Some(revision) = revision {
            self.check_token(revision)?;
            self.compiled_revision(revision)?;
        }
        self.live_pin = revision.map(|revision| revision.revision_id.clone());
        Ok(())
    }
    pub fn read_revision(&self, token: &RevisionToken) -> Result<StationDocument> {
        self.check_token(token)?;
        read_document(&self.connection, &token.revision_id)
    }
    pub fn compiled_revision(&self, token: &RevisionToken) -> Result<CompiledStation> {
        self.check_token(token)?;
        compile(
            &self.read_revision(token)?,
            &crate::programming::target(&self.connection, &token.revision_id)?,
        )
    }

    /// Durable CAS save. Never changes boot-selected/last-good or any live projection.
    pub fn commit(
        &mut self,
        expected: &RevisionToken,
        document: &StationDocument,
        target: &TargetProfile,
        submission_key: &str,
    ) -> Result<RevisionToken> {
        self.check_token(expected)?;
        check_key(submission_key)?;
        compile(document, target)?;
        let payload_digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&(expected, document, target))?));
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((digest, id)) = tx
            .query_row(
                "SELECT payload_digest,id FROM revisions WHERE submission_key=?",
                [submission_key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            if digest != payload_digest {
                return Err(Error::Conflict);
            }
            drop(tx);
            return Ok(self.token(id));
        }
        let saved: String = tx.query_row("SELECT saved FROM station_head WHERE singleton=1", [], |r| r.get(0))?;
        if saved != expected.revision_id {
            return Err(Error::Conflict);
        }
        prune_revisions(&tx, self.live_pin.as_deref())?;
        let count: i64 = tx.query_row("SELECT count(*) FROM revisions", [], |r| r.get(0))?;
        if count >= MAX_REVISIONS {
            return Err(Error::Quota("retained configuration revisions"));
        }
        let id = Uuid::new_v4().to_string();
        insert_revision(&tx, &id, Some(&expected.revision_id), document, target)?;
        if tx.execute(
            "UPDATE station_head SET saved=? WHERE singleton=1 AND saved=?",
            params![id, expected.revision_id],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        tx.execute(
            "UPDATE revisions SET submission_key=?,payload_digest=?,base_id=? WHERE id=?",
            params![submission_key, payload_digest, expected.revision_id, id],
        )?;
        #[cfg(test)]
        tests::crash_at("save-before-commit");
        tx.commit()?;
        #[cfg(test)]
        tests::crash_at("save-after-commit");
        Ok(self.token(id))
    }

    /// Call only after host authorization and live disruptive-operation admission.
    pub fn select_apply(&mut self, target: &RevisionToken, operation_id: &str) -> Result<ApplySelection> {
        self.check_token(target)?;
        check_key(operation_id)?;
        self.compiled_revision(target)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(id) = tx
            .query_row(
                "SELECT operation_revision FROM station_head WHERE operation_id=?",
                [operation_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if id != target.revision_id {
                return Err(Error::Conflict);
            }
            return Ok(ApplySelection {
                operation_id: operation_id.into(),
                revision: target.clone(),
            });
        }
        let unresolved: i64 = tx.query_row(
            "SELECT count(*) FROM station_head WHERE operation_id IS NOT NULL AND operation_initialized=0",
            [],
            |r| r.get(0),
        )?;
        if unresolved != 0 {
            return Err(Error::Conflict);
        }
        tx.execute(
            "UPDATE station_head SET boot_selected=?,operation_id=?,operation_revision=?,operation_initialized=0 WHERE singleton=1",
            params![target.revision_id, operation_id, target.revision_id],
        )?;
        tx.commit()?;
        Ok(ApplySelection {
            operation_id: operation_id.into(),
            revision: target.clone(),
        })
    }

    pub fn applying(&self) -> Result<Option<ApplySelection>> {
        let row: Option<(String, String)> = self
            .connection
            .query_row(
                "SELECT operation_id,operation_revision FROM station_head WHERE operation_id IS NOT NULL AND operation_initialized=0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.map(|(operation_id, id)| ApplySelection {
            operation_id,
            revision: self.token(id),
        }))
    }

    /// Explicit maintenance selection for the next start; never starts an engine or fakes readiness.
    pub fn select_startup(&mut self, target: &RevisionToken) -> Result<()> {
        self.check_token(target)?;
        self.compiled_revision(target)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unresolved: i64 = tx.query_row(
            "SELECT count(*) FROM station_head WHERE operation_id IS NOT NULL AND operation_initialized=0",
            [],
            |r| r.get(0),
        )?;
        if unresolved != 0 {
            return Err(Error::Conflict);
        }
        tx.execute("UPDATE station_head SET boot_selected=? WHERE singleton=1", [&target.revision_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Historical last-good evidence only, independent of future boot selection.
    /// Host must first verify a fresh matching engine ACK.
    pub fn record_initialized(&mut self, selection: &ApplySelection) -> Result<()> {
        self.check_token(&selection.revision)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE station_head SET operation_initialized=1 WHERE operation_id=? AND operation_revision=?",
            params![selection.operation_id, selection.revision.revision_id],
        )?;
        if changed != 1 {
            return Err(Error::Conflict);
        }
        if tx.execute(
            "UPDATE station_head SET last_good=? WHERE singleton=1",
            [&selection.revision.revision_id],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        tx.commit()?;
        Ok(())
    }

    pub fn fail_apply(&mut self, selection: &ApplySelection) -> Result<()> {
        self.check_token(&selection.revision)?;
        if self.connection.execute(
            "UPDATE station_head SET operation_id=NULL,operation_revision=NULL,operation_initialized=0
                WHERE operation_id=? AND operation_revision=? AND operation_initialized=0",
            params![selection.operation_id, selection.revision.revision_id],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }

    /// Consistent online SQLite backup; destination must be a new protected file.
    pub fn backup(&self, destination: &Path) -> Result<()> {
        restricted_file(destination)?.sync_all()?;
        let mut dest = connection(destination)?;
        {
            let backup = rusqlite::backup::Backup::new(&self.connection, &mut dest)?;
            backup.run_to_completion(64, Duration::from_millis(5), None)?;
        }
        verify(&dest, &self.binding)?;
        OpenOptions::new().read(true).write(true).open(destination)?.sync_all()?;
        sync_parent(destination)?;
        Ok(())
    }

    /// Offline recovery: consume/drop every Store first. A pending binding fences interrupted restore.
    /// Pending outbox submissions are quarantined, even when the backup called them queued.
    pub fn restore(database: &Path, binding_path: &Path, backup: &Path) -> Result<Self> {
        Self::restore_inner(database, binding_path, backup, false)
    }

    /// Explicit continuation after a restore was interrupted between DB and binding publication.
    pub fn resume_restore(database: &Path, binding_path: &Path, backup: &Path) -> Result<Self> {
        Self::restore_inner(database, binding_path, backup, true)
    }

    /// Check a backup without dropping the live store or starting recovery.
    pub fn validate_restore_backup(database: &Path, binding_path: &Path, backup: &Path, resume: bool) -> Result<()> {
        Self::restore_backup_binding(database, binding_path, backup, resume).map(|_| ())
    }

    fn restore_backup_binding(database: &Path, binding_path: &Path, backup: &Path, resume: bool) -> Result<StoreBinding> {
        let old = read_binding(binding_path)?;
        if (old.state == BindingState::Pending) != resume {
            return Err(Error::ProvisioningPending);
        }
        if database == backup || database.exists() && database.canonicalize()? == backup.canonicalize()? {
            return Err(invalid("backup and live DB paths must differ"));
        }
        let source = connection(backup)?;
        let version: i64 = source.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(Error::Schema(version));
        }
        // A backup may have an older epoch, but must be the same station and schema.
        let backup_epoch: String = source.query_row("SELECT recovery_epoch FROM identity WHERE singleton=1", [], |r| r.get(0))?;
        let backup_binding = StoreBinding {
            store_id: old.store_id.clone(),
            recovery_epoch: backup_epoch,
            state: BindingState::Ready,
        };
        verify(&source, &backup_binding)?;
        Ok(old)
    }

    fn restore_inner(database: &Path, binding_path: &Path, backup: &Path, resume: bool) -> Result<Self> {
        let old = Self::restore_backup_binding(database, binding_path, backup, resume)?;
        let reference_guards = if resume {
            (0..=u8::MAX).map(|reference| (0, reference)).collect()
        } else {
            match report_reference_guards(database) {
                Ok(guards) => guards,
                Err(Error::Sql(error))
                    if matches!(
                        error.sqlite_error_code(),
                        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                    ) =>
                {
                    (0..=u8::MAX).map(|reference| (0, reference)).collect()
                }
                Err(Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                    (0..=u8::MAX).map(|reference| (0, reference)).collect()
                }
                Err(error) => return Err(error),
            }
        };
        let mut binding = StoreBinding {
            store_id: old.store_id,
            recovery_epoch: if resume { old.recovery_epoch } else { Uuid::new_v4().to_string() },
            state: BindingState::Pending,
        };
        write_binding(binding_path, &binding, false)?;
        if !database.exists() {
            restricted_file(database)?.sync_all()?;
            sync_parent(database)?;
        }
        // SQLite's restore API obtains the required exclusive lock; never replace an open DB file.
        let restore = || -> Result<Connection> {
            let mut dest = connection(database)?;
            dest.restore("main", backup, None::<fn(rusqlite::backup::Progress)>)?;
            Ok(dest)
        };
        let mut dest = match restore() {
            Ok(connection) => connection,
            Err(Error::Sql(error))
                if matches!(
                    error.sqlite_error_code(),
                    Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase)
                ) =>
            {
                // Offline restore only: preserve the damaged DB and its recovery files as one bundle.
                // Never truncate corruption in normal open, or leave its hot journal next to a fresh DB.
                preserve_damaged(database, &binding.recovery_epoch)?;
                restricted_file(database)?.sync_all()?;
                sync_parent(database)?;
                restore()?
            }
            Err(error) => return Err(error),
        };
        configure(&dest)?;
        recover_dataset(&mut dest, &binding)?;
        let tx = dest.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (peer, reference) in reference_guards {
            tx.execute(
                "INSERT OR IGNORE INTO sds_reference_guards(peer,reference) VALUES(?,?)",
                params![peer, reference],
            )?;
        }
        let guards: i64 = tx.query_row("SELECT count(*) FROM sds_reference_guards", [], |row| row.get(0))?;
        if guards > 4096 {
            tx.execute("DELETE FROM sds_reference_guards", [])?;
            for reference in 0..=u8::MAX {
                tx.execute("INSERT INTO sds_reference_guards(peer,reference) VALUES(0,?)", [reference])?;
            }
        }
        tx.commit()?;
        verify(&dest, &binding)?;
        binding.state = BindingState::Ready;
        write_binding(binding_path, &binding, false)?;
        Ok(Self {
            connection: dest,
            binding,
            live_pin: None,
        })
    }
}

fn report_reference_guards(database: &Path) -> Result<Vec<(u32, u8)>> {
    if !database.exists() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound).into());
    }
    let connection = connection(database)?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let query = match version {
        4 => {
            "SELECT COALESCE(remote_peer,0),remote_reference FROM attempts WHERE remote_reference IS NOT NULL
              UNION SELECT peer,reference FROM sds_reference_guards LIMIT 4097"
        }
        3 => {
            "SELECT DISTINCT COALESCE(m.destination,m.peer,0),a.remote_reference FROM attempts a
              JOIN messages m ON m.id=a.message_id WHERE a.remote_reference IS NOT NULL LIMIT 4097"
        }
        other => return Err(Error::Schema(other)),
    };
    let guards = connection
        .prepare(query)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<Vec<(u32, u8)>>>()?;
    Ok(if guards.len() > 4096 {
        (0..=u8::MAX).map(|reference| (0, reference)).collect()
    } else {
        guards
    })
}

fn preserve_damaged(database: &Path, epoch: &str) -> Result<()> {
    let mut name = database.as_os_str().to_os_string();
    name.push(format!(".pre-restore-{epoch}-{}", Uuid::new_v4()));
    let preserved = std::path::PathBuf::from(name);
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut source = database.as_os_str().to_os_string();
        source.push(suffix);
        let mut destination = preserved.as_os_str().to_os_string();
        destination.push(suffix);
        let source = std::path::PathBuf::from(source);
        if source.exists() {
            std::fs::rename(source, destination)?;
        }
    }
    sync_parent(database)
}

fn recover_dataset(connection: &mut Connection, binding: &StoreBinding) -> Result<()> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute(
        "UPDATE identity SET recovery_epoch=?,submission_epoch=? WHERE singleton=1",
        params![binding.recovery_epoch, Uuid::new_v4().to_string()],
    )?;
    tx.execute(
        "UPDATE messages SET version=version+1 WHERE id IN (SELECT message_id FROM outbox
        WHERE state IN ('queued','dispatching','admitted') OR (state='local_result' AND
            (SELECT local_result FROM attempts WHERE message_id=outbox.message_id ORDER BY rowid DESC LIMIT 1) IN ('delayed','unknown')))",
        [],
    )?;
    tx.execute(
        "UPDATE outbox SET state='unknown' WHERE state IN ('queued','dispatching','admitted')
        OR (state='local_result' AND (SELECT local_result
            FROM attempts WHERE message_id=outbox.message_id ORDER BY rowid DESC LIMIT 1) IN ('delayed','unknown'))",
        [],
    )?;
    tx.execute(
        "UPDATE attempts SET state='unknown' WHERE state IN ('dispatching','admitted')
        OR (state='local_result' AND local_result IN ('delayed','unknown'))",
        [],
    )?;
    tx.execute(
        "UPDATE station_head SET operation_id=NULL,operation_revision=NULL,operation_initialized=0",
        [],
    )?;
    tx.execute(
        "UPDATE read_reports SET state='unknown',reason='restored receipt custody cannot be replayed'
         WHERE state IN ('queued','dispatching','admitted')",
        [],
    )?;
    tx.execute(
        "INSERT INTO read_reports(message_id,destination,protocol_id,reference,state,reason)
         SELECT id,peer,pid,sds_reference,'unknown','restored incoming reference is not fresh receipt intent'
         FROM messages WHERE deleted=0 AND direction='incoming' AND kind='sds_tl' AND is_group=0
         AND delivery_report_request IN (2,3) AND peer BETWEEN 1 AND 16777215 AND pid BETWEEN 128 AND 255
         AND sds_reference IS NOT NULL ON CONFLICT(message_id) DO NOTHING",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn check_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 128 || key.chars().any(char::is_control) {
        return Err(invalid("operation key must be 1..=128 bytes without control characters"));
    }
    Ok(())
}

fn prune_revisions(tx: &Transaction<'_>, live_pin: Option<&str>) -> Result<()> {
    // Keep 16 rollback revisions plus every currently selected/pinned revision.
    tx.execute(
        "DELETE FROM revisions WHERE id NOT IN (SELECT id FROM revisions ORDER BY ordinal DESC LIMIT 16)
        AND id NOT IN (SELECT saved FROM station_head UNION SELECT boot_selected FROM station_head
                      UNION SELECT last_good FROM station_head WHERE last_good IS NOT NULL
                      UNION SELECT operation_revision FROM station_head WHERE operation_revision IS NOT NULL)
        AND (? IS NULL OR id<>?)",
        params![live_pin, live_pin],
    )?;
    Ok(())
}

fn insert_revision(tx: &Transaction<'_>, id: &str, parent: Option<&str>, document: &StationDocument, target: &TargetProfile) -> Result<()> {
    tx.execute(
        "INSERT INTO revisions(id,ordinal,parent,model_version) VALUES(?,(SELECT COALESCE(MAX(ordinal),0)+1 FROM revisions),?,2)",
        params![id, parent],
    )?;
    crate::programming::write(tx, id, document, target)?;
    Ok(())
}

fn read_document(c: &Connection, id: &str) -> Result<StationDocument> {
    crate::programming::read(c, id)
}

fn rows<T>(c: &Connection, sql: &str, id: &str, map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    Ok(c.prepare(sql)?.query_map([id], map)?.collect::<rusqlite::Result<_>>()?)
}

/// Legacy relational layout reader, called only by explicit offline migration.
fn read_legacy_revision(c: &Connection, id: &str) -> Result<StationDocument> {
    let (codeplug_id, home_network): (String, String) = c
        .query_row("SELECT codeplug_id,home_network FROM revisions WHERE id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    let (issi, subscriber_class, registration): (u32, u8, String) = c.query_row(
        "SELECT issi,subscriber_class,registration FROM subscriber WHERE revision_id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let version: i64 = c.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let (seeds, features): (String, String) = c.query_row(
        if version == 1 {
            "SELECT seeds,features FROM device WHERE revision_id=?"
        } else {
            "SELECT seeds,features FROM revision_settings WHERE revision_id=?"
        },
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut networks = rows(
        c,
        "SELECT id,name,position,mcc,mnc,priority_hint FROM networks WHERE revision_id=? ORDER BY position,id",
        id,
        |r| {
            Ok(Network {
                id: r.get(0)?,
                name: r.get(1)?,
                order: r.get(2)?,
                mcc: r.get(3)?,
                mnc: r.get(4)?,
                priority_hint: r.get(5)?,
                duplex: Default::default(),
            })
        },
    )?;
    for network in &mut networks {
        network.duplex = if version == 1 {
            rows(c, "SELECT idx,hz FROM duplex WHERE revision_id=? ORDER BY idx", id, |r| {
                Ok((r.get::<_, u8>(0)?, r.get::<_, u32>(1)?))
            })?
            .into_iter()
            .collect()
        } else {
            c.prepare("SELECT idx,hz FROM network_duplex WHERE revision_id=? AND network_id=? ORDER BY idx")?
                .query_map(params![id, network.id], |r| Ok((r.get::<_, u8>(0)?, r.get::<_, u32>(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
    }
    let choice = if version == 1 {
        StartupChoice::default()
    } else {
        let (mode, talkgroup, folder, scanlist): (String, Option<String>, Option<String>, Option<String>) = c.query_row(
            "SELECT mode,talkgroup_id,folder_id,scanlist_id FROM startup_home WHERE revision_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        let home = HomeSelection {
            talkgroup,
            folder,
            scanlist,
        };
        match mode.as_str() {
            "programmed" => StartupChoice::Programmed { home },
            "last_valid" => StartupChoice::LastValid { fallback: home },
            _ => return Err(invalid("invalid stored startup choice")),
        }
    };
    let scan_rows = rows(
        c,
        "SELECT id,name,position FROM scanlists WHERE revision_id=? ORDER BY position,id",
        id,
        |r| {
            Ok(Scanlist {
                id: r.get(0)?,
                name: r.get(1)?,
                order: r.get(2)?,
                talkgroups: Vec::new(),
            })
        },
    )?;
    let mut scanlists = Vec::new();
    for mut s in scan_rows {
        s.talkgroups = c
            .prepare("SELECT talkgroup_id FROM scan_members WHERE revision_id=? AND scanlist_id=? ORDER BY position")?
            .query_map(params![id, s.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        scanlists.push(s);
    }
    let frequencies = rows(
        c,
        "SELECT id,name,position,dwell_hint,source FROM frequency_lists WHERE revision_id=? ORDER BY position,id",
        id,
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, u32>(3)?,
                r.get::<_, String>(4)?,
            ))
        },
    )?;
    Ok(StationDocument {
        schema_version: DOCUMENT_VERSION,
        subscriber: Subscriber {
            issi,
            subscriber_class,
            registration: parse(registration)?,
        },
        legacy_seeds: parse(seeds)?,
        codeplug: Codeplug {
            id: codeplug_id,
            home_network,
            networks,
            folders: rows(
                c,
                "SELECT id,name,position FROM folders WHERE revision_id=? ORDER BY position,id",
                id,
                |r| {
                    Ok(Folder {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                    })
                },
            )?,
            talkgroups: rows(
                c,
                "SELECT id,name,position,gssi,folder_id,class_hint FROM talkgroups WHERE revision_id=? ORDER BY position,id",
                id,
                |r| {
                    Ok(Talkgroup {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                        gssi: r.get(3)?,
                        folder: r.get(4)?,
                        class_of_usage_hint: r.get(5)?,
                    })
                },
            )?,
            frequency_lists: frequencies
                .into_iter()
                .map(|(id, name, order, dwell_ms_hint, source)| {
                    Ok(FrequencyList {
                        id,
                        name,
                        order,
                        dwell_ms_hint,
                        source: parse(source)?,
                    })
                })
                .collect::<Result<_>>()?,
            acquisition: rows(
                c,
                "SELECT list_id FROM acquisition WHERE revision_id=? ORDER BY position",
                id,
                |r| r.get(0),
            )?,
            scanlists,
            startup: Startup {
                choice,
                attach_talkgroups: rows(
                    c,
                    "SELECT talkgroup_id FROM startup_groups WHERE revision_id=? ORDER BY position",
                    id,
                    |r| r.get(0),
                )?,
                raw_attach_groups: rows(c, "SELECT gssi FROM startup_raw WHERE revision_id=? ORDER BY position", id, |r| {
                    r.get(0)
                })?,
                enabled_scanlists: rows(
                    c,
                    "SELECT scanlist_id FROM startup_scanlists WHERE revision_id=? ORDER BY position",
                    id,
                    |r| r.get(0),
                )?,
            },
            gateways: rows(
                c,
                "SELECT id,name,position,issi,prefix FROM gateways WHERE revision_id=? ORDER BY position,id",
                id,
                |r| {
                    Ok(Gateway {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                        gateway_issi: r.get(3)?,
                        prefix: r.get(4)?,
                    })
                },
            )?,
            features: parse(features)?,
            legacy: LegacyHints {
                carrier_hints: rows(
                    c,
                    "SELECT programming FROM carrier_hints WHERE revision_id=? ORDER BY id",
                    id,
                    |r| r.get::<_, String>(0),
                )?
                .into_iter()
                .map(parse)
                .collect::<Result<_>>()?,
            },
        },
    })
}

fn read_legacy_contacts(c: &Connection, id: &str) -> Result<Vec<Contact>> {
    let contacts = rows(
        c,
        "SELECT id,name,callsign,issi,gateway_id,number FROM contacts WHERE revision_id=? ORDER BY id",
        id,
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<u32>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            ))
        },
    )?;
    contacts
        .into_iter()
        .map(|(id, name, callsign, issi, gateway, number)| {
            Ok(Contact {
                id,
                name,
                callsign,
                target: match (issi, gateway, number) {
                    (Some(issi), None, None) => ContactTarget::Issi { issi },
                    (None, Some(gateway), Some(number)) => ContactTarget::External { gateway, number },
                    _ => return Err(invalid("invalid saved legacy contact target")),
                },
            })
        })
        .collect()
}

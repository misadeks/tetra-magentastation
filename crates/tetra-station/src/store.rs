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
    compiler::{CompiledStation, EffectiveStation, TargetProfile, compile},
    invalid,
    model::*,
};

const SCHEMA_VERSION: i64 = 2;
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
    pub engine_fingerprint: String,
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

fn restricted_file(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    Ok(options.open(path)?)
}

fn sync_parent(path: &Path) -> Result<()> {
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

fn json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
fn parse<T: serde::de::DeserializeOwned>(value: String) -> Result<T> {
    Ok(serde_json::from_str(&value)?)
}

impl Store {
    /// Explicit offline v1 migration. A protected SQLite backup precedes the transaction.
    /// Host device settings remain archival migration evidence, never runtime authority.
    pub fn migrate_v1(database: &Path, binding_path: &Path, target: &TargetProfile) -> Result<StoreMigration> {
        let binding = read_binding(binding_path)?;
        if binding.state != BindingState::Ready {
            return Err(Error::ProvisioningPending);
        }
        let mut c = connection(database)?;
        verify_version(&c, &binding, 1)?;
        configure(&c)?;
        let mut backup_name = database.as_os_str().to_os_string();
        backup_name.push(format!(".schema1-{}.backup", Uuid::new_v4()));
        let backup = PathBuf::from(backup_name);
        restricted_file(&backup)?.sync_all()?;
        let mut destination = connection(&backup)?;
        {
            let job = rusqlite::backup::Backup::new(&c, &mut destination)?;
            job.run_to_completion(64, Duration::from_millis(5), None)?;
        }
        verify_version(&destination, &binding, 1)?;
        drop(destination);
        OpenOptions::new().read(true).write(true).open(&backup)?.sync_all()?;
        sync_parent(&backup)?;
        let ids = c
            .prepare("SELECT id FROM revisions ORDER BY ordinal")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut snapshots = Vec::new();
        let mut legacy_devices = Vec::new();
        for id in ids {
            let document = read_document(&c, &id)?;
            let compiled = compile(&document, target)?;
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
            crate::compiler::validate_device(&device, target)?;
            legacy_devices.push(LegacyDeviceRevision {
                revision: RevisionToken {
                    store_id: binding.store_id.clone(),
                    recovery_epoch: binding.recovery_epoch.clone(),
                    revision_id: id.clone(),
                },
                device,
            });
            snapshots.push((id, compiled));
        }
        // SQLite's documented table rebuild requires FKs off outside the transaction; verify before re-enabling.
        c.pragma_update(None, "foreign_keys", false)?;
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(include_str!("migration_v2.sql"))?;
        for (id, compiled) in snapshots {
            tx.execute(
                "UPDATE revisions SET engine_fingerprint=?,compiled=? WHERE id=?",
                params![compiled.engine_fingerprint, json(&compiled)?, id],
            )?;
            tx.execute(
                "UPDATE applies SET engine_fingerprint=? WHERE revision_id=?",
                params![compiled.engine_fingerprint, id],
            )?;
        }
        let violations: i64 = tx.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0))?;
        if violations != 0 {
            return Err(invalid("v2 migration foreign-key validation failed"));
        }
        tx.commit()?;
        c.pragma_update(None, "foreign_keys", true)?;
        verify(&c, &binding)?;
        Ok(StoreMigration {backup,legacy_devices,warnings:vec![
            "schema1 migrated to schema2 preserving immutable revision identities/heads and all shared data; engine readiness requires fresh effective-host initialization".into(),
            "legacy global duplex copied to each network; archived legacy_host_devices is migration evidence only; explicitly configure host TOML hardware".into(),
        ]})
    }

    pub fn legacy_devices(&self) -> Result<Vec<LegacyDeviceRevision>> {
        let records = self
            .connection
            .prepare("SELECT revision_id,programming FROM legacy_host_devices ORDER BY revision_id")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        records
            .into_iter()
            .map(|(id, device)| {
                Ok(LegacyDeviceRevision {
                    revision: self.token(id),
                    device: parse(device)?,
                })
            })
            .collect()
    }

    /// Explicit provisioning only. On interruption the pending binding must be finalized explicitly.
    pub fn initialize(database: &Path, binding_path: &Path, document: &StationDocument, target: &TargetProfile) -> Result<Self> {
        if database.exists() || binding_path.exists() {
            return Err(Error::BindingMismatch);
        }
        let compiled = compile(document, target)?;
        let binding = StoreBinding {
            store_id: Uuid::new_v4().to_string(),
            recovery_epoch: Uuid::new_v4().to_string(),
            state: BindingState::Pending,
        };
        write_binding(binding_path, &binding, true)?;
        Self::complete_initialization(database, binding_path, binding, document, &compiled)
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
        let compiled = compile(document, target)?;
        Self::complete_initialization(database, binding_path, binding, document, &compiled)
    }

    fn complete_initialization(
        database: &Path,
        binding_path: &Path,
        mut binding: StoreBinding,
        document: &StationDocument,
        compiled: &CompiledStation,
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
        insert_revision(&tx, &id, None, document, compiled)?;
        tx.execute("INSERT INTO station_head VALUES(1,?,?,NULL)", params![id, id])?;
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
        let (text, fingerprint): (String, String) = self
            .connection
            .query_row(
                "SELECT compiled,engine_fingerprint FROM revisions WHERE id=?",
                [&token.revision_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        let stored: CompiledStation = parse(text)?;
        let fresh = compile(&self.read_revision(token)?, &stored.target)?;
        if fresh.engine_fingerprint != stored.engine_fingerprint
            || fingerprint != stored.engine_fingerprint
            || fresh.compiler_version != stored.compiler_version
        {
            return Err(invalid(
                "revision compiler semantics changed or snapshot does not match relational programming; explicitly revalidate and save",
            ));
        }
        Ok(fresh)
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
        let compiled = compile(document, target)?;
        let payload_digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&(expected, document, target))?));
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((digest, id)) = tx
            .query_row(
                "SELECT payload_digest,revision_id FROM commits WHERE submission_key=?",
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
        insert_revision(&tx, &id, Some(&expected.revision_id), document, &compiled)?;
        if tx.execute(
            "UPDATE station_head SET saved=? WHERE singleton=1 AND saved=?",
            params![id, expected.revision_id],
        )? != 1
        {
            return Err(Error::Conflict);
        }
        tx.execute(
            "INSERT INTO commits VALUES(?,?,?,?)",
            params![submission_key, payload_digest, expected.revision_id, id],
        )?;
        tx.commit()?;
        Ok(self.token(id))
    }

    /// Call only after host authorization and live disruptive-operation admission.
    pub fn select_apply(&mut self, target: &RevisionToken, operation_id: &str) -> Result<ApplySelection> {
        let compiled = self.compiled_revision(target)?;
        self.select_apply_fingerprint(target, operation_id, &compiled.engine_fingerprint)
    }

    /// Host-only admission of a fully materialized device/startup snapshot.
    pub fn select_apply_effective(
        &mut self,
        target: &RevisionToken,
        operation_id: &str,
        effective: &EffectiveStation,
    ) -> Result<ApplySelection> {
        let compiled = self.compiled_revision(target)?;
        if compiled.engine_fingerprint != effective.programming_fingerprint
            || effective.engine_fingerprint.len() != 64
            || !effective.engine_fingerprint.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err(invalid("effective activation does not match the selected programming revision"));
        }
        self.select_apply_fingerprint(target, operation_id, &effective.engine_fingerprint)
    }

    fn select_apply_fingerprint(&mut self, target: &RevisionToken, operation_id: &str, fingerprint: &str) -> Result<ApplySelection> {
        self.check_token(target)?;
        check_key(operation_id)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some((id, digest)) = tx
            .query_row(
                "SELECT revision_id,engine_fingerprint FROM applies WHERE operation_id=?",
                [operation_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        {
            if id != target.revision_id || digest != fingerprint {
                return Err(Error::Conflict);
            }
            return Ok(ApplySelection {
                operation_id: operation_id.into(),
                revision: target.clone(),
                engine_fingerprint: digest,
            });
        }
        let unresolved: i64 = tx.query_row("SELECT count(*) FROM applies WHERE initialized=0", [], |r| r.get(0))?;
        if unresolved != 0 {
            return Err(Error::Conflict);
        }
        tx.execute("DELETE FROM applies WHERE initialized=1", [])?;
        tx.execute(
            "INSERT INTO applies(operation_id,revision_id,engine_fingerprint) VALUES(?,?,?)",
            params![operation_id, target.revision_id, fingerprint],
        )?;
        tx.execute("UPDATE station_head SET boot_selected=? WHERE singleton=1", [&target.revision_id])?;
        tx.commit()?;
        Ok(ApplySelection {
            operation_id: operation_id.into(),
            revision: target.clone(),
            engine_fingerprint: fingerprint.into(),
        })
    }

    pub fn applying(&self) -> Result<Option<ApplySelection>> {
        let row: Option<(String, String, String)> = self
            .connection
            .query_row(
                "SELECT operation_id,revision_id,engine_fingerprint FROM applies WHERE initialized=0",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.map(|(operation_id, id, engine_fingerprint)| ApplySelection {
            operation_id,
            revision: self.token(id),
            engine_fingerprint,
        }))
    }

    /// Explicit maintenance selection for the next start; never starts an engine or fakes readiness.
    pub fn select_startup(&mut self, target: &RevisionToken) -> Result<()> {
        self.check_token(target)?;
        self.compiled_revision(target)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let unresolved: i64 = tx.query_row("SELECT count(*) FROM applies WHERE initialized=0", [], |r| r.get(0))?;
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
            "UPDATE applies SET initialized=1 WHERE operation_id=? AND revision_id=? AND engine_fingerprint=?",
            params![selection.operation_id, selection.revision.revision_id, selection.engine_fingerprint],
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
            "DELETE FROM applies WHERE operation_id=? AND revision_id=? AND initialized=0",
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

    fn restore_inner(database: &Path, binding_path: &Path, backup: &Path, resume: bool) -> Result<Self> {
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
        drop(source);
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
    tx.execute("UPDATE messages SET version=version+1 WHERE id IN (SELECT message_id FROM outbox
        WHERE state IN ('queued','dispatching','admitted') OR (state='local_result' AND
            (SELECT json_extract(evidence,'$.local_result') FROM attempts WHERE message_id=outbox.message_id ORDER BY rowid DESC LIMIT 1) IN ('delayed','unknown')))",[])?;
    tx.execute(
        "UPDATE outbox SET state='unknown' WHERE state IN ('queued','dispatching','admitted')
        OR (state='local_result' AND (SELECT json_extract(evidence,'$.local_result')
            FROM attempts WHERE message_id=outbox.message_id ORDER BY rowid DESC LIMIT 1) IN ('delayed','unknown'))",
        [],
    )?;
    tx.execute(
        "UPDATE attempts SET state='unknown' WHERE state IN ('dispatching','admitted')
        OR (state='local_result' AND json_extract(evidence,'$.local_result') IN ('delayed','unknown'))",
        [],
    )?;
    tx.execute("DELETE FROM applies", [])?;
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
                      UNION SELECT last_good FROM station_head WHERE last_good IS NOT NULL UNION SELECT revision_id FROM applies)
        AND (? IS NULL OR id<>?)",
        params![live_pin, live_pin],
    )?;
    Ok(())
}

fn insert_revision(tx: &Transaction<'_>, id: &str, parent: Option<&str>, d: &StationDocument, compiled: &CompiledStation) -> Result<()> {
    let c = &d.codeplug;
    tx.execute(
        "INSERT INTO revisions VALUES(?,(SELECT COALESCE(MAX(ordinal),0)+1 FROM revisions),?,2,?,?,?,?)",
        params![id, parent, c.id, c.home_network, compiled.engine_fingerprint, json(compiled)?],
    )?;
    tx.execute(
        "INSERT INTO subscriber VALUES(?,?,?,?)",
        params![
            id,
            d.subscriber.issi,
            d.subscriber.subscriber_class,
            json(&d.subscriber.registration)?
        ],
    )?;
    tx.execute(
        "INSERT INTO revision_settings VALUES(?,?,?)",
        params![id, json(&d.legacy_seeds)?, json(&c.features)?],
    )?;
    for n in &c.networks {
        tx.execute(
            "INSERT INTO networks VALUES(?,?,?,?,?,?,?)",
            params![id, n.id, n.name, n.order, n.mcc, n.mnc, n.priority_hint],
        )?;
        for (index, hz) in &n.duplex {
            tx.execute("INSERT INTO network_duplex VALUES(?,?,?,?)", params![id, n.id, index, hz])?;
        }
    }
    for f in &c.folders {
        tx.execute("INSERT INTO folders VALUES(?,?,?,?)", params![id, f.id, f.name, f.order])?;
    }
    for g in &c.talkgroups {
        tx.execute(
            "INSERT INTO talkgroups VALUES(?,?,?,?,?,?,?)",
            params![id, g.id, g.name, g.order, g.gssi, g.folder, g.class_of_usage_hint],
        )?;
    }
    for f in &c.frequency_lists {
        tx.execute(
            "INSERT INTO frequency_lists VALUES(?,?,?,?,?,?)",
            params![id, f.id, f.name, f.order, f.dwell_ms_hint, json(&f.source)?],
        )?;
    }
    for (i, f) in c.acquisition.iter().enumerate() {
        tx.execute("INSERT INTO acquisition VALUES(?,?,?)", params![id, i as i64, f])?;
    }
    for s in &c.scanlists {
        tx.execute("INSERT INTO scanlists VALUES(?,?,?,?)", params![id, s.id, s.name, s.order])?;
        for (i, g) in s.talkgroups.iter().enumerate() {
            tx.execute("INSERT INTO scan_members VALUES(?,?,?,?)", params![id, s.id, i as i64, g])?;
        }
    }
    for (i, g) in c.startup.attach_talkgroups.iter().enumerate() {
        tx.execute("INSERT INTO startup_groups VALUES(?,?,?)", params![id, i as i64, g])?;
    }
    for (i, g) in c.startup.raw_attach_groups.iter().enumerate() {
        tx.execute("INSERT INTO startup_raw VALUES(?,?,?)", params![id, i as i64, g])?;
    }
    for (i, s) in c.startup.enabled_scanlists.iter().enumerate() {
        tx.execute("INSERT INTO startup_scanlists VALUES(?,?,?)", params![id, i as i64, s])?;
    }
    for g in &c.gateways {
        tx.execute(
            "INSERT INTO gateways VALUES(?,?,?,?,?,?)",
            params![id, g.id, g.name, g.order, g.gateway_issi, g.prefix],
        )?;
    }
    for c in &c.contacts {
        let (issi, gateway, number) = match &c.target {
            ContactTarget::Issi { issi } => (Some(*issi), None, None),
            ContactTarget::External { gateway, number } => (None, Some(gateway), Some(number)),
        };
        tx.execute(
            "INSERT INTO contacts VALUES(?,?,?,?,?,?,?,?)",
            params![id, c.id, c.name, c.order, c.callsign, issi, gateway, number],
        )?;
    }
    let (mode, home) = match &c.startup.choice {
        StartupChoice::Programmed { home } => ("programmed", home),
        StartupChoice::LastValid { fallback } => ("last_valid", fallback),
    };
    tx.execute(
        "INSERT INTO startup_home VALUES(?,?,?,?,?)",
        params![id, mode, home.talkgroup, home.folder, home.scanlist],
    )?;
    for h in &c.legacy.carrier_hints {
        tx.execute("INSERT INTO carrier_hints VALUES(?,?,?)", params![id, h.id, json(h)?])?;
    }
    Ok(())
}

fn rows<T>(c: &Connection, sql: &str, id: &str, map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    Ok(c.prepare(sql)?.query_map([id], map)?.collect::<rusqlite::Result<_>>()?)
}

fn read_document(c: &Connection, id: &str) -> Result<StationDocument> {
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
    let contacts = rows(
        c,
        "SELECT id,name,position,callsign,issi,gateway_id,number FROM contacts WHERE revision_id=? ORDER BY position,id",
        id,
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<u32>>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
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
            contacts: contacts
                .into_iter()
                .map(|(id, name, order, callsign, issi, gateway, number)| {
                    Ok(Contact {
                        id,
                        name,
                        order,
                        callsign,
                        target: match (issi, gateway, number) {
                            (Some(issi), None, None) => ContactTarget::Issi { issi },
                            (None, Some(gateway), Some(number)) => ContactTarget::External { gateway, number },
                            _ => return Err(invalid("invalid stored contact target")),
                        },
                    })
                })
                .collect::<Result<_>>()?,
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

//! Durable shared data is independent of configuration revisions.
//! Mutations use the same bounded single writer as programming, never the RF thread.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{Error, Result, StationDocument, Store, invalid, store::check_key};

const MAX_PAGE: u16 = 200;
const MAX_MESSAGES: i64 = 10_000;
const MAX_MESSAGE_BYTES: i64 = 64 * 1024 * 1024;
const MAX_CALLS: i64 = 10_000;
const MAX_JOURNAL: i64 = 20_000;
const MAX_ATTEMPTS: i64 = 16;
const MAX_RECORDING_GAPS: i64 = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockQuality {
    Unknown,
    Estimated,
    Synchronized,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventTime {
    pub boot_id: String,
    pub monotonic_ms: u64,
    pub utc_ms: Option<i64>,
    pub clock_quality: ClockQuality,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Incoming,
    Outgoing,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageKind {
    #[default]
    Unspecified,
    Unitdata,
    Status,
    SdsTl,
    /// Received report evidence without an unambiguous durable-attempt association.
    UnmatchedTlsdsReport,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MessageBody {
    #[serde(default)]
    pub kind: MessageKind,
    pub peer: Option<u32>,
    pub destination: Option<u32>,
    pub group: bool,
    pub mcc: Option<u16>,
    pub mnc: Option<u16>,
    pub pid: Option<u8>,
    #[serde(default)]
    pub sds_reference: Option<u8>,
    #[serde(default)]
    pub report_status: Option<u8>,
    pub payload: Vec<u8>,
    pub bit_length: u32,
    pub observed: EventTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutboxState {
    Queued,
    Dispatching,
    Admitted,
    LocalResult,
    RemoteReport,
    Unknown,
    Cancelled,
    AdmissionRejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxStatus {
    pub state: OutboxState,
    pub updated: EventTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageRecord {
    pub id: String,
    pub sequence: i64,
    pub version: u64,
    pub direction: Direction,
    pub body: Option<MessageBody>,
    pub is_read: bool,
    pub deleted: bool,
    pub outbox: Option<OutboxStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubmissionKey {
    pub epoch: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalTransferResult {
    Success,
    Failure,
    Delayed,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteReport {
    Delivered,
    Read,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptEvidence {
    pub observed: EventTime,
    pub engine_generation: String,
    pub local_handle: Option<u64>,
    pub local_admission: Option<bool>,
    pub admission_reason: Option<String>,
    pub uncertainty_reason: Option<String>,
    pub remote_reference: Option<u8>,
    pub local_result: Option<LocalTransferResult>,
    pub remote_report: Option<RemoteReport>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub id: String,
    pub message_id: String,
    pub state: OutboxState,
    pub evidence: AttemptEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallKind {
    Group,
    Private,
    External,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallBody {
    pub direction: Direction,
    pub kind: CallKind,
    pub peer: Option<u32>,
    pub group: Option<u32>,
    pub started: EventTime,
    pub connected: Option<EventTime>,
    pub ended: Option<EventTime>,
    pub end_reason: Option<String>,
    pub interrupted: bool,
    /// Correlation evidence only, never a resumable protocol call.
    pub live_call_id: Option<u16>,
    pub engine_generation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallRecord {
    pub id: String,
    pub sequence: i64,
    pub version: u64,
    pub body: Option<CallBody>,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionMode {
    Automatic,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct OperatorState {
    pub selected_talkgroup: Option<String>,
    pub selected_contact: Option<String>,
    pub selected_folder: Option<String>,
    pub enabled_scanlists: Vec<String>,
    pub manual_talkgroups: Vec<String>,
    pub selection_mode: SelectionMode,
}

impl Default for OperatorState {
    fn default() -> Self {
        Self {
            selected_talkgroup: None,
            selected_contact: None,
            selected_folder: None,
            enabled_scanlists: Vec::new(),
            manual_talkgroups: Vec::new(),
            selection_mode: SelectionMode::Automatic,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperatorRecord {
    pub version: u64,
    pub state: OperatorState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Entity {
    Message,
    Call,
    Operator,
    Gap,
    Contact,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeCursor {
    pub store_id: String,
    pub recovery_epoch: String,
    pub sequence: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Change {
    pub sequence: i64,
    pub entity: Entity,
    pub id: String,
    pub version: u64,
    pub deleted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Changes {
    pub entries: Vec<Change>,
    pub next: ChangeCursor,
    pub has_more: bool,
    pub lower_cursor: ChangeCursor,
    pub head_cursor: ChangeCursor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageKey {
    pub sequence: i64,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageBoundary {
    pub store_id: String,
    pub recovery_epoch: String,
    pub entity: Entity,
    pub max_sequence: i64,
    pub journal_high_water: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageRequest {
    pub boundary: Option<PageBoundary>,
    pub after: Option<PageKey>,
    pub limit: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page<T> {
    pub records: Vec<T>,
    pub boundary: PageBoundary,
    pub next: Option<PageKey>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncStatus {
    pub head: ChangeCursor,
    pub lower: ChangeCursor,
    pub submission_epoch: String,
    pub operator_version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingGap {
    pub started: EventTime,
    pub ended: Option<EventTime>,
    pub known_dropped: Option<u64>,
    pub unknown_tail: bool,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetentionPolicy {
    /// Retention is explicit; unread and unresolved records are never chosen automatically.
    pub keep_read_messages: u32,
    pub keep_ended_calls: u32,
    pub journal_entries: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RetentionOutcome {
    pub messages_tombstoned: u32,
    pub calls_tombstoned: u32,
    pub tombstones_pruned: u32,
    pub expired_cursors_before: i64,
}

fn encode<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
fn decode<T: serde::de::DeserializeOwned>(value: &str) -> Result<T> {
    Ok(serde_json::from_str(value)?)
}
fn sql_version(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<u64> {
    let value: i64 = row.get(index)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}
fn sql_integer(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| invalid("record version exceeds SQLite integer range"))
}
fn state_name(value: &OutboxState) -> &'static str {
    match value {
        OutboxState::Queued => "queued",
        OutboxState::Dispatching => "dispatching",
        OutboxState::Admitted => "admitted",
        OutboxState::LocalResult => "local_result",
        OutboxState::RemoteReport => "remote_report",
        OutboxState::Unknown => "unknown",
        OutboxState::Cancelled => "cancelled",
        OutboxState::AdmissionRejected => "admission_rejected",
    }
}
fn state_from(value: &str) -> Result<OutboxState> {
    match value {
        "queued" => Ok(OutboxState::Queued),
        "dispatching" => Ok(OutboxState::Dispatching),
        "admitted" => Ok(OutboxState::Admitted),
        "local_result" => Ok(OutboxState::LocalResult),
        "remote_report" => Ok(OutboxState::RemoteReport),
        "unknown" => Ok(OutboxState::Unknown),
        "cancelled" => Ok(OutboxState::Cancelled),
        "admission_rejected" => Ok(OutboxState::AdmissionRejected),
        _ => Err(invalid("invalid stored outbox state")),
    }
}
fn validate_time(time: &EventTime) -> Result<()> {
    check_key(&time.boot_id)?;
    if matches!(time.clock_quality, ClockQuality::Unknown) != time.utc_ms.is_none() {
        return Err(invalid(
            "unknown clock requires no UTC; estimated/synchronized clocks require UTC evidence",
        ));
    }
    Ok(())
}
fn validate_message(body: &MessageBody) -> Result<()> {
    validate_time(&body.observed)?;
    if body.sds_reference.is_some() && !matches!(body.kind, MessageKind::SdsTl | MessageKind::UnmatchedTlsdsReport)
        || body.report_status.is_some() && body.kind != MessageKind::UnmatchedTlsdsReport
    {
        return Err(invalid(
            "SDS reference/report metadata requires the corresponding typed message kind",
        ));
    }
    if body.bit_length > 2047
        || body.payload.len() != body.bit_length.div_ceil(8) as usize
        || body.peer.is_some_and(|v| v > 0xff_ffff)
        || body.destination.is_some_and(|v| v > 0xff_ffff)
        || body.mcc.is_some_and(|v| v > 1023)
        || body.mnc.is_some_and(|v| v > 16383)
    {
        return Err(invalid("message exceeds SDS bit/address bounds or exact byte/bit shape"));
    }
    if !body.bit_length.is_multiple_of(8)
        && body
            .payload
            .last()
            .is_some_and(|byte| byte & ((1u8 << (8 - body.bit_length % 8)) - 1) != 0)
    {
        return Err(invalid("unused SDS payload tail bits must be zero"));
    }
    Ok(())
}
fn validate_call(body: &CallBody) -> Result<()> {
    validate_time(&body.started)?;
    if let Some(connected) = &body.connected {
        validate_time(connected)?;
        if connected.boot_id != body.started.boot_id || connected.monotonic_ms < body.started.monotonic_ms {
            return Err(invalid("call connection time must follow setup in the same monotonic boot domain"));
        }
    }
    if let Some(ended) = &body.ended {
        validate_time(ended)?;
        if ended.boot_id == body.started.boot_id && ended.monotonic_ms < body.started.monotonic_ms
            || ended.boot_id != body.started.boot_id && !body.interrupted
            || body
                .connected
                .as_ref()
                .is_some_and(|c| c.boot_id == ended.boot_id && c.monotonic_ms > ended.monotonic_ms)
        {
            return Err(invalid(
                "call end timing is inconsistent; cross-boot closure must be interrupted/unknown",
            ));
        }
    }
    if body.peer.is_some_and(|v| v > 0xff_ffff)
        || body.group.is_some_and(|v| v > 0xff_ffff)
        || body.end_reason.as_ref().is_some_and(|v| v.len() > 512)
    {
        return Err(invalid("call address/reason exceeds bounds"));
    }
    if let Some(generation) = &body.engine_generation {
        check_key(generation)?;
    }
    Ok(())
}

pub(crate) fn journal_head(c: &Connection) -> Result<i64> {
    Ok(c.query_row(
        "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='journal'),0)",
        [],
        |r| r.get(0),
    )?)
}

pub(crate) fn journal(c: &Connection, entity: &str, id: &str, version: u64, deleted: bool) -> Result<()> {
    c.execute(
        "INSERT INTO journal(entity,id,version,mutation) VALUES(?,?,?,?)",
        params![entity, id, sql_integer(version)?, if deleted { "delete" } else { "upsert" }],
    )?;
    let head = journal_head(c)?;
    if head > MAX_JOURNAL {
        let floor = head - MAX_JOURNAL;
        c.execute("DELETE FROM journal WHERE sequence<=?", [floor])?;
        c.execute("UPDATE identity SET journal_floor=MAX(journal_floor,?) WHERE singleton=1", [floor])?;
    }
    Ok(())
}

fn bump_message(c: &Connection, id: &str) -> Result<()> {
    if c.execute("UPDATE messages SET version=version+1 WHERE id=? AND deleted=0", [id])? != 1 {
        return Err(Error::NotFound);
    }
    let version = c.query_row("SELECT version FROM messages WHERE id=?", [id], |r| sql_version(r, 0))?;
    journal(c, "message", id, version, false)
}

fn check_message_quota(c: &Connection, bytes: usize) -> Result<()> {
    let (count, used): (i64, i64) = c.query_row("SELECT count(*),COALESCE(SUM(length(body)),0) FROM messages", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    if count >= MAX_MESSAGES || used + bytes as i64 > MAX_MESSAGE_BYTES {
        return Err(Error::Quota("messages; explicit retention/receipt expiry required"));
    }
    Ok(())
}

impl Store {
    pub fn append_incoming(&mut self, body: &MessageBody) -> Result<MessageRecord> {
        validate_message(body)?;
        let body = encode(body)?;
        let id = Uuid::new_v4().to_string();
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_message_quota(&tx, body.len())?;
        tx.execute(
            "INSERT INTO messages(id,version,direction,body,is_read) VALUES(?,1,'incoming',?,0)",
            params![id, body],
        )?;
        journal(&tx, "message", &id, 1, false)?;
        tx.commit()?;
        self.message(&id)
    }

    /// Transactional local acceptance, NOT transmission. Old submission epochs fail closed.
    pub fn submit_outgoing(&mut self, key: &SubmissionKey, body: &MessageBody) -> Result<MessageRecord> {
        check_key(&key.key)?;
        validate_message(body)?;
        if body.kind == MessageKind::UnmatchedTlsdsReport {
            return Err(invalid(
                "unmatched TLSDS reports are incoming observation evidence, not outgoing submissions",
            ));
        }
        let payload_identity = (
            body.peer,
            body.destination,
            body.group,
            body.mcc,
            body.mnc,
            body.pid,
            &body.payload,
            body.bit_length,
        );
        // Keep pre-kind unspecified receipts retryable without aliasing newly typed submissions.
        let identity_bytes = if body.kind == MessageKind::Unspecified && body.sds_reference.is_none() && body.report_status.is_none() {
            serde_json::to_vec(&payload_identity)?
        } else {
            serde_json::to_vec(&(payload_identity, body.kind, body.sds_reference, body.report_status))?
        };
        let payload_digest = format!("{:x}", Sha256::digest(identity_bytes));
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let epoch: String = tx.query_row("SELECT submission_epoch FROM identity WHERE singleton=1", [], |r| r.get(0))?;
        if epoch != key.epoch {
            return Err(Error::ResyncRequired);
        }
        let prior: Option<(String, String)> = tx
            .query_row(
                "SELECT message_id,payload_digest FROM outbox WHERE submission_epoch=? AND submission_key=?",
                params![key.epoch, key.key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, digest)) = prior {
            if digest != payload_digest {
                return Err(Error::Conflict);
            }
            drop(tx);
            return self.message(&id);
        }
        let body_text = encode(body)?;
        check_message_quota(&tx, body_text.len())?;
        let id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO messages(id,version,direction,body,is_read) VALUES(?,1,'outgoing',?,1)",
            params![id, body_text],
        )?;
        tx.execute(
            "INSERT INTO outbox VALUES(?,?,?,?,'queued',?)",
            params![id, key.epoch, key.key, payload_digest, encode(&body.observed)?],
        )?;
        journal(&tx, "message", &id, 1, false)?;
        tx.commit()?;
        self.message(&id)
    }

    pub fn message(&self, id: &str) -> Result<MessageRecord> {
        read_message(&self.connection, id)
    }

    pub fn mark_message_read(&mut self, id: &str, expected: u64, read: bool) -> Result<MessageRecord> {
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_message(&tx, id)?;
        if current.deleted {
            return Err(Error::NotFound);
        }
        if current.is_read == read {
            drop(tx);
            return Ok(current);
        }
        if current.version != expected {
            return Err(Error::Conflict);
        }
        tx.execute("UPDATE messages SET is_read=? WHERE id=?", params![read, id])?;
        bump_message(&tx, id)?;
        tx.commit()?;
        self.message(id)
    }

    pub fn delete_message(&mut self, id: &str, expected: u64) -> Result<MessageRecord> {
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_message(&tx, id)?;
        if current.deleted {
            drop(tx);
            return Ok(current);
        }
        if current.version != expected {
            return Err(Error::Conflict);
        }
        if current.outbox.as_ref().is_some_and(|o| {
            matches!(
                o.state,
                OutboxState::Queued | OutboxState::Dispatching | OutboxState::Admitted | OutboxState::Unknown
            )
        }) {
            return Err(Error::TooLate);
        }
        if current.outbox.as_ref().is_some_and(|o| o.state == OutboxState::LocalResult) && !local_result_resolved(&tx, id)? {
            return Err(Error::TooLate);
        }
        tombstone_message(&tx, id, current.version)?;
        tx.commit()?;
        self.message(id)
    }

    /// The queued->cancelled transition races atomically against dispatch custody acquisition.
    pub fn cancel_outgoing(&mut self, id: &str, observed: &EventTime) -> Result<MessageRecord> {
        validate_time(observed)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state: String = tx
            .query_row("SELECT state FROM outbox WHERE message_id=?", [id], |r| r.get(0))
            .optional()?
            .ok_or(Error::NotFound)?;
        if state == "cancelled" {
            drop(tx);
            return self.message(id);
        }
        if tx.execute(
            "UPDATE outbox SET state='cancelled',updated=? WHERE message_id=? AND state='queued'",
            params![encode(observed)?, id],
        )? != 1
        {
            return Err(Error::TooLate);
        }
        bump_message(&tx, id)?;
        tx.commit()?;
        self.message(id)
    }

    /// Settle invalid host-owned queued work without creating RF attempt evidence.
    /// The caller must report `reason`; only the terminal state/time is persisted here.
    pub fn reject_queued(&mut self, id: &str, reason: &str, observed: &EventTime) -> Result<MessageRecord> {
        validate_reason(reason)?;
        validate_time(observed)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let state: String = tx
            .query_row("SELECT state FROM outbox WHERE message_id=?", [id], |row| row.get(0))
            .optional()?
            .ok_or(Error::NotFound)?;
        if state == "admission_rejected" {
            drop(tx);
            return self.message(id);
        }
        if tx.execute(
            "UPDATE outbox SET state='admission_rejected',updated=? WHERE message_id=? AND state='queued'",
            params![encode(observed)?, id],
        )? != 1
        {
            return Err(Error::TooLate);
        }
        bump_message(&tx, id)?;
        tx.commit()?;
        self.message(id)
    }

    pub fn queued_outgoing(&self, limit: u16) -> Result<Vec<MessageRecord>> {
        check_limit(limit)?;
        let ids = self
            .connection
            .prepare(
                "SELECT o.message_id FROM outbox o JOIN messages m ON m.id=o.message_id WHERE o.state='queued' ORDER BY m.sequence LIMIT ?",
            )?
            .query_map([limit], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter().map(|id| self.message(id)).collect()
    }

    /// Persist before any radio handoff. This operation never retries unknown custody.
    pub fn begin_dispatch(&mut self, id: &str, observed: &EventTime, engine_generation: &str) -> Result<AttemptRecord> {
        validate_time(observed)?;
        check_key(engine_generation)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT count(*) FROM attempts WHERE message_id=?", [id], |r| r.get(0))?;
        if count >= MAX_ATTEMPTS {
            return Err(Error::Quota("message attempts"));
        }
        let evidence = AttemptEvidence {
            observed: observed.clone(),
            engine_generation: engine_generation.into(),
            local_handle: None,
            local_admission: None,
            admission_reason: None,
            uncertainty_reason: None,
            remote_reference: None,
            local_result: None,
            remote_report: None,
        };
        if tx.execute(
            "UPDATE outbox SET state='dispatching',updated=? WHERE message_id=? AND state='queued'",
            params![encode(observed)?, id],
        )? != 1
        {
            return Err(Error::TooLate);
        }
        let attempt_id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO attempts VALUES(?,?,'dispatching',?)",
            params![attempt_id, id, encode(&evidence)?],
        )?;
        bump_message(&tx, id)?;
        tx.commit()?;
        Ok(AttemptRecord {
            id: attempt_id,
            message_id: id.into(),
            state: OutboxState::Dispatching,
            evidence,
        })
    }

    pub fn attempts(&self, message_id: &str) -> Result<Vec<AttemptRecord>> {
        let rows = self
            .connection
            .prepare("SELECT id,state,evidence FROM attempts WHERE message_id=? ORDER BY rowid")?
            .query_map([message_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, state, evidence)| {
                Ok(AttemptRecord {
                    id,
                    message_id: message_id.into(),
                    state: state_from(&state)?,
                    evidence: decode(&evidence)?,
                })
            })
            .collect()
    }

    /// Correlation is generation+durable attempt+local handle, never the SDS 8-bit ref alone.
    pub fn record_admitted(
        &mut self,
        attempt_id: &str,
        engine_generation: &str,
        local_handle: u64,
        remote_reference: Option<u8>,
        observed: &EventTime,
    ) -> Result<AttemptRecord> {
        self.update_attempt(attempt_id,observed,|c,attempt| {
            if attempt.evidence.engine_generation!=engine_generation || attempt.state!=OutboxState::Dispatching { return Err(Error::Conflict); }
            if let Some(reference)=remote_reference {
                let reused:i64=c.query_row("SELECT count(*) FROM attempts WHERE id<>? AND json_extract(evidence,'$.engine_generation')=? AND json_extract(evidence,'$.remote_reference')=?",
                    params![attempt_id,engine_generation,reference],|r|r.get(0))?;
                if reused!=0 { return Err(invalid("SDS reference reused in engine generation; remote report correlation is ambiguous")); }
            }
            attempt.state=OutboxState::Admitted;
            attempt.evidence.local_admission=Some(true);
            attempt.evidence.local_handle=Some(local_handle);
            attempt.evidence.remote_reference=remote_reference;
            Ok(())
        })
    }

    /// Local command/admission rejection is not a bearer-transfer result.
    pub fn record_admission_rejected(
        &mut self,
        attempt_id: &str,
        engine_generation: &str,
        local_handle: u64,
        reason: &str,
        observed: &EventTime,
    ) -> Result<AttemptRecord> {
        validate_reason(reason)?;
        self.update_attempt(attempt_id, observed, |_, attempt| {
            if attempt.evidence.engine_generation != engine_generation || attempt.state != OutboxState::Dispatching {
                return Err(Error::Conflict);
            }
            attempt.state = OutboxState::AdmissionRejected;
            attempt.evidence.local_handle = Some(local_handle);
            attempt.evidence.local_admission = Some(false);
            attempt.evidence.admission_reason = Some(reason.into());
            Ok(())
        })
    }

    pub fn record_dispatch_unknown(&mut self, attempt_id: &str, reason: &str, observed: &EventTime) -> Result<AttemptRecord> {
        validate_reason(reason)?;
        self.update_attempt(attempt_id, observed, |_, attempt| {
            if !(matches!(
                attempt.state,
                OutboxState::Dispatching | OutboxState::Admitted | OutboxState::Unknown
            ) || (attempt.state == OutboxState::LocalResult
                && matches!(
                    attempt.evidence.local_result,
                    Some(LocalTransferResult::Unknown | LocalTransferResult::Delayed)
                )))
            {
                return Err(Error::Conflict);
            }
            attempt.state = OutboxState::Unknown;
            attempt.evidence.uncertainty_reason = Some(reason.into());
            Ok(())
        })
    }

    /// Only call from real handle-correlated local-transfer evidence, not queue admission.
    pub fn record_local_result(
        &mut self,
        attempt_id: &str,
        engine_generation: &str,
        local_handle: u64,
        result: LocalTransferResult,
        observed: &EventTime,
    ) -> Result<AttemptRecord> {
        self.update_attempt(attempt_id, observed, |_, attempt| {
            if attempt.evidence.engine_generation != engine_generation
                || attempt.evidence.local_handle != Some(local_handle)
                || !matches!(
                    attempt.state,
                    OutboxState::Admitted | OutboxState::LocalResult | OutboxState::RemoteReport
                )
            {
                return Err(Error::Conflict);
            }
            if let Some(previous) = &attempt.evidence.local_result
                && *previous != LocalTransferResult::Delayed
                && previous != &result
            {
                return Err(Error::Conflict);
            }
            attempt.evidence.local_result = Some(result);
            if attempt.evidence.remote_report.is_none() {
                attempt.state = OutboxState::LocalResult;
            }
            Ok(())
        })
    }

    /// Host must additionally establish unambiguous protocol context; unmatched reports stay unmatched.
    pub fn record_remote_report(
        &mut self,
        attempt_id: &str,
        engine_generation: &str,
        peer: u32,
        reference: u8,
        report: RemoteReport,
        observed: &EventTime,
    ) -> Result<AttemptRecord> {
        self.update_attempt(attempt_id, observed, |c, attempt| {
            if attempt.evidence.engine_generation != engine_generation
                || attempt.evidence.remote_reference != Some(reference)
                || matches!(
                    attempt.state,
                    OutboxState::Queued
                        | OutboxState::Dispatching
                        | OutboxState::Cancelled
                        | OutboxState::Unknown
                        | OutboxState::AdmissionRejected
                )
            {
                return Err(Error::Conflict);
            }
            let message = read_message(c, &attempt.message_id)?;
            let body = message.body.ok_or(Error::NotFound)?;
            if body.group || body.destination.or(body.peer) != Some(peer) {
                return Err(Error::Conflict);
            }
            if let Some(prior) = &attempt.evidence.remote_report
                && prior != &report
                && !(*prior == RemoteReport::Delivered && report == RemoteReport::Read)
            {
                return Err(Error::Conflict);
            }
            attempt.evidence.remote_report = Some(report);
            attempt.state = OutboxState::RemoteReport;
            Ok(())
        })
    }

    fn update_attempt(
        &mut self,
        id: &str,
        observed: &EventTime,
        change: impl FnOnce(&Connection, &mut AttemptRecord) -> Result<()>,
    ) -> Result<AttemptRecord> {
        validate_time(observed)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (message_id, state, evidence): (String, String, String) = tx
            .query_row("SELECT message_id,state,evidence FROM attempts WHERE id=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?
            .ok_or(Error::NotFound)?;
        let mut attempt = AttemptRecord {
            id: id.into(),
            message_id,
            state: state_from(&state)?,
            evidence: decode(&evidence)?,
        };
        change(&tx, &mut attempt)?;
        attempt.evidence.observed = observed.clone();
        tx.execute(
            "UPDATE attempts SET state=?,evidence=? WHERE id=?",
            params![state_name(&attempt.state), encode(&attempt.evidence)?, id],
        )?;
        tx.execute(
            "UPDATE outbox SET state=?,updated=? WHERE message_id=? AND state NOT IN ('queued','cancelled')
             AND ?=(SELECT id FROM attempts WHERE message_id=? ORDER BY rowid DESC LIMIT 1)",
            params![
                state_name(&attempt.state),
                encode(observed)?,
                attempt.message_id,
                id,
                attempt.message_id
            ],
        )?;
        bump_message(&tx, &attempt.message_id)?;
        tx.commit()?;
        Ok(attempt)
    }

    pub fn quarantine_inflight(&mut self, observed: &EventTime) -> Result<u64> {
        validate_time(observed)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = tx
            .prepare(
                "SELECT message_id FROM outbox WHERE state IN ('dispatching','admitted')
                OR (state='local_result' AND (SELECT json_extract(evidence,'$.local_result')
                    FROM attempts WHERE message_id=outbox.message_id ORDER BY rowid DESC LIMIT 1) IN ('delayed','unknown'))",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &ids {
            tx.execute(
                "UPDATE outbox SET state='unknown',updated=? WHERE message_id=?",
                params![encode(observed)?, id],
            )?;
            tx.execute(
                "UPDATE attempts SET state='unknown',evidence=json_set(evidence,'$.observed',json(?))
                WHERE message_id=? AND (state IN ('dispatching','admitted')
                    OR (state='local_result' AND json_extract(evidence,'$.local_result') IN ('delayed','unknown')))",
                params![encode(observed)?, id],
            )?;
            bump_message(&tx, id)?;
        }
        tx.commit()?;
        Ok(ids.len() as u64)
    }

    /// Explicit new custody after acknowledged duplicate-delivery risk, never an automatic retry.
    pub fn queue_retry(&mut self, id: &str, acknowledge_duplicate_risk: bool, observed: &EventTime) -> Result<MessageRecord> {
        validate_time(observed)?;
        if !acknowledge_duplicate_risk {
            return Err(invalid("retry requires explicit acknowledgement of duplicate-delivery risk"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_message(&tx, id)?;
        if current.deleted || current.body.is_none() {
            return Err(Error::NotFound);
        }
        let attempts: i64 = tx.query_row("SELECT count(*) FROM attempts WHERE message_id=?", [id], |r| r.get(0))?;
        if attempts >= MAX_ATTEMPTS {
            return Err(Error::Quota("message attempts"));
        }
        if tx.execute(
            "UPDATE outbox SET state='queued',updated=? WHERE message_id=? AND state IN ('unknown','local_result','remote_report','admission_rejected')",
            params![encode(observed)?, id],
        )? != 1
        {
            return Err(Error::TooLate);
        }
        bump_message(&tx, id)?;
        tx.commit()?;
        self.message(id)
    }

    pub fn append_call(&mut self, body: &CallBody) -> Result<CallRecord> {
        validate_call(body)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let count: i64 = tx.query_row("SELECT count(*) FROM calls", [], |r| r.get(0))?;
        if count >= MAX_CALLS {
            return Err(Error::Quota("call history; explicit retention required"));
        }
        let id = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO calls(id,version,body) VALUES(?,1,?)", params![id, encode(body)?])?;
        journal(&tx, "call", &id, 1, false)?;
        tx.commit()?;
        self.call(&id)
    }

    pub fn call(&self, id: &str) -> Result<CallRecord> {
        read_call(&self.connection, id)
    }

    pub fn update_call(&mut self, id: &str, expected: u64, body: &CallBody) -> Result<CallRecord> {
        validate_call(body)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_call(&tx, id)?;
        if current.deleted {
            return Err(Error::NotFound);
        }
        if current.version != expected {
            return Err(Error::Conflict);
        }
        if current
            .body
            .as_ref()
            .is_none_or(|old| old.started != body.started || old.direction != body.direction || old.ended.is_some())
        {
            return Err(invalid(
                "cannot replace call identity/start evidence or rewrite an ended observation",
            ));
        }
        tx.execute("UPDATE calls SET version=version+1,body=? WHERE id=?", params![encode(body)?, id])?;
        journal(&tx, "call", id, current.version + 1, false)?;
        tx.commit()?;
        self.call(id)
    }

    pub fn delete_call(&mut self, id: &str, expected: u64) -> Result<CallRecord> {
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_call(&tx, id)?;
        if current.deleted {
            drop(tx);
            return Ok(current);
        }

        if current.version != expected {
            return Err(Error::Conflict);
        }
        tx.execute("UPDATE calls SET version=version+1,deleted=1,body='null' WHERE id=?", [id])?;
        journal(&tx, "call", id, current.version + 1, true)?;
        tx.commit()?;
        self.call(id)
    }

    /// Close observations after engine/host loss; never fabricate clean protocol release.
    pub fn interrupt_open_calls(&mut self, observed: &EventTime) -> Result<u64> {
        validate_time(observed)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let rows = tx
            .prepare("SELECT id,version,body FROM calls WHERE deleted=0 AND json_extract(body,'$.ended') IS NULL")?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, sql_version(r, 1)?, r.get::<_, String>(2)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, version, body) in &rows {
            let mut body: CallBody = decode(body)?;
            body.ended = Some(observed.clone());
            body.interrupted = true;
            body.end_reason = Some("engine interrupted; protocol end unknown".into());
            validate_call(&body)?;
            tx.execute("UPDATE calls SET version=version+1,body=? WHERE id=?", params![encode(&body)?, id])?;
            journal(&tx, "call", id, version + 1, false)?;
        }
        tx.commit()?;
        Ok(rows.len() as u64)
    }

    pub fn operator_state(&self) -> Result<OperatorRecord> {
        operator_state(&self.connection)
    }

    pub fn update_operator(&mut self, expected: u64, state: &OperatorState, document: &StationDocument) -> Result<OperatorRecord> {
        self.validate_operator_state(state, document)?;
        let current = self.operator_state()?;
        if state.selected_contact != current.state.selected_contact
            && let Some(id) = &state.selected_contact
        {
            crate::address_book::validate_contact(&self.contact(id)?.contact, document)?;
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = operator_state(&tx)?;
        if current.version != expected {
            return Err(Error::Conflict);
        }
        let version = expected.checked_add(1).ok_or_else(|| invalid("operator version overflow"))?;
        tx.execute(
            "INSERT INTO operator_state VALUES(1,?,?) ON CONFLICT(singleton) DO UPDATE SET version=excluded.version,body=excluded.body",
            params![sql_integer(version)?, encode(state)?],
        )?;
        journal(&tx, "operator", "operator", version, false)?;
        tx.commit()?;
        Ok(OperatorRecord {
            version,
            state: state.clone(),
        })
    }

    /// Retains the latest 1024 immutable gaps; rotation emits version-2 journal tombstones.
    pub fn record_gap(&mut self, gap: &RecordingGap) -> Result<String> {
        validate_time(&gap.started)?;
        if let Some(end) = &gap.ended {
            validate_time(end)?;
        }
        if gap.reason.is_empty() || gap.reason.len() > 512 || !gap.unknown_tail && gap.known_dropped.is_none() {
            return Err(invalid(
                "recording gap requires bounded reason and known drop count or unknown-tail evidence",
            ));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = Uuid::new_v4().to_string();
        tx.execute("INSERT INTO recording_gaps(id,body) VALUES(?,?)", params![id, encode(gap)?])?;
        journal(&tx, "gap", &id, 1, false)?;
        let expired = tx
            .prepare("SELECT id FROM recording_gaps ORDER BY sequence DESC LIMIT -1 OFFSET ?")?
            .query_map([MAX_RECORDING_GAPS], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for expired_id in expired {
            tx.execute("DELETE FROM recording_gaps WHERE id=?", [&expired_id])?;
            journal(&tx, "gap", &expired_id, 2, true)?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn recording_gaps(&self, limit: u16) -> Result<Vec<(String, RecordingGap)>> {
        check_limit(limit)?;
        let rows = self
            .connection
            .prepare("SELECT id,body FROM recording_gaps ORDER BY sequence DESC LIMIT ?")?
            .query_map([limit], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter().map(|(id, body)| Ok((id, decode(&body)?))).collect()
    }
}

fn read_message(c: &Connection, id: &str) -> Result<MessageRecord> {
    let (sequence, version, direction, body, is_read, deleted): (i64, u64, String, String, bool, bool) = c
        .query_row(
            "SELECT sequence,version,direction,body,is_read,deleted FROM messages WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, sql_version(r, 1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    let outbox: Option<(String, String)> = c
        .query_row("SELECT state,updated FROM outbox WHERE message_id=?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(MessageRecord {
        id: id.into(),
        sequence,
        version,
        direction: match direction.as_str() {
            "incoming" => Direction::Incoming,
            "outgoing" => Direction::Outgoing,
            _ => return Err(invalid("invalid stored message direction")),
        },
        body: decode(&body)?,
        is_read,
        deleted,
        outbox: outbox
            .map(|(state, updated)| {
                Ok::<_, Error>(OutboxStatus {
                    state: state_from(&state)?,
                    updated: decode(&updated)?,
                })
            })
            .transpose()?,
    })
}
fn read_call(c: &Connection, id: &str) -> Result<CallRecord> {
    let (sequence, version, body, deleted): (i64, u64, String, bool) = c
        .query_row("SELECT sequence,version,body,deleted FROM calls WHERE id=?", [id], |r| {
            Ok((r.get(0)?, sql_version(r, 1)?, r.get(2)?, r.get(3)?))
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    Ok(CallRecord {
        id: id.into(),
        sequence,
        version,
        body: decode(&body)?,
        deleted,
    })
}
fn operator_state(c: &Connection) -> Result<OperatorRecord> {
    let row: Option<(u64, String)> = c
        .query_row("SELECT version,body FROM operator_state WHERE singleton=1", [], |r| {
            Ok((sql_version(r, 0)?, r.get(1)?))
        })
        .optional()?;
    match row {
        Some((version, body)) => Ok(OperatorRecord {
            version,
            state: decode(&body)?,
        }),
        None => Ok(OperatorRecord {
            version: 0,
            state: OperatorState::default(),
        }),
    }
}
pub fn validate_operator(state: &OperatorState, document: &StationDocument) -> Result<()> {
    let cp = &document.codeplug;
    if state.selected_talkgroup.is_some() && state.selected_contact.is_some()
        || state
            .selected_talkgroup
            .as_ref()
            .is_some_and(|id| !cp.talkgroups.iter().any(|g| &g.id == id))
        || state
            .selected_folder
            .as_ref()
            .is_some_and(|id| !cp.folders.iter().any(|f| &f.id == id))
    {
        return Err(invalid("operator selection contains conflicting or deleted stable IDs"));
    }
    if let Some(id) = &state.selected_contact {
        crate::store::check_key(id)?;
    }
    let mut groups = std::collections::BTreeSet::new();
    groups.extend(&cp.startup.raw_attach_groups);
    for id in &cp.startup.attach_talkgroups {
        groups.insert(
            &cp.talkgroups
                .iter()
                .find(|g| &g.id == id)
                .ok_or_else(|| invalid("startup policy references deleted talkgroup"))?
                .gssi,
        );
    }
    for (ids, is_scanlist) in [(&state.enabled_scanlists, true), (&state.manual_talkgroups, false)] {
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            if !seen.insert(id) {
                return Err(invalid("operator intent contains duplicate stable IDs"));
            }
            let members = if is_scanlist {
                cp.scanlists
                    .iter()
                    .find(|s| &s.id == id)
                    .ok_or_else(|| invalid("operator intent references deleted scanlist"))?
                    .talkgroups
                    .clone()
            } else {
                vec![id.clone()]
            };
            for member in members {
                groups.insert(
                    &cp.talkgroups
                        .iter()
                        .find(|g| g.id == member)
                        .ok_or_else(|| invalid("operator intent references deleted talkgroup"))?
                        .gssi,
                );
            }
        }
    }
    if groups.len() > 63 {
        return Err(invalid("operator intent exceeds group capacity"));
    }
    Ok(())
}
fn tombstone_message(c: &Connection, id: &str, version: u64) -> Result<()> {
    c.execute("UPDATE messages SET deleted=1,version=version+1,body='null' WHERE id=?", [id])?;
    journal(c, "message", id, version + 1, true)
}
fn check_limit(limit: u16) -> Result<()> {
    if limit == 0 || limit > MAX_PAGE {
        return Err(invalid("page limit must be 1..=200"));
    }
    Ok(())
}
fn validate_reason(reason: &str) -> Result<()> {
    if reason.is_empty() || reason.len() > 512 || reason.chars().any(char::is_control) {
        return Err(invalid("reason must be 1..=512 bytes without control characters"));
    }
    Ok(())
}
fn local_result_resolved(c: &Connection, id: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT COALESCE((SELECT json_extract(evidence,'$.local_result') IN ('success','failure')
        FROM attempts WHERE message_id=? ORDER BY rowid DESC LIMIT 1),0)",
        [id],
        |r| r.get(0),
    )?)
}

impl Store {
    fn cursor(&self, sequence: i64) -> ChangeCursor {
        ChangeCursor {
            store_id: self.binding.store_id.clone(),
            recovery_epoch: self.binding.recovery_epoch.clone(),
            sequence,
        }
    }

    fn check_cursor(&self, cursor: &ChangeCursor) -> Result<()> {
        if cursor.store_id != self.binding.store_id || cursor.recovery_epoch != self.binding.recovery_epoch {
            return Err(Error::ResyncRequired);
        }
        let floor: i64 = self
            .connection
            .query_row("SELECT journal_floor FROM identity WHERE singleton=1", [], |r| r.get(0))?;
        if cursor.sequence < floor || cursor.sequence > journal_head(&self.connection)? {
            return Err(Error::ResyncRequired);
        }
        Ok(())
    }

    pub fn sync_status(&self) -> Result<SyncStatus> {
        let tx = self.connection.unchecked_transaction()?;
        let (floor, submission_epoch): (i64, String) =
            tx.query_row("SELECT journal_floor,submission_epoch FROM identity WHERE singleton=1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let status = SyncStatus {
            head: self.cursor(journal_head(&tx)?),
            lower: self.cursor(floor),
            submission_epoch,
            operator_version: operator_state(&tx)?.version,
        };
        tx.commit()?;
        Ok(status)
    }

    pub fn changes(&self, after: &ChangeCursor, limit: u16) -> Result<Changes> {
        check_limit(limit)?;
        let tx = self.connection.unchecked_transaction()?;
        self.check_cursor(after)?;
        let floor: i64 = tx.query_row("SELECT journal_floor FROM identity WHERE singleton=1", [], |r| r.get(0))?;
        let head = journal_head(&tx)?;
        let mut entries = tx
            .prepare("SELECT sequence,entity,id,version,mutation FROM journal WHERE sequence>? ORDER BY sequence LIMIT ?")?
            .query_map(params![after.sequence, u32::from(limit) + 1], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    sql_version(r, 3)?,
                    r.get::<_, String>(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(sequence, entity, id, version, mutation)| {
                Ok(Change {
                    sequence,
                    entity: match entity.as_str() {
                        "message" => Entity::Message,
                        "call" => Entity::Call,
                        "operator" => Entity::Operator,
                        "gap" => Entity::Gap,
                        "contact" => Entity::Contact,
                        _ => return Err(invalid("invalid stored journal entity")),
                    },
                    id,
                    version,
                    deleted: mutation == "delete",
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let has_more = entries.len() > usize::from(limit);
        entries.truncate(usize::from(limit));
        let next = if has_more {
            entries.last().map(|e| e.sequence).unwrap_or(after.sequence)
        } else {
            head
        };
        tx.commit()?;
        Ok(Changes {
            entries,
            next: self.cursor(next),
            has_more,
            lower_cursor: self.cursor(floor),
            head_cursor: self.cursor(head),
        })
    }

    pub fn messages_page(&self, request: &PageRequest) -> Result<Page<MessageRecord>> {
        check_limit(request.limit)?;
        let tx = self.connection.unchecked_transaction()?;
        let boundary = self.page_boundary(request, Entity::Message, &tx)?;
        let after = request.after.clone().unwrap_or(PageKey {
            sequence: 0,
            id: String::new(),
        });
        let mut keys = tx
            .prepare(
                "SELECT sequence,id FROM messages WHERE sequence<=? AND (sequence>? OR (sequence=? AND id>?)) ORDER BY sequence,id LIMIT ?",
            )?
            .query_map(
                params![
                    boundary.max_sequence,
                    after.sequence,
                    after.sequence,
                    after.id,
                    u32::from(request.limit) + 1
                ],
                |r| {
                    Ok(PageKey {
                        sequence: r.get(0)?,
                        id: r.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = keys.len() > usize::from(request.limit);
        keys.truncate(usize::from(request.limit));
        let records = keys.iter().map(|key| read_message(&tx, &key.id)).collect::<Result<_>>()?;
        let next = if more { keys.last().cloned() } else { None };
        tx.commit()?;
        Ok(Page { records, boundary, next })
    }

    pub fn calls_page(&self, request: &PageRequest) -> Result<Page<CallRecord>> {
        check_limit(request.limit)?;
        let tx = self.connection.unchecked_transaction()?;
        let boundary = self.page_boundary(request, Entity::Call, &tx)?;
        let after = request.after.clone().unwrap_or(PageKey {
            sequence: 0,
            id: String::new(),
        });
        let mut keys = tx
            .prepare(
                "SELECT sequence,id FROM calls WHERE sequence<=? AND (sequence>? OR (sequence=? AND id>?)) ORDER BY sequence,id LIMIT ?",
            )?
            .query_map(
                params![
                    boundary.max_sequence,
                    after.sequence,
                    after.sequence,
                    after.id,
                    u32::from(request.limit) + 1
                ],
                |r| {
                    Ok(PageKey {
                        sequence: r.get(0)?,
                        id: r.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = keys.len() > usize::from(request.limit);
        keys.truncate(usize::from(request.limit));
        let records = keys.iter().map(|key| read_call(&tx, &key.id)).collect::<Result<_>>()?;
        let next = if more { keys.last().cloned() } else { None };
        tx.commit()?;
        Ok(Page { records, boundary, next })
    }

    fn page_boundary(&self, request: &PageRequest, entity: Entity, c: &Connection) -> Result<PageBoundary> {
        let current_max: i64 = match entity {
            Entity::Message => c.query_row("SELECT COALESCE(MAX(sequence),0) FROM messages", [], |r| r.get(0))?,
            Entity::Call => c.query_row("SELECT COALESCE(MAX(sequence),0) FROM calls", [], |r| r.get(0))?,
            _ => return Err(invalid("unsupported paged entity")),
        };
        match &request.boundary {
            None => {
                if request.after.is_some() {
                    return Err(invalid("page continuation requires its original boundary"));
                }
                Ok(PageBoundary {
                    store_id: self.binding.store_id.clone(),
                    recovery_epoch: self.binding.recovery_epoch.clone(),
                    entity,
                    max_sequence: current_max,
                    journal_high_water: journal_head(c)?,
                })
            }
            Some(boundary) => {
                self.check_cursor(&ChangeCursor {
                    store_id: boundary.store_id.clone(),
                    recovery_epoch: boundary.recovery_epoch.clone(),
                    sequence: boundary.journal_high_water,
                })?;
                if boundary.entity != entity
                    || boundary.max_sequence < 0
                    || boundary.max_sequence > current_max
                    || request
                        .after
                        .as_ref()
                        .is_some_and(|k| k.sequence < 0 || k.sequence > boundary.max_sequence || k.id.len() > 128)
                {
                    return Err(Error::ResyncRequired);
                }
                Ok(boundary.clone())
            }
        }
    }

    /// Explicit retention only: never evicts unread or uncertain outgoing records.
    pub fn retain(&mut self, policy: &RetentionPolicy) -> Result<RetentionOutcome> {
        if policy.journal_entries == 0
            || i64::from(policy.journal_entries) > MAX_JOURNAL
            || i64::from(policy.keep_read_messages) > MAX_MESSAGES
            || i64::from(policy.keep_ended_calls) > MAX_CALLS
        {
            return Err(invalid("retention policy exceeds hard quotas or has zero journal horizon"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let messages = tx
            .prepare(
                "SELECT m.id,m.version FROM messages m LEFT JOIN outbox o ON o.message_id=m.id
            WHERE m.deleted=0 AND m.is_read=1 AND (o.state IS NULL OR o.state IN ('cancelled','remote_report','admission_rejected')
                OR (o.state='local_result' AND (SELECT json_extract(a.evidence,'$.local_result') IN ('success','failure')
                    FROM attempts a WHERE a.message_id=m.id ORDER BY a.rowid DESC LIMIT 1)))
            ORDER BY m.sequence DESC LIMIT -1 OFFSET ?",
            )?
            .query_map([policy.keep_read_messages], |r| Ok((r.get::<_, String>(0)?, sql_version(r, 1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, version) in &messages {
            tombstone_message(&tx, id, *version)?;
        }
        let calls = tx
            .prepare(
                "SELECT id,version FROM calls WHERE deleted=0 AND json_extract(body,'$.ended') IS NOT NULL
            ORDER BY sequence DESC LIMIT -1 OFFSET ?",
            )?
            .query_map([policy.keep_ended_calls], |r| Ok((r.get::<_, String>(0)?, sql_version(r, 1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, version) in &calls {
            tx.execute("UPDATE calls SET version=version+1,deleted=1,body='null' WHERE id=?", [id])?;
            journal(&tx, "call", id, version + 1, true)?;
        }
        let floor = (journal_head(&tx)? - i64::from(policy.journal_entries)).max(0);
        tx.execute("DELETE FROM journal WHERE sequence<=?", [floor])?;
        tx.execute("UPDATE identity SET journal_floor=MAX(journal_floor,?) WHERE singleton=1", [floor])?;
        // A tombstone is only physically removable after every valid pre-delete cursor has expired.
        // Current-generation outbox receipts remain until explicit submission-epoch closure.
        let old_outbox = tx
            .prepare(
                "SELECT o.message_id FROM outbox o JOIN messages m ON m.id=o.message_id
            WHERE m.deleted=1 AND o.submission_epoch<>(SELECT submission_epoch FROM identity)
            AND o.state IN ('cancelled','remote_report','local_result','admission_rejected')
            AND NOT EXISTS(SELECT 1 FROM journal j WHERE j.entity='message' AND j.id=m.id)",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for id in &old_outbox {
            tx.execute("DELETE FROM attempts WHERE message_id=?", [id])?;
            tx.execute("DELETE FROM outbox WHERE message_id=?", [id])?;
        }
        let mut pruned = tx.execute(
            "DELETE FROM messages WHERE deleted=1 AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.message_id=messages.id)
            AND NOT EXISTS(SELECT 1 FROM journal j WHERE j.entity='message' AND j.id=messages.id)",
            [],
        )?;
        pruned += tx.execute(
            "DELETE FROM calls WHERE deleted=1 AND NOT EXISTS(SELECT 1 FROM journal j WHERE j.entity='call' AND j.id=calls.id)",
            [],
        )?;
        let effective_floor = tx.query_row("SELECT journal_floor FROM identity", [], |r| r.get(0))?;
        tx.commit()?;
        Ok(RetentionOutcome {
            messages_tombstoned: messages.len() as u32,
            calls_tombstoned: calls.len() as u32,
            tombstones_pruned: pruned as u32,
            expired_cursors_before: effective_floor,
        })
    }

    /// Closes the advertised dedup retry horizon. Requests bearing any old epoch are rejected.
    pub fn close_submission_epoch(&mut self) -> Result<String> {
        let epoch = Uuid::new_v4().to_string();
        self.connection
            .execute("UPDATE identity SET submission_epoch=? WHERE singleton=1", [&epoch])?;
        Ok(epoch)
    }
}

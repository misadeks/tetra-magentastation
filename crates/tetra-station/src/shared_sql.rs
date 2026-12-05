//! Typed shared-row persistence, also used when importing the previous schema.

use rusqlite::{
    Connection, OptionalExtension, Row, params, params_from_iter,
    types::{Type, Value},
};

use crate::{
    Error, Result,
    address_book::ContactRecord,
    invalid,
    model::{Contact, ContactTarget},
    shared::*,
};

type Values = Vec<(&'static str, Value)>;

fn write(c: &Connection, table: &str, key: &str, values: Values, upsert: bool) -> Result<()> {
    let columns = values.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(",");
    let placeholders = vec!["?"; values.len()].join(",");
    let conflict = if upsert {
        let updates = values
            .iter()
            .filter(|(name, _)| *name != key && *name != "sequence")
            .map(|(name, _)| format!("{name}=excluded.{name}"))
            .collect::<Vec<_>>()
            .join(",");
        format!(" ON CONFLICT({key}) DO UPDATE SET {updates}")
    } else {
        String::new()
    };
    c.execute(
        &format!("INSERT INTO {table}({columns}) VALUES({placeholders}){conflict}"),
        params_from_iter(values.iter().map(|(_, value)| value)),
    )?;
    Ok(())
}

fn integer(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| invalid("record version exceeds SQLite integer range"))
}

fn version(row: &Row<'_>) -> rusqlite::Result<u64> {
    let value: i64 = row.get("version")?;
    let index = row.as_ref().column_index("version")?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
}

fn bad_enum(column: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, format!("invalid {column}: {value}").into())
}

fn u64_blob(value: u64) -> Value {
    Value::Blob(value.to_be_bytes().to_vec())
}

fn read_u64(row: &Row<'_>, column: &str) -> rusqlite::Result<u64> {
    let bytes: Vec<u8> = row.get(column)?;
    let bytes: [u8; 8] = bytes
        .try_into()
        .map_err(|_| rusqlite::Error::InvalidColumnType(0, column.into(), Type::Blob))?;
    Ok(u64::from_be_bytes(bytes))
}

fn optional_u64(row: &Row<'_>, column: &str) -> rusqlite::Result<Option<u64>> {
    if row.get_ref(column)?.data_type() == Type::Null {
        Ok(None)
    } else {
        read_u64(row, column).map(Some)
    }
}

fn clock_columns(prefix: &str) -> [&'static str; 4] {
    match prefix {
        "observed" => [
            "observed_boot_id",
            "observed_monotonic_ms",
            "observed_utc_ms",
            "observed_clock_quality",
        ],
        "updated" => ["updated_boot_id", "updated_monotonic_ms", "updated_utc_ms", "updated_clock_quality"],
        "started" => ["started_boot_id", "started_monotonic_ms", "started_utc_ms", "started_clock_quality"],
        "connected" => [
            "connected_boot_id",
            "connected_monotonic_ms",
            "connected_utc_ms",
            "connected_clock_quality",
        ],
        "ended" => ["ended_boot_id", "ended_monotonic_ms", "ended_utc_ms", "ended_clock_quality"],
        _ => unreachable!("internal time column prefix"),
    }
}

fn put_time(values: &mut Values, prefix: &str, time: Option<&EventTime>) {
    let columns = clock_columns(prefix);
    if let Some(time) = time {
        values.extend([
            (columns[0], time.boot_id.clone().into()),
            (columns[1], u64_blob(time.monotonic_ms)),
            (columns[2], time.utc_ms.into()),
            (
                columns[3],
                match time.clock_quality {
                    ClockQuality::Unknown => "unknown",
                    ClockQuality::Estimated => "estimated",
                    ClockQuality::Synchronized => "synchronized",
                }
                .to_owned()
                .into(),
            ),
        ]);
    } else {
        values.extend(columns.into_iter().map(|column| (column, Value::Null)));
    }
}

fn read_time(row: &Row<'_>, prefix: &str) -> rusqlite::Result<EventTime> {
    let columns = clock_columns(prefix);
    let quality: String = row.get(columns[3])?;
    Ok(EventTime {
        boot_id: row.get(columns[0])?,
        monotonic_ms: read_u64(row, columns[1])?,
        utc_ms: row.get(columns[2])?,
        clock_quality: match quality.as_str() {
            "unknown" => ClockQuality::Unknown,
            "estimated" => ClockQuality::Estimated,
            "synchronized" => ClockQuality::Synchronized,
            _ => return Err(bad_enum(columns[3], &quality)),
        },
    })
}

fn optional_time(row: &Row<'_>, prefix: &str) -> rusqlite::Result<Option<EventTime>> {
    if row.get_ref(clock_columns(prefix)[0])?.data_type() == Type::Null {
        Ok(None)
    } else {
        read_time(row, prefix).map(Some)
    }
}

pub(crate) fn state_name(state: &OutboxState) -> &'static str {
    match state {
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

fn read_state(row: &Row<'_>) -> rusqlite::Result<OutboxState> {
    let value: String = row.get("state")?;
    Ok(match value.as_str() {
        "queued" => OutboxState::Queued,
        "dispatching" => OutboxState::Dispatching,
        "admitted" => OutboxState::Admitted,
        "local_result" => OutboxState::LocalResult,
        "remote_report" => OutboxState::RemoteReport,
        "unknown" => OutboxState::Unknown,
        "cancelled" => OutboxState::Cancelled,
        "admission_rejected" => OutboxState::AdmissionRejected,
        _ => return Err(bad_enum("state", &value)),
    })
}

fn direction_name(direction: &Direction) -> &'static str {
    match direction {
        Direction::Incoming => "incoming",
        Direction::Outgoing => "outgoing",
    }
}

fn read_direction(row: &Row<'_>) -> rusqlite::Result<Direction> {
    let value: String = row.get("direction")?;
    match value.as_str() {
        "incoming" => Ok(Direction::Incoming),
        "outgoing" => Ok(Direction::Outgoing),
        _ => Err(bad_enum("direction", &value)),
    }
}

fn message_values(record: &MessageRecord) -> Result<Values> {
    let mut values = vec![
        ("id", record.id.clone().into()),
        ("version", integer(record.version)?.into()),
        ("direction", direction_name(&record.direction).to_owned().into()),
        ("is_read", record.is_read.into()),
        ("deleted", record.deleted.into()),
    ];
    if record.sequence != 0 {
        values.push(("sequence", record.sequence.into()));
    }
    if let Some(body) = &record.body {
        values.extend([
            (
                "kind",
                match body.kind {
                    MessageKind::Unspecified => "unspecified",
                    MessageKind::Unitdata => "unitdata",
                    MessageKind::Status => "status",
                    MessageKind::SdsTl => "sds_tl",
                    MessageKind::UnmatchedTlsdsReport => "unmatched_tlsds_report",
                }
                .to_owned()
                .into(),
            ),
            ("peer", body.peer.into()),
            ("destination", body.destination.into()),
            ("is_group", body.group.into()),
            ("mcc", body.mcc.into()),
            ("mnc", body.mnc.into()),
            ("pid", body.pid.into()),
            ("sds_reference", body.sds_reference.into()),
            ("report_status", body.report_status.into()),
            (
                "delivery_report_request",
                body.delivery_report_request.map(|request| request.bits()).into(),
            ),
            ("payload", body.payload.clone().into()),
            ("bit_length", body.bit_length.into()),
        ]);
        put_time(&mut values, "observed", Some(&body.observed));
    } else {
        values.extend(
            [
                "kind",
                "peer",
                "destination",
                "is_group",
                "mcc",
                "mnc",
                "pid",
                "sds_reference",
                "report_status",
                "delivery_report_request",
                "payload",
                "bit_length",
            ]
            .into_iter()
            .map(|column| (column, Value::Null)),
        );
        put_time(&mut values, "observed", None);
    }
    Ok(values)
}

/// Sequence zero allocates a new sequence; positive values preserve imported ordering.
pub(crate) fn insert_message(c: &Connection, record: &MessageRecord) -> Result<()> {
    write(c, "messages", "id", message_values(record)?, false)
}

pub(crate) fn write_message(c: &Connection, record: &MessageRecord) -> Result<()> {
    write(c, "messages", "id", message_values(record)?, true)
}

pub(crate) fn read_message(c: &Connection, id: &str) -> Result<MessageRecord> {
    let mut record = c
        .query_row("SELECT * FROM messages WHERE id=?", [id], |row| {
            let deleted = row.get("deleted")?;
            let body = if deleted {
                None
            } else {
                let kind: String = row.get("kind")?;
                Some(MessageBody {
                    kind: match kind.as_str() {
                        "unspecified" => MessageKind::Unspecified,
                        "unitdata" => MessageKind::Unitdata,
                        "status" => MessageKind::Status,
                        "sds_tl" => MessageKind::SdsTl,
                        "unmatched_tlsds_report" => MessageKind::UnmatchedTlsdsReport,
                        _ => return Err(bad_enum("kind", &kind)),
                    },
                    peer: row.get("peer")?,
                    destination: row.get("destination")?,
                    group: row.get("is_group")?,
                    mcc: row.get("mcc")?,
                    mnc: row.get("mnc")?,
                    pid: row.get("pid")?,
                    sds_reference: row.get("sds_reference")?,
                    report_status: row.get("report_status")?,
                    delivery_report_request: row
                        .get::<_, Option<u8>>("delivery_report_request")?
                        .map(crate::shared::ReportRequest::from_bits)
                        .transpose()
                        .map_err(|error| bad_enum("delivery_report_request", &error.to_string()))?,
                    payload: row.get("payload")?,
                    bit_length: row.get("bit_length")?,
                    observed: read_time(row, "observed")?,
                })
            };
            Ok(MessageRecord {
                id: row.get("id")?,
                sequence: row.get("sequence")?,
                version: version(row)?,
                direction: read_direction(row)?,
                body,
                is_read: row.get("is_read")?,
                deleted,
                outbox: None,
                remote_report: None,
                read_receipt: None,
            })
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    record.outbox = c
        .query_row("SELECT * FROM outbox WHERE message_id=?", [id], |row| {
            Ok(OutboxStatus {
                state: read_state(row)?,
                updated: read_time(row, "updated")?,
            })
        })
        .optional()?;
    record.remote_report = c
        .query_row(
            "SELECT remote_report FROM attempts WHERE message_id=? AND remote_report IS NOT NULL
         ORDER BY CASE remote_report WHEN 'read' THEN 0 WHEN 'delivered' THEN 1 ELSE 2 END,sequence DESC LIMIT 1",
            [id],
            |row| {
                let value: String = row.get(0)?;
                match value.as_str() {
                    "read" => Ok(crate::shared::RemoteReport::Read),
                    "delivered" => Ok(crate::shared::RemoteReport::Delivered),
                    "rejected" => Ok(crate::shared::RemoteReport::Rejected),
                    _ => Err(bad_enum("remote_report", &value)),
                }
            },
        )
        .optional()?;
    record.read_receipt = c
        .query_row("SELECT * FROM read_reports WHERE message_id=?", [id], |row| {
            Ok(crate::shared::ReadReceipt {
                state: read_state(row)?,
                engine_generation: row.get("engine_generation")?,
                local_handle: optional_u64(row, "local_handle")?,
                reason: row.get("reason")?,
            })
        })
        .optional()?;
    Ok(record)
}

pub(crate) fn insert_outbox(c: &Connection, message_id: &str, epoch: &str, key: &str, digest: &str, status: &OutboxStatus) -> Result<()> {
    let mut values = vec![
        ("message_id", message_id.to_owned().into()),
        ("submission_epoch", epoch.to_owned().into()),
        ("submission_key", key.to_owned().into()),
        ("payload_digest", digest.to_owned().into()),
        ("state", state_name(&status.state).to_owned().into()),
    ];
    put_time(&mut values, "updated", Some(&status.updated));
    write(c, "outbox", "message_id", values, false)
}

/// The caller controls the custody transition predicate inside its transaction.
pub(crate) fn update_outbox(c: &Connection, id: &str, state: &OutboxState, observed: &EventTime) -> Result<()> {
    let mut values = vec![("state", state_name(state).to_owned().into())];
    put_time(&mut values, "updated", Some(observed));
    let assignments = values.iter().map(|(column, _)| format!("{column}=?")).collect::<Vec<_>>().join(",");
    values.push(("message_id", id.to_owned().into()));
    c.execute(
        &format!("UPDATE outbox SET {assignments} WHERE message_id=?"),
        params_from_iter(values.iter().map(|(_, value)| value)),
    )?;
    Ok(())
}

fn attempt_values(record: &AttemptRecord, sequence: Option<i64>) -> Values {
    let evidence = &record.evidence;
    let mut values = vec![
        ("id", record.id.clone().into()),
        ("message_id", record.message_id.clone().into()),
        ("state", state_name(&record.state).to_owned().into()),
        ("engine_generation", evidence.engine_generation.clone().into()),
        ("local_handle", evidence.local_handle.map(u64_blob).unwrap_or(Value::Null)),
        ("remote_peer", evidence.remote_peer.into()),
        ("remote_protocol", evidence.remote_protocol.into()),
        ("local_admission", evidence.local_admission.into()),
        ("admission_reason", evidence.admission_reason.clone().into()),
        ("uncertainty_reason", evidence.uncertainty_reason.clone().into()),
        ("remote_reference", evidence.remote_reference.into()),
        (
            "local_result",
            evidence
                .local_result
                .as_ref()
                .map(|value| match value {
                    LocalTransferResult::Success => "success",
                    LocalTransferResult::Failure => "failure",
                    LocalTransferResult::Delayed => "delayed",
                    LocalTransferResult::Unknown => "unknown",
                })
                .map(str::to_owned)
                .into(),
        ),
        (
            "remote_report",
            evidence
                .remote_report
                .as_ref()
                .map(|value| match value {
                    RemoteReport::Delivered => "delivered",
                    RemoteReport::Read => "read",
                    RemoteReport::Rejected => "rejected",
                })
                .map(str::to_owned)
                .into(),
        ),
    ];
    if let Some(sequence) = sequence {
        values.push(("sequence", sequence.into()));
    }
    put_time(&mut values, "observed", Some(&evidence.observed));
    values
}

pub(crate) fn insert_attempt(c: &Connection, record: &AttemptRecord) -> Result<()> {
    write(c, "attempts", "id", attempt_values(record, None), false)
}

pub(crate) fn write_attempt(c: &Connection, record: &AttemptRecord) -> Result<()> {
    write(c, "attempts", "id", attempt_values(record, None), true)
}

pub(crate) fn read_attempt(c: &Connection, id: &str) -> Result<AttemptRecord> {
    c.query_row("SELECT * FROM attempts WHERE id=?", [id], |row| {
        let local_result: Option<String> = row.get("local_result")?;
        let remote_report: Option<String> = row.get("remote_report")?;
        Ok(AttemptRecord {
            id: row.get("id")?,
            message_id: row.get("message_id")?,
            state: read_state(row)?,
            evidence: AttemptEvidence {
                observed: read_time(row, "observed")?,
                engine_generation: row.get("engine_generation")?,
                local_handle: optional_u64(row, "local_handle")?,
                remote_peer: row.get("remote_peer")?,
                remote_protocol: row.get("remote_protocol")?,
                local_admission: row.get("local_admission")?,
                admission_reason: row.get("admission_reason")?,
                uncertainty_reason: row.get("uncertainty_reason")?,
                remote_reference: row.get("remote_reference")?,
                local_result: local_result
                    .map(|value| {
                        Ok(match value.as_str() {
                            "success" => LocalTransferResult::Success,
                            "failure" => LocalTransferResult::Failure,
                            "delayed" => LocalTransferResult::Delayed,
                            "unknown" => LocalTransferResult::Unknown,
                            _ => return Err(bad_enum("local_result", &value)),
                        })
                    })
                    .transpose()?,
                remote_report: remote_report
                    .map(|value| {
                        Ok(match value.as_str() {
                            "delivered" => RemoteReport::Delivered,
                            "read" => RemoteReport::Read,
                            "rejected" => RemoteReport::Rejected,
                            _ => return Err(bad_enum("remote_report", &value)),
                        })
                    })
                    .transpose()?,
            },
        })
    })
    .optional()?
    .ok_or(Error::NotFound)
}

fn call_values(record: &CallRecord) -> Result<Values> {
    let mut values = vec![
        ("id", record.id.clone().into()),
        ("version", integer(record.version)?.into()),
        ("deleted", record.deleted.into()),
    ];
    if record.sequence != 0 {
        values.push(("sequence", record.sequence.into()));
    }
    if let Some(body) = &record.body {
        values.extend([
            ("direction", direction_name(&body.direction).to_owned().into()),
            (
                "kind",
                match body.kind {
                    CallKind::Group => "group",
                    CallKind::Private => "private",
                    CallKind::External => "external",
                    CallKind::Unknown => "unknown",
                }
                .to_owned()
                .into(),
            ),
            ("peer", body.peer.into()),
            ("group_id", body.group.into()),
            ("end_reason", body.end_reason.clone().into()),
            ("interrupted", body.interrupted.into()),
            ("live_call_id", body.live_call_id.into()),
            ("engine_generation", body.engine_generation.clone().into()),
        ]);
        put_time(&mut values, "started", Some(&body.started));
        put_time(&mut values, "connected", body.connected.as_ref());
        put_time(&mut values, "ended", body.ended.as_ref());
    } else {
        values.extend(
            [
                "direction",
                "kind",
                "peer",
                "group_id",
                "end_reason",
                "interrupted",
                "live_call_id",
                "engine_generation",
            ]
            .into_iter()
            .map(|column| (column, Value::Null)),
        );
        for prefix in ["started", "connected", "ended"] {
            put_time(&mut values, prefix, None);
        }
    }
    Ok(values)
}

pub(crate) fn insert_call(c: &Connection, record: &CallRecord) -> Result<()> {
    write(c, "calls", "id", call_values(record)?, false)
}

pub(crate) fn write_call(c: &Connection, record: &CallRecord) -> Result<()> {
    write(c, "calls", "id", call_values(record)?, true)
}

pub(crate) fn read_call(c: &Connection, id: &str) -> Result<CallRecord> {
    c.query_row("SELECT * FROM calls WHERE id=?", [id], |row| {
        let deleted = row.get("deleted")?;
        Ok(CallRecord {
            id: row.get("id")?,
            sequence: row.get("sequence")?,
            version: version(row)?,
            deleted,
            body: if deleted {
                None
            } else {
                let kind: String = row.get("kind")?;
                Some(CallBody {
                    direction: read_direction(row)?,
                    kind: match kind.as_str() {
                        "group" => CallKind::Group,
                        "private" => CallKind::Private,
                        "external" => CallKind::External,
                        "unknown" => CallKind::Unknown,
                        _ => return Err(bad_enum("kind", &kind)),
                    },
                    peer: row.get("peer")?,
                    group: row.get("group_id")?,
                    started: read_time(row, "started")?,
                    connected: optional_time(row, "connected")?,
                    ended: optional_time(row, "ended")?,
                    end_reason: row.get("end_reason")?,
                    interrupted: row.get("interrupted")?,
                    live_call_id: row.get("live_call_id")?,
                    engine_generation: row.get("engine_generation")?,
                })
            },
        })
    })
    .optional()?
    .ok_or(Error::NotFound)
}

pub(crate) fn write_operator(c: &Connection, record: &OperatorRecord) -> Result<()> {
    let state = &record.state;
    write(
        c,
        "operator_state",
        "singleton",
        vec![
            ("singleton", 1.into()),
            ("version", integer(record.version)?.into()),
            ("selected_talkgroup", state.selected_talkgroup.clone().into()),
            ("selected_contact", state.selected_contact.clone().into()),
            ("selected_folder", state.selected_folder.clone().into()),
            (
                "selection_mode",
                match state.selection_mode {
                    SelectionMode::Automatic => "automatic",
                    SelectionMode::Manual => "manual",
                }
                .to_owned()
                .into(),
            ),
        ],
        true,
    )?;
    for (table, column, ids) in [
        ("operator_scanlists", "scanlist_id", &state.enabled_scanlists),
        ("operator_manual_talkgroups", "talkgroup_id", &state.manual_talkgroups),
    ] {
        c.execute(&format!("DELETE FROM {table} WHERE singleton=1"), [])?;
        for (position, id) in ids.iter().enumerate() {
            let position = i64::try_from(position).map_err(|_| invalid("operator position overflow"))?;
            c.execute(
                &format!("INSERT INTO {table}(singleton,position,{column}) VALUES(1,?,?)"),
                params![position, id],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn read_operator(c: &Connection) -> Result<OperatorRecord> {
    let record = c
        .query_row("SELECT * FROM operator_state WHERE singleton=1", [], |row| {
            let mode: String = row.get("selection_mode")?;
            Ok(OperatorRecord {
                version: version(row)?,
                state: OperatorState {
                    selected_talkgroup: row.get("selected_talkgroup")?,
                    selected_contact: row.get("selected_contact")?,
                    selected_folder: row.get("selected_folder")?,
                    selection_mode: match mode.as_str() {
                        "automatic" => SelectionMode::Automatic,
                        "manual" => SelectionMode::Manual,
                        _ => return Err(bad_enum("selection_mode", &mode)),
                    },
                    enabled_scanlists: Vec::new(),
                    manual_talkgroups: Vec::new(),
                },
            })
        })
        .optional()?;
    let Some(mut record) = record else {
        return Ok(OperatorRecord {
            version: 0,
            state: OperatorState::default(),
        });
    };
    record.state.enabled_scanlists = c
        .prepare("SELECT scanlist_id FROM operator_scanlists WHERE singleton=1 ORDER BY position")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    record.state.manual_talkgroups = c
        .prepare("SELECT talkgroup_id FROM operator_manual_talkgroups WHERE singleton=1 ORDER BY position")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(record)
}

pub(crate) fn insert_gap(c: &Connection, sequence: i64, id: &str, gap: &RecordingGap) -> Result<()> {
    let mut values = vec![
        ("id", id.to_owned().into()),
        ("known_dropped", gap.known_dropped.map(u64_blob).unwrap_or(Value::Null)),
        ("unknown_tail", gap.unknown_tail.into()),
        ("reason", gap.reason.clone().into()),
    ];
    if sequence != 0 {
        values.push(("sequence", sequence.into()));
    }
    put_time(&mut values, "started", Some(&gap.started));
    put_time(&mut values, "ended", gap.ended.as_ref());
    write(c, "recording_gaps", "id", values, false)
}

pub(crate) fn read_gap(c: &Connection, id: &str) -> Result<RecordingGap> {
    c.query_row("SELECT * FROM recording_gaps WHERE id=?", [id], |row| {
        Ok(RecordingGap {
            started: read_time(row, "started")?,
            ended: optional_time(row, "ended")?,
            known_dropped: optional_u64(row, "known_dropped")?,
            unknown_tail: row.get("unknown_tail")?,
            reason: row.get("reason")?,
        })
    })
    .optional()?
    .ok_or(Error::NotFound)
}

pub(crate) fn write_contact(c: &Connection, record: &ContactRecord) -> Result<()> {
    let contact = &record.contact;
    let mut values = vec![
        ("id", contact.id.clone().into()),
        ("version", integer(record.version)?.into()),
        ("name", contact.name.clone().into()),
        ("callsign", contact.callsign.clone().into()),
    ];
    match &contact.target {
        ContactTarget::Issi { issi } => values.extend([
            ("target_kind", "issi".to_owned().into()),
            ("issi", (*issi).into()),
            ("gateway_id", Value::Null),
            ("number", Value::Null),
        ]),
        ContactTarget::External { gateway, number } => values.extend([
            ("target_kind", "external".to_owned().into()),
            ("issi", Value::Null),
            ("gateway_id", gateway.clone().into()),
            ("number", number.clone().into()),
        ]),
    }
    write(c, "address_book", "id", values, true)
}

pub(crate) fn read_contact(c: &Connection, id: &str) -> Result<ContactRecord> {
    c.query_row("SELECT * FROM address_book WHERE id=?", [id], |row| {
        let kind: String = row.get("target_kind")?;
        Ok(ContactRecord {
            version: version(row)?,
            contact: Contact {
                id: row.get("id")?,
                name: row.get("name")?,
                callsign: row.get("callsign")?,
                target: match kind.as_str() {
                    "issi" => ContactTarget::Issi { issi: row.get("issi")? },
                    "external" => ContactTarget::External {
                        gateway: row.get("gateway_id")?,
                        number: row.get("number")?,
                    },
                    _ => return Err(bad_enum("target_kind", &kind)),
                },
            },
        })
    })
    .optional()?
    .ok_or(Error::NotFound)
}

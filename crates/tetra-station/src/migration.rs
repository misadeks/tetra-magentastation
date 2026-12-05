//! Read the supported older formats only during an explicit, backed-up migration.

use super::*;
use crate::shared::*;

pub(super) struct SharedData {
    messages: Vec<MessageRecord>,
    outbox: Vec<(String, String, String, String, OutboxStatus)>,
    attempts: Vec<AttemptRecord>,
    calls: Vec<CallRecord>,
    operator: Option<OperatorRecord>,
    contacts: Vec<crate::ContactRecord>,
    gaps: Vec<(i64, String, RecordingGap)>,
    journal: Vec<(i64, String, String, i64, String)>,
    journal_sequence: i64,
    sequences: Vec<(String, i64)>,
}

fn collect<T>(c: &Connection, sql: &str, mut map: impl FnMut(&rusqlite::Row<'_>) -> Result<T>) -> Result<Vec<T>> {
    let mut statement = c.prepare(sql)?;
    let mut rows = statement.query([])?;
    let mut values = Vec::new();
    while let Some(row) = rows.next()? {
        values.push(map(row)?);
    }
    Ok(values)
}

fn version(value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_| invalid("negative old record version"))
}

fn state(text: String) -> Result<OutboxState> {
    Ok(serde_json::from_value(serde_json::Value::String(text))?)
}

impl SharedData {
    pub(super) fn read(c: &Connection) -> Result<Self> {
        let outbox = if table_exists(c, "outbox")? {
            collect(
                c,
                "SELECT message_id,submission_epoch,submission_key,payload_digest,state,updated FROM outbox",
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        OutboxStatus {
                            state: state(r.get(4)?)?,
                            updated: parse(r.get(5)?)?,
                        },
                    ))
                },
            )?
        } else {
            Vec::new()
        };
        let messages = if table_exists(c, "messages")? {
            collect(
                c,
                "SELECT sequence,id,version,direction,body,is_read,deleted FROM messages ORDER BY sequence",
                |r| {
                    let id: String = r.get(1)?;
                    let direction: Direction = serde_json::from_value(serde_json::Value::String(r.get(3)?))?;
                    Ok(MessageRecord {
                        id: id.clone(),
                        sequence: r.get(0)?,
                        version: version(r.get(2)?)?,
                        direction,
                        body: parse(r.get(4)?)?,
                        is_read: r.get(5)?,
                        deleted: r.get(6)?,
                        outbox: outbox.iter().find(|row| row.0 == id).map(|row| row.4.clone()),
                        remote_report: None,
                        read_receipt: None,
                    })
                },
            )?
        } else {
            Vec::new()
        };
        let attempts = if table_exists(c, "attempts")? {
            collect(c, "SELECT id,message_id,state,evidence FROM attempts ORDER BY rowid", |r| {
                Ok(AttemptRecord {
                    id: r.get(0)?,
                    message_id: r.get(1)?,
                    state: state(r.get(2)?)?,
                    evidence: parse(r.get(3)?)?,
                })
            })?
        } else {
            Vec::new()
        };
        let calls = if table_exists(c, "calls")? {
            collect(c, "SELECT sequence,id,version,body,deleted FROM calls ORDER BY sequence", |r| {
                Ok(CallRecord {
                    sequence: r.get(0)?,
                    id: r.get(1)?,
                    version: version(r.get(2)?)?,
                    body: parse(r.get(3)?)?,
                    deleted: r.get(4)?,
                })
            })?
        } else {
            Vec::new()
        };
        let operator = if table_exists(c, "operator_state")? {
            collect(c, "SELECT version,body FROM operator_state WHERE singleton=1", |r| {
                let mut value: serde_json::Value = serde_json::from_str(&r.get::<_, String>(1)?)?;
                value
                    .as_object_mut()
                    .ok_or_else(|| invalid("old operator choices must be an object"))?
                    .remove("resume_on_cold_boot");
                Ok(OperatorRecord {
                    version: version(r.get(0)?)?,
                    state: serde_json::from_value(value)?,
                })
            })?
            .pop()
        } else {
            None
        };
        let contacts = if table_exists(c, "address_book")? {
            collect(c, "SELECT version,body FROM address_book WHERE deleted=0 ORDER BY id", |r| {
                Ok(crate::ContactRecord {
                    version: version(r.get(0)?)?,
                    contact: parse(r.get(1)?)?,
                })
            })?
        } else {
            Vec::new()
        };
        let gaps = if table_exists(c, "recording_gaps")? {
            collect(c, "SELECT sequence,id,body FROM recording_gaps ORDER BY sequence", |r| {
                Ok((r.get(0)?, r.get(1)?, parse(r.get(2)?)?))
            })?
        } else {
            Vec::new()
        };
        let journal = if table_exists(c, "journal")? {
            collect(
                c,
                "SELECT sequence,entity,id,version,mutation FROM journal ORDER BY sequence",
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?
        } else {
            Vec::new()
        };
        let sequences = if table_exists(c, "sqlite_sequence")? {
            collect(c, "SELECT name,seq FROM sqlite_sequence", |r| Ok((r.get(0)?, r.get(1)?)))?
        } else {
            Vec::new()
        };
        let journal_sequence = sequences.iter().find(|r| r.0 == "journal").map_or(0, |r| r.1);
        Ok(Self {
            messages,
            outbox,
            attempts,
            calls,
            operator,
            contacts,
            gaps,
            journal,
            journal_sequence,
            sequences,
        })
    }

    pub(super) fn write(&self, c: &Connection) -> Result<()> {
        for message in &self.messages {
            crate::shared_sql::insert_message(c, message)?;
        }
        for (id, epoch, key, digest, status) in &self.outbox {
            crate::shared_sql::insert_outbox(c, id, epoch, key, digest, status)?;
        }
        for attempt in &self.attempts {
            crate::shared_sql::insert_attempt(c, attempt)?;
        }
        for call in &self.calls {
            crate::shared_sql::insert_call(c, call)?;
        }
        if let Some(operator) = &self.operator {
            crate::shared_sql::write_operator(c, operator)?;
        }
        for contact in &self.contacts {
            crate::shared_sql::write_contact(c, contact)?;
        }
        for (sequence, id, gap) in &self.gaps {
            crate::shared_sql::insert_gap(c, *sequence, id, gap)?;
        }
        for (sequence, entity, id, version, mutation) in &self.journal {
            c.execute(
                "INSERT INTO journal VALUES(?,?,?,?,?)",
                params![sequence, entity, id, version, mutation],
            )?;
        }
        // Retention must not cause deleted IDs or sync positions to be allocated again.
        for (name, sequence) in &self.sequences {
            if matches!(name.as_str(), "messages" | "attempts" | "calls" | "recording_gaps" | "journal")
                && c.execute("UPDATE sqlite_sequence SET seq=MAX(seq,?) WHERE name=?", params![sequence, name])? == 0
            {
                c.execute("INSERT INTO sqlite_sequence(name,seq) VALUES(?,?)", params![name, sequence])?;
            }
        }
        let contact_version = self.contacts.iter().map(|contact| contact.version).max().unwrap_or(0);
        if self.journal_sequence
            < i64::try_from(contact_version).map_err(|_| invalid("old contact version exceeds SQLite counter range"))?
        {
            return Err(invalid(
                "old contact versions exceed the saved journal sequence; original database was preserved",
            ));
        }
        Ok(())
    }
}

pub(super) fn tables(c: &Connection) -> Result<Vec<String>> {
    let names = collect(
        c,
        "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
        |r| Ok(r.get::<_, String>(0)?),
    )?;
    for name in &names {
        if !matches!(
            name.as_str(),
            "identity"
                | "revisions"
                | "station_head"
                | "commits"
                | "applies"
                | "journal"
                | "messages"
                | "outbox"
                | "attempts"
                | "calls"
                | "operator_state"
                | "address_book"
                | "recording_gaps"
                | "legacy_host_devices"
                | "subscriber"
                | "device"
                | "revision_settings"
                | "networks"
                | "folders"
                | "talkgroups"
                | "frequency_lists"
                | "acquisition"
                | "scanlists"
                | "scan_members"
                | "startup_groups"
                | "startup_raw"
                | "startup_scanlists"
                | "startup_home"
                | "gateways"
                | "contacts"
                | "duplex"
                | "network_duplex"
                | "carrier_hints"
        ) {
            return Err(invalid(format!("unsupported old table '{name}'; original data was not changed")));
        }
    }
    Ok(names)
}

pub(super) fn rename_tables(c: &Connection, tables: &[String]) -> Result<()> {
    let indexes = collect(c, "SELECT name FROM sqlite_schema WHERE type='index' AND sql IS NOT NULL", |r| {
        Ok(r.get::<_, String>(0)?)
    })?;
    for index in indexes {
        c.execute_batch(&format!("DROP INDEX \"{}\";", index.replace('"', "\"\"")))?;
    }
    for table in tables {
        c.execute_batch(&format!("ALTER TABLE \"{table}\" RENAME TO \"migration_old_{table}\";"))?;
    }
    Ok(())
}

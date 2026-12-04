//! Shared contacts. Editing a contact never saves or applies radio programming.

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use tetra_config::magentastation as legacy;

use crate::{
    Error, Result, StationDocument, Store, invalid,
    model::{Contact, ContactTarget},
    shared::{OperatorState, journal, journal_head},
};

const MAX_CONTACTS: i64 = 4096;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddressBookScope {
    pub store_id: String,
    pub recovery_epoch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContactRecord {
    pub contact: Contact,
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddressBookPage {
    pub scope: AddressBookScope,
    pub contacts: Vec<ContactRecord>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddressBookDocument {
    pub schema_version: u32,
    pub contacts: Vec<Contact>,
}

/// Checks a contact against the currently chosen programming. A missing gateway is an error.
pub fn validate_contact(contact: &Contact, document: &StationDocument) -> Result<()> {
    crate::store::check_key(&contact.id)?;
    if contact.id.trim() != contact.id
        || contact.name.trim().is_empty()
        || contact.name.len() > 256
        || contact.callsign.as_ref().is_some_and(|callsign| callsign.len() > 128)
        || contact
            .name
            .chars()
            .chain(contact.callsign.iter().flat_map(|s| s.chars()))
            .any(char::is_control)
    {
        return Err(invalid(
            "contact needs a valid ID and a nonempty name; name/callsign are too long or contain control characters",
        ));
    }
    let target = match &contact.target {
        ContactTarget::Issi { issi } => legacy::CfgContactTarget::Issi(*issi),
        ContactTarget::External { gateway, number } => {
            crate::store::check_key(gateway)?;
            if number.len() > 128 {
                return Err(invalid("contact phone number is too long"));
            }
            legacy::CfgContactTarget::Phone {
                gateway: gateway.clone(),
                number: number.clone(),
            }
        }
    };
    let codeplug = legacy::CfgCodeplug {
        gateways: document
            .codeplug
            .gateways
            .iter()
            .map(|gateway| legacy::CfgGateway {
                id: gateway.id.clone(),
                name: gateway.name.clone(),
                gateway_issi: gateway.gateway_issi,
                prefix: gateway.prefix.clone(),
            })
            .collect(),
        contacts: vec![legacy::CfgContact {
            name: contact.name.clone(),
            callsign: contact.callsign.clone(),
            target,
            order: 0,
        }],
        ..Default::default()
    };
    codeplug.validate().map_err(invalid)
}

impl Store {
    pub fn address_book_scope(&self) -> AddressBookScope {
        AddressBookScope {
            store_id: self.binding.store_id.clone(),
            recovery_epoch: self.binding.recovery_epoch.clone(),
        }
    }

    fn check_address_book_scope(&self, scope: &AddressBookScope) -> Result<()> {
        if scope != &self.address_book_scope() {
            return Err(Error::ResyncRequired);
        }
        Ok(())
    }

    pub fn contact(&self, id: &str) -> Result<ContactRecord> {
        read_contact(&self.connection, id)
    }

    /// Pages are ordered by stable ID, not an editable display order.
    pub fn contacts_page(&self, scope: Option<&AddressBookScope>, after: Option<&str>, limit: u16) -> Result<AddressBookPage> {
        if limit == 0 || limit > 200 {
            return Err(invalid("contact page limit must be 1..=200"));
        }
        if let Some(scope) = scope {
            self.check_address_book_scope(scope)?;
        }
        if let Some(id) = after {
            crate::store::check_key(id)?;
            if scope.is_none() {
                return Err(invalid("contact page continuation needs its original store scope"));
            }
        }
        let mut contacts = self
            .connection
            .prepare("SELECT version,body FROM address_book WHERE deleted=0 AND id>? ORDER BY id LIMIT ?")?
            .query_map(params![after.unwrap_or(""), u32::from(limit) + 1], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|(version, body)| {
                Ok(ContactRecord {
                    contact: serde_json::from_str(&body)?,
                    version: u64::try_from(version).map_err(|_| invalid("invalid contact version"))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let more = contacts.len() > usize::from(limit);
        contacts.truncate(usize::from(limit));
        let next = if more {
            contacts.last().map(|record| record.contact.id.clone())
        } else {
            None
        };
        Ok(AddressBookPage {
            scope: self.address_book_scope(),
            contacts,
            next,
        })
    }

    /// Version zero creates an absent ID. Updates require the current returned version.
    pub fn save_contact(
        &mut self,
        scope: &AddressBookScope,
        expected_version: u64,
        contact: &Contact,
        document: &StationDocument,
    ) -> Result<ContactRecord> {
        self.check_address_book_scope(scope)?;
        validate_contact(contact, document)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let record = save_contact(&tx, expected_version, contact)?;
        tx.commit()?;
        Ok(record)
    }

    pub fn delete_contact(&mut self, scope: &AddressBookScope, id: &str, expected_version: u64) -> Result<u64> {
        self.check_address_book_scope(scope)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = read_contact(&tx, id)?;
        if current.version != expected_version {
            return Err(Error::Conflict);
        }
        tx.execute("DELETE FROM address_book WHERE id=?", [id])?;
        let version = contact_change(&tx, id, true)?;
        let operator: Option<(i64, String)> = tx
            .query_row("SELECT version,body FROM operator_state WHERE singleton=1", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        if let Some((operator_version, body)) = operator {
            let mut state: OperatorState = serde_json::from_str(&body)?;
            if state.selected_contact.as_deref() == Some(id) {
                state.selected_contact = None;
                let operator_version = operator_version
                    .checked_add(1)
                    .ok_or_else(|| invalid("operator version overflow"))?;
                tx.execute(
                    "UPDATE operator_state SET version=?,body=? WHERE singleton=1",
                    params![operator_version, serde_json::to_string(&state)?],
                )?;
                journal(
                    &tx,
                    "operator",
                    "operator",
                    u64::try_from(operator_version).map_err(|_| invalid("invalid operator version"))?,
                    false,
                )?;
            }
        }
        tx.commit()?;
        Ok(version)
    }

    pub fn export_address_book(&self) -> Result<AddressBookDocument> {
        let contacts = self
            .connection
            .prepare("SELECT body FROM address_book WHERE deleted=0 ORDER BY id LIMIT 4097")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|body| Ok(serde_json::from_str(&body)?))
            .collect::<Result<Vec<Contact>>>()?;
        if contacts.len() > MAX_CONTACTS as usize {
            return Err(Error::Quota("address book contacts"));
        }
        Ok(AddressBookDocument {
            schema_version: 1,
            contacts,
        })
    }

    /// Use this before operator updates or engine startup when a shared contact is selected.
    pub fn validate_operator_state(&self, state: &OperatorState, document: &StationDocument) -> Result<()> {
        crate::shared::validate_operator(state, document)?;
        if let Some(id) = &state.selected_contact {
            self.contact(id)?;
        }
        Ok(())
    }
}

fn integer(version: u64) -> Result<i64> {
    i64::try_from(version).map_err(|_| invalid("contact version is too large"))
}

fn read_contact(connection: &Connection, id: &str) -> Result<ContactRecord> {
    let (version, body): (i64, String) = connection
        .query_row("SELECT version,body FROM address_book WHERE id=? AND deleted=0", [id], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()?
        .ok_or(Error::NotFound)?;
    Ok(ContactRecord {
        contact: serde_json::from_str(&body)?,
        version: u64::try_from(version).map_err(|_| invalid("invalid contact version"))?,
    })
}

pub(crate) fn save_contact(connection: &Connection, expected: u64, contact: &Contact) -> Result<ContactRecord> {
    let current: Option<i64> = connection
        .query_row("SELECT version FROM address_book WHERE id=? AND deleted=0", [&contact.id], |row| {
            row.get(0)
        })
        .optional()?;
    if current != if expected == 0 { None } else { Some(integer(expected)?) } {
        return Err(Error::Conflict);
    }
    if current.is_none() {
        let count: i64 = connection.query_row("SELECT count(*) FROM address_book WHERE deleted=0", [], |row| row.get(0))?;
        if count >= MAX_CONTACTS {
            return Err(Error::Quota("address book contacts"));
        }
    }
    // Drop deletion rows written by older versions; the journal already records those removals.
    connection.execute("DELETE FROM address_book WHERE deleted=1", [])?;
    let version = contact_change(connection, &contact.id, false)?;
    connection.execute(
        "INSERT INTO address_book(id,version,body,deleted) VALUES(?,?,?,0)
        ON CONFLICT(id) DO UPDATE SET version=excluded.version,body=excluded.body,deleted=0",
        params![contact.id, integer(version)?, serde_json::to_string(contact)?],
    )?;
    Ok(ContactRecord {
        contact: contact.clone(),
        version,
    })
}

fn contact_change(connection: &Connection, id: &str, deleted: bool) -> Result<u64> {
    let next = journal_head(connection)?
        .checked_add(1)
        .ok_or_else(|| invalid("contact version overflow"))?;
    let version = u64::try_from(next).map_err(|_| invalid("invalid contact journal sequence"))?;
    journal(connection, "contact", id, version, deleted)?;
    Ok(version)
}

/// Migration only: a conflicting shared row is never overwritten by an old codeplug.
pub(crate) fn seed_contacts(connection: &Connection, contacts: &[Contact], document: &StationDocument) -> Result<usize> {
    let mut ids = std::collections::HashSet::new();
    let mut inserted = 0;
    for contact in contacts {
        if !ids.insert(&contact.id) {
            return Err(invalid(format!("duplicate saved contact ID '{}'", contact.id)));
        }
        validate_contact(contact, document)?;
        let existing: Option<(i64, Option<String>, bool)> = connection
            .query_row("SELECT version,body,deleted FROM address_book WHERE id=?", [&contact.id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?;
        if let Some((_, body, deleted)) = existing {
            if deleted || body.as_deref().map(serde_json::from_str::<Contact>).transpose()?.as_ref() != Some(contact) {
                return Err(invalid(format!(
                    "address book conflict for saved contact ID '{}'; existing row was not changed",
                    contact.id
                )));
            }
        } else {
            save_contact(connection, 0, contact)?;
            inserted += 1;
        }
    }
    Ok(inserted)
}

use tetra_station::{
    AddressBookDocument, Error, Store, TargetProfile, compile, import_legacy, materialize_with_intent,
    model::{Contact, ContactTarget, Gateway, StationDocument},
    shared::{Entity, OperatorState},
};

fn document() -> StationDocument {
    let mut document = import_legacy(include_str!("../../../example_config/config-offline.toml"))
        .unwrap()
        .document;
    document.codeplug.gateways.push(Gateway {
        id: "office".into(),
        name: "Office".into(),
        order: 0,
        gateway_issi: 100,
        prefix: Some("9".into()),
    });
    document
}

fn contact(id: &str) -> Contact {
    Contact {
        id: id.into(),
        name: format!("Contact {id}"),
        callsign: None,
        target: ContactTarget::Issi { issi: 42 },
    }
}

fn setup() -> (tempfile::TempDir, Store) {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::initialize(
        &directory.path().join("station.db"),
        &directory.path().join("binding"),
        &document(),
        &TargetProfile::default(),
    )
    .unwrap();
    (directory, store)
}

#[test]
fn contact_edits_use_row_versions_without_saving_or_applying_radio_programming() {
    let (_directory, mut store) = setup();
    let heads = store.heads().unwrap();
    let scope = store.address_book_scope();
    let settings = compile(&document(), &TargetProfile::default()).unwrap().engine_settings;
    let cursor = store.sync_status().unwrap().head;
    let created = store.save_contact(&scope, 0, &contact("a"), &document()).unwrap();
    assert_eq!(created.version, 1);
    assert!(matches!(
        store.save_contact(&scope, 0, &contact("a"), &document()),
        Err(Error::Conflict)
    ));
    let mut changed = created.contact.clone();
    changed.name = "Renamed".into();
    let updated = store.save_contact(&scope, created.version, &changed, &document()).unwrap();
    assert_eq!(updated.version, 2);
    assert!(matches!(
        store.save_contact(&scope, created.version, &changed, &document()),
        Err(Error::Conflict)
    ));
    assert_eq!(store.contact("a").unwrap(), updated);
    assert_eq!(store.heads().unwrap().saved, heads.saved);
    assert_eq!(store.heads().unwrap().boot_selected, heads.boot_selected);
    assert!(store.applying().unwrap().is_none());
    assert_eq!(store.compiled_revision(&heads.saved).unwrap().engine_settings, settings);
    let changes = store.changes(&cursor, 10).unwrap();
    assert_eq!(changes.entries.len(), 2);
    assert!(
        changes
            .entries
            .iter()
            .all(|change| change.entity == Entity::Contact && !change.deleted)
    );
    assert!(
        !serde_json::to_string(&store.read_revision(&heads.saved).unwrap())
            .unwrap()
            .contains("\"contacts\"")
    );
}

#[test]
fn invalid_contact_or_missing_selection_is_rejected_without_changing_shared_state() {
    let (_directory, mut store) = setup();
    let scope = store.address_book_scope();
    let cursor = store.sync_status().unwrap().head;
    let mut invalid = contact("invalid");
    invalid.target = ContactTarget::Issi { issi: 0 };
    assert!(matches!(
        store.save_contact(&scope, 0, &invalid, &document()),
        Err(Error::Validation(_))
    ));
    invalid.target = ContactTarget::External {
        gateway: "missing".into(),
        number: "1234".into(),
    };
    assert!(store.save_contact(&scope, 0, &invalid, &document()).is_err());
    invalid.target = ContactTarget::External {
        gateway: "office".into(),
        number: format!("{}1", " ".repeat(128)),
    };
    assert!(store.save_contact(&scope, 0, &invalid, &document()).is_err());
    let missing = OperatorState {
        selected_contact: Some("missing".into()),
        ..Default::default()
    };
    assert!(matches!(store.validate_operator_state(&missing, &document()), Err(Error::NotFound)));
    assert!(store.update_operator(0, &missing, &document()).is_err());
    assert_eq!(store.operator_state().unwrap().version, 0);
    assert_eq!(store.sync_status().unwrap().head, cursor);
    assert!(store.contacts_page(None, None, 10).unwrap().contacts.is_empty());
}

#[test]
fn list_is_bounded_by_stable_id_and_contact_dto_has_no_display_order() {
    let (_directory, mut store) = setup();
    let scope = store.address_book_scope();
    for id in ["c", "a", "b"] {
        store.save_contact(&scope, 0, &contact(id), &document()).unwrap();
    }
    let first = store.contacts_page(None, None, 2).unwrap();
    assert_eq!(
        first.contacts.iter().map(|record| record.contact.id.as_str()).collect::<Vec<_>>(),
        vec!["a", "b"]
    );
    assert_eq!(first.next.as_deref(), Some("b"));
    let last = store.contacts_page(Some(&first.scope), first.next.as_deref(), 2).unwrap();
    assert_eq!(last.contacts[0].contact.id, "c");
    assert!(last.next.is_none());
    assert!(store.contacts_page(None, Some("a"), 2).is_err());
    assert!(store.contacts_page(None, None, 0).is_err());
    assert!(store.contacts_page(None, None, 201).is_err());
    let mut value = serde_json::to_value(contact("with-order")).unwrap();
    value["order"] = 10.into();
    assert!(serde_json::from_value::<Contact>(value).is_err());
    let export = store.export_address_book().unwrap();
    assert_eq!(export.schema_version, 1);
    assert_eq!(export.contacts.len(), 3);
    let roundtrip: AddressBookDocument = serde_json::from_str(&serde_json::to_string(&export).unwrap()).unwrap();
    assert_eq!(roundtrip.contacts, export.contacts);
}

#[test]
fn deleting_the_selected_contact_clears_only_that_choice_in_the_same_commit() {
    let (_directory, mut store) = setup();
    let scope = store.address_book_scope();
    let created = store.save_contact(&scope, 0, &contact("selected"), &document()).unwrap();
    let programmed = import_legacy(include_str!("../../../example_config/config-ms.toml"))
        .unwrap()
        .document;
    let state = OperatorState {
        selected_contact: Some("selected".into()),
        manual_talkgroups: vec![programmed.codeplug.talkgroups[0].id.clone()],
        enabled_scanlists: programmed
            .codeplug
            .scanlists
            .iter()
            .take(1)
            .map(|scanlist| scanlist.id.clone())
            .collect(),
        ..Default::default()
    };
    let operator = store.update_operator(0, &state, &programmed).unwrap();
    let cursor = store.sync_status().unwrap().head;
    let version = store.delete_contact(&scope, "selected", created.version).unwrap();
    assert!(version > created.version);
    assert!(matches!(store.contact("selected"), Err(Error::NotFound)));
    let cleared = store.operator_state().unwrap();
    assert_eq!(cleared.version, operator.version + 1);
    assert_eq!(
        cleared.state,
        OperatorState {
            selected_contact: None,
            ..state
        }
    );
    let changes = store.changes(&cursor, 10).unwrap();
    assert_eq!(changes.entries.len(), 2);
    assert!(changes.entries.iter().any(|entry| entry.entity == Entity::Contact
        && entry.deleted
        && entry.version == version
        && entry.version == entry.sequence as u64));
    assert!(
        changes
            .entries
            .iter()
            .any(|entry| entry.entity == Entity::Operator && entry.version == cleared.version)
    );
    let recreated = store.save_contact(&scope, 0, &contact("selected"), &document()).unwrap();
    assert!(recreated.version > version);
    assert!(matches!(
        store.save_contact(&scope, created.version, &contact("selected"), &document()),
        Err(Error::Conflict)
    ));
    assert!(matches!(
        store.delete_contact(&scope, "selected", created.version),
        Err(Error::Conflict)
    ));
    assert_eq!(store.contact("selected").unwrap(), recreated);
}

#[test]
fn missing_external_route_does_not_block_radio_start_or_retarget_the_contact() {
    let (_directory, mut store) = setup();
    let scope = store.address_book_scope();
    let mut external = contact("phone");
    external.target = ContactTarget::External {
        gateway: "office".into(),
        number: "1234".into(),
    };
    store.save_contact(&scope, 0, &external, &document()).unwrap();
    let state = OperatorState {
        selected_contact: Some("phone".into()),
        ..Default::default()
    };
    let operator = store.update_operator(0, &state, &document()).unwrap();
    let mut without_gateway = document();
    without_gateway.codeplug.gateways.clear();
    store.validate_operator_state(&state, &without_gateway).unwrap();
    let hardware = tetra_station::model::DeviceConfig {
        backend: tetra_station::model::PhyBackend::None,
        soapysdr: None,
    };
    materialize_with_intent(&without_gateway, &TargetProfile::default(), &hardware, &state).unwrap();
    assert!(tetra_station::address_book::validate_contact(&store.contact("phone").unwrap().contact, &without_gateway).is_err());
    assert_eq!(store.contact("phone").unwrap().contact, external);
    let unchanged = store.update_operator(operator.version, &state, &without_gateway).unwrap();
    let cleared = store
        .update_operator(unchanged.version, &OperatorState::default(), &without_gateway)
        .unwrap();
    assert!(store.update_operator(cleared.version, &state, &without_gateway).is_err());
}

#[test]
fn restore_preserves_address_book_but_rejects_all_writes_from_the_old_scope() {
    let (directory, mut store) = setup();
    let old_scope = store.address_book_scope();
    let created = store.save_contact(&old_scope, 0, &contact("a"), &document()).unwrap();
    let backup = directory.path().join("backup.db");
    store.backup(&backup).unwrap();
    let mut later = contact("a");
    later.name = "After backup".into();
    store.save_contact(&old_scope, created.version, &later, &document()).unwrap();
    drop(store);
    let mut restored = Store::restore(&directory.path().join("station.db"), &directory.path().join("binding"), &backup).unwrap();
    assert_eq!(restored.contact("a").unwrap(), created);
    assert!(matches!(
        restored.save_contact(&old_scope, created.version, &later, &document()),
        Err(Error::ResyncRequired)
    ));
    assert!(matches!(
        restored.delete_contact(&old_scope, "a", created.version),
        Err(Error::ResyncRequired)
    ));
    assert!(matches!(
        restored.save_contact(&old_scope, 0, &contact("new"), &document()),
        Err(Error::ResyncRequired)
    ));
    assert!(matches!(
        restored.contacts_page(Some(&old_scope), None, 10),
        Err(Error::ResyncRequired)
    ));
    let fresh = restored.address_book_scope();
    restored.save_contact(&fresh, created.version, &later, &document()).unwrap();
}

#[test]
fn programming_rollback_and_old_imports_do_not_overwrite_the_shared_book() {
    let (_directory, mut store) = setup();
    let original = store.heads().unwrap().saved;
    let scope = store.address_book_scope();
    let created = store.save_contact(&scope, 0, &contact("a"), &document()).unwrap();
    let mut changed_programming = document();
    changed_programming.subscriber.issi += 1;
    let newer = store
        .commit(&original, &changed_programming, &TargetProfile::default(), "programming-only")
        .unwrap();
    let old_document = store.read_revision(&original).unwrap();
    store.commit(&newer, &old_document, &TargetProfile::default(), "rollback").unwrap();
    assert_eq!(store.contact("a").unwrap(), created);
    let mut old_json = serde_json::to_value(document()).unwrap();
    old_json["codeplug"]["contacts"] =
        serde_json::json!([{"id":"imported","name":"Imported","callsign":null,"order":9,"target":{"kind":"issi","issi":100}}]);
    let imported = tetra_station::import_document(&old_json.to_string()).unwrap();
    assert_eq!(imported.contacts[0].id, "imported");
    assert!(matches!(store.contact("imported"), Err(Error::NotFound)));
    assert!(!serde_json::to_string(&imported.document).unwrap().contains("\"contacts\""));
    let portable = serde_json::json!({"schema_version":2,"codeplug":old_json["codeplug"]});
    let imported_portable = tetra_station::import_codeplug(&portable.to_string()).unwrap();
    assert_eq!(imported_portable.contacts, imported.contacts);
}

#[test]
fn older_deletion_rows_are_reclaimed_and_recreated_ids_do_not_accept_old_updates() {
    let (directory, mut store) = setup();
    let scope = store.address_book_scope();
    let first = store.save_contact(&scope, 0, &contact("legacy"), &document()).unwrap();
    let deleted = store.delete_contact(&scope, "legacy", first.version).unwrap();
    drop(store);
    let database = directory.path().join("station.db");
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute(
            "INSERT INTO address_book(id,version,body,deleted) VALUES(?,?,NULL,1)",
            rusqlite::params!["legacy", i64::try_from(deleted).unwrap()],
        )
        .unwrap();
    drop(connection);
    let mut store = Store::open(&database, &directory.path().join("binding")).unwrap();
    let recreated = store.save_contact(&scope, 0, &contact("legacy"), &document()).unwrap();
    assert!(recreated.version > deleted);
    assert!(matches!(
        store.save_contact(&scope, first.version, &contact("legacy"), &document()),
        Err(Error::Conflict)
    ));
    drop(store);
    let connection = rusqlite::Connection::open(&database).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM address_book WHERE deleted=1", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT count(*) FROM address_book", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}

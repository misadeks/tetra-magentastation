//! Host-side station authority. Never call storage or compilation from RF processing.
//!
//! Programming has three independent durable heads: saved, boot-selected and last-good.
//! A live engine acknowledgement is host RAM, not a persisted readiness flag.
//! See the crate README for provisioning, custody, recovery and integration contracts.

pub mod address_book;
pub mod bootstrap;
pub mod compiler;
pub mod model;
mod programming;
pub mod radio_key;
pub mod shared;
mod shared_sql;
pub mod store;

pub use address_book::{AddressBookDocument, AddressBookPage, AddressBookScope, ContactRecord};
pub use compiler::{
    CompiledStation, EffectiveStation, ImportResult, LegacyExport, NetworkDuplex, PortableImportResult, TargetProfile, compile,
    export_legacy, host_device_toml, import_codeplug, import_document, import_legacy, materialize_engine, materialize_with_intent,
    migrate_codeplug_v1, migrate_document_v1, resolve_startup,
};
pub use model::StationDocument;
pub use store::{Heads, RevisionToken, Store, StoreBinding};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid station document: {0}")]
    Validation(String),
    #[error("saved revision or record version changed")]
    Conflict,
    #[error("store is missing; explicit initialization or recovery is required")]
    MissingStore,
    #[error("store identity, recovery epoch or external binding does not match")]
    BindingMismatch,
    #[error("incomplete provisioning; explicitly finalize or recover the pending binding")]
    ProvisioningPending,
    #[error("unsupported database schema {0}")]
    Schema(i64),
    #[error("record not found")]
    NotFound,
    #[error("operation is too late for host custody cancellation")]
    TooLate,
    #[error("cursor expired or belongs to a different store/recovery epoch; resnapshot required")]
    ResyncRequired,
    #[error("bounded storage quota exceeded: {0}")]
    Quota(&'static str),
    #[error("I/O operation failed")]
    Io(#[from] std::io::Error),
    #[error("SQLite operation failed: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("invalid JSON document")]
    Json(#[from] serde_json::Error),
    #[error("invalid TOML document")]
    Toml(#[from] toml::de::Error),
    #[error("TOML encoding failed")]
    TomlEncode(#[from] toml::ser::Error),
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Validation(message.into())
}

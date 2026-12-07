//! MongoDB Full Event Sourcing for `dtf-seedworks`.
//!
//! The event collection uses the .NET `DomainEventEntry`/`DomainEventDocument`
//! PascalCase fields. Value objects are persisted with
//! `JsonEnvelopeValueObjectSerializer`; aggregate snapshots are deliberately
//! not implemented.
//!
//! The driver is pinned to 2.8.2 because the latest releases require Rust 1.88,
//! while 3.x mandates a TLS backend, incompatible with this workspace's Rust
//! 1.85 MSRV and plain-connection configuration. Default features are disabled and
//! only Tokio plus BSON UUID/chrono integration are enabled. See README for the
//! upstream 2.x transitive rustls/ring limitation.

mod document;
mod error;
mod indexes;
mod options;
mod store;

pub use document::DomainEventDocument;
pub use dtf_commandrepo_core::{
    DomainEventEntry, EventMappingError, EventRecordStore, EventSourcedAnemicModelRepository,
    EventStreamRehydrator,
};
pub use error::{duplicate_key_kind, DuplicateKeyKind, MongoError};
pub use indexes::event_index_models;
pub use options::MongoEventStoreOptions;
pub use store::MongoEventStore;

/// MongoDB-backed full event-sourcing anemic-model repository.
pub type MongoAnemicModelRepository<BC, M> =
    EventSourcedAnemicModelRepository<BC, M, MongoEventStore<BC>>;

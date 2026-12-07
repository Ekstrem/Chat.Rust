//! PostgreSQL Event Store for `dtf-seedworks`.
//!
//! The physical schema is compatible with the .NET
//! `CommandRepository.Postgres` PascalCase names. All runtime queries use
//! dynamic `sqlx::query`/`query_as`; no compile-time database is required.
//!
//! # Version compatibility
//!
//! .NET storage writes `DomainEventEntry.Version = command.version`, which is
//! the **resulting** aggregate version. `DomainEventData.version` (the acted-on
//! version) is not present in `DomainEventEntry` and is therefore lost after
//! persistence. This crate checks the acted-on version during append, but a
//! loaded event necessarily contains the resulting version in both
//! `DomainEventData.version` and `DomainEventData.command.version`. Do not use
//! the former as the original concurrency token after a round trip.

mod rebuild;
mod repository;
mod store;

pub use dtf_commandrepo_core::{
    DomainEventEntry, EventMappingError, EventRecordStore, EventSourcedAnemicModelRepository,
    EventStreamRehydrator,
};
pub use rebuild::{
    EventProjector, PostgresRebuildService, DEFAULT_REBUILD_BATCH_SIZE, MAX_REBUILD_BATCH_SIZE,
};
pub use repository::PostgresAnemicModelRepository;
pub use store::{migrate, PostgresEventStore};

/// Baseline schema migration, also usable by an external migration runner.
pub const MIGRATION_SQL: &str = include_str!("../migrations/0001_init.sql");

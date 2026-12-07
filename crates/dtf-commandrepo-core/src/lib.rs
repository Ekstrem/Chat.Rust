//! Storage-neutral primitives for Full Event Sourcing command repositories.
//!
//! [`DomainEventEntry`] is the common .NET-compatible persisted record.
//! [`EventRecordStore`] isolates storage access, while
//! [`EventSourcedAnemicModelRepository`] supplies ordered replay and historical
//! state lookup for any storage adapter implementing that port.
//!
//! # .NET compatibility
//!
//! .NET stores the resulting `command.version` in `DomainEventEntry.Version`.
//! The acted-on aggregate version and the event reason are not fields of that
//! record. Consequently [`DomainEventEntry::to_event`] uses the resulting
//! version in both version positions and restores an empty reason.

mod entry;
mod repository;

pub use entry::{DomainEventEntry, EventMappingError};
pub use repository::{EventRecordStore, EventSourcedAnemicModelRepository, EventStreamRehydrator};

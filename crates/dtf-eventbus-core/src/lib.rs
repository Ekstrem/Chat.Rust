//! Transport-neutral domain-event envelope shared by Kafka and PostgreSQL Outbox.
//!
//! The shape matches DigiTFactory .NET: flat camelCase fields and a string-valued
//! raw VO dictionary. Contexts explicitly register dictionary keys and types.

mod envelope;

pub use envelope::{DomainEventEnvelope, EventMappingError};

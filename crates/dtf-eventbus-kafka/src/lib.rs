//! Kafka transport for DigiTFactory domain events.
//!
//! The wire contract matches `DigiTFactory.Libraries.EventBus.Kafka`: a flat
//! camelCase envelope whose `changedValueObjectsJson` property is a string
//! containing the legacy raw value-object dictionary. The transport uses the
//! pure-Rust `rskafka` client without its default compression/TLS features.
//!
//! # Consumer-group limitation
//!
//! `rskafka 0.6` exposes partition produce/fetch/list-offset operations, but no
//! JoinGroup/SyncGroup/OffsetCommit API. Consequently this crate performs real
//! per-partition Kafka fetches, but does **not** implement group membership,
//! partition assignment/rebalancing, or broker-side offset commits. The
//! configured group id and next offset are passed to [`KafkaOffsetStore`]. The
//! default [`InMemoryKafkaOffsetStore`] is process-local; supply a persistent
//! implementation when needed. Even a persistent store does not add consumer
//! group assignment: every running bus fetches every currently known partition.
//!
//! Durable handlers are awaited in subscription order. The next offset is
//! stored only after all durable handlers succeed; projection handlers are then
//! spawned and their failures are logged. Call [`KafkaEventBus::shutdown`] to
//! stop fetches and drain projections gracefully.

mod kafka;
mod options;

pub use dtf_eventbus_core::{DomainEventEnvelope, EventMappingError};
pub use kafka::{InMemoryKafkaOffsetStore, KafkaEventBus, KafkaOffsetStore};
pub use options::{topic_name_for, AutoOffsetReset, KafkaEventBusOptions};

#[cfg(test)]
mod tests;

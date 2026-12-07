//! PostgreSQL transactional outbox for DigiTFactory domain events.
//!
//! The table layout follows `DigiTFactory.Libraries.EventBus.Postgres`, while
//! dispatch follows the Rust SeedWorks handler roles. Durable handlers run
//! sequentially while their rows are locked. `processed_at` is committed only
//! after every durable handler in the batch succeeds; projections are spawned
//! in tracked Tokio tasks only after that commit. Any decode or durable-handler
//! error rolls the transaction back, so delivery is at least once and durable
//! side effects must be idempotent.
//!
//! The bounded-context wire value is always checked against
//! `BC::description().context_name`, never against a CLR or Rust type name.
//! Runtime sqlx queries need neither `DATABASE_URL` nor compile-time metadata.
//! The sqlx dependency deliberately enables `runtime-tokio` without a TLS
//! backend; an application may enable its preferred sqlx TLS feature itself.

mod options;
mod postgres;

pub use dtf_eventbus_core::{DomainEventEnvelope, EventMappingError};
pub use options::PostgresEventBusOptions;
pub use postgres::PostgresEventBus;

#[cfg(test)]
mod tests;

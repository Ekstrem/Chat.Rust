//! Reusable asynchronous ScyllaDB persistence for seedworks read models.
//!
//! The crate deliberately does not generate CQL from Rust type names. Each
//! bounded context supplies a [`ScyllaReadModelMapper`] containing its CQL and
//! row mapping, while [`ScyllaReadRepositoryUnified`] adapts that mapper to the
//! seedworks [`ReadRepository`](dtf_seedworks::ReadRepository) and
//! [`ReadModelStore`](dtf_seedworks::ReadModelStore) contracts.
//!
//! `new` establishes one [`Session`](scylla::client::session::Session), selects the configured
//! keyspace, and shares that session through `Arc` across repository clones.
//! The official `scylla` crate is used with default features disabled: no TLS
//! or authentication is configured by this crate.

mod config;
mod error;
mod mapper;
mod repository;

pub use config::ScyllaReadStoreConfig;
pub use error::{map_scylla_connection_error, map_scylla_error};
pub use mapper::ScyllaReadModelMapper;
pub use repository::ScyllaReadRepositoryUnified;

#[cfg(test)]
mod tests;

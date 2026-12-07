//! Reusable PostgreSQL persistence for seedworks read models.
//!
//! The crate deliberately does not generate SQL from Rust type names. Each
//! bounded context supplies a [`PostgresReadModelMapper`] containing its SQL and
//! row mapping, while the repository types only adapt that mapper to the
//! seedworks [`ReadRepository`](dtf_seedworks::ReadRepository) and
//! [`ReadModelStore`](dtf_seedworks::ReadModelStore) contracts.

mod adapter;
mod error;
mod mapper;
mod repository;

pub use error::map_sqlx_error;
pub use mapper::PostgresReadModelMapper;
pub use repository::{
    PostgresReadModelStore, PostgresReadRepository, PostgresReadRepositoryUnified,
};

#[cfg(test)]
mod tests;

//! Reusable Redis persistence for seedworks read models.
//!
//! The crate deliberately does not infer key schemas or serialization formats
//! from Rust types. Each bounded context supplies a [`RedisReadModelCodec`],
//! while [`RedisReadRepositoryUnified`] adapts it to the seedworks
//! [`ReadRepository`](dtf_seedworks::ReadRepository) and
//! [`ReadModelStore`](dtf_seedworks::ReadModelStore) contracts.
//!
//! Redis connections use the Tokio runtime. TLS features are not enabled by
//! this crate; an application that needs TLS can select them in its own
//! dependency graph.

mod codec;
mod config;
mod error;
mod repository;

pub use codec::RedisReadModelCodec;
pub use config::RedisReadStoreConfig;
pub use error::{map_redis_connection_error, map_redis_error};
pub use repository::RedisReadRepositoryUnified;

#[cfg(test)]
mod tests;

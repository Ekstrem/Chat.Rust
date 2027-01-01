//! AccessControl event mapping, replay and projection support.

mod event_serializer;
pub mod legacy_grants;
mod postgres_event_store;
mod postgres_projection;
mod postgres_read;
mod projection;
mod recovery;

pub use event_serializer::AccessEventSerializer;
pub use postgres_event_store::{
    AccessEventStreamRehydrator, PostgresAccessControlStore, PostgresAccessEventStoreHandler,
};
pub use postgres_projection::{PostgresAccessEventHandler, PostgresAccessProjectionWriter};
pub use postgres_read::PostgresAccessReadStore;
pub use projection::AccessProjectionWriter;

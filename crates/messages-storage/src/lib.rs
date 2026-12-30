//! Chat persistence and projections. InMemory is the deterministic Single-profile
//! implementation; PostgreSQL adapters reuse the same pure projection mapping.

mod access_grpc;
mod access_http;
mod in_memory;
mod integration_log;
mod postgres_diagnostics;
mod postgres_event_store;
mod postgres_projection;
mod postgres_read;
mod projection;

pub use access_grpc::{AccessGrpcConfigError, GrpcAccessVerdictClient};
pub use access_http::{AccessHttpConfigError, HttpAccessVerdictClient};
pub use in_memory::{InMemoryChatStore, MessageEventHandler, MessageEventStoreHandler};
pub use integration_log::{
    AddressedIntegrationEvent, IntegrationEventEntry, IntegrationEventHub, IntegrationEventLog,
    IntegrationSubscription, StoredIntegrationEvent,
};
pub use postgres_event_store::{
    MessageEventStreamRehydrator, PostgresChatStore, PostgresMessageEventStoreHandler,
};
pub use postgres_projection::{PostgresMessageEventHandler, PostgresMessageProjectionWriter};
pub use postgres_read::{
    PostgresChatReadStore, PostgresInboxMapper, PostgresLastReadMapper, PostgresMessageMapper,
};
pub use projection::{
    apply_event, build_inbox_rows, build_message, matches_addressee, search_matches,
};

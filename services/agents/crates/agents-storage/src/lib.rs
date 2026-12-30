//! Agents event mapping, reservations, registry journal and PostgreSQL projection.

mod event_serializer;
mod hub;
mod postgres_event_store;
mod postgres_projection;
mod postgres_read;
mod projection;
mod recovery;
mod registry;
mod reservation;

pub use event_serializer::AgentEventSerializer;
pub use hub::RegistryEventHub;
pub use postgres_event_store::{
    AgentEventStreamRehydrator, PostgresAgentEventStoreHandler, PostgresAgentsStore,
};
pub use postgres_projection::{PostgresAgentEventHandler, PostgresAgentProjectionWriter};
pub use postgres_read::{BindingChange, PostgresAgentsReadStore};
pub use projection::AgentProjectionWriter;
pub use registry::{AgentRegistryFactory, RegistryEventLog, RegistryStoredEvent};
pub use reservation::{AgentSessionReservation, AgentSessionReservationStore};

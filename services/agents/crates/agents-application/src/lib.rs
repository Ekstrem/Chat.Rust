//! Agents command and query application services.

mod commands;
mod queries;

pub use commands::{
    AgentCommand, AgentCommands, DeregisterCommand, RegisterCommand, RemoveCommand,
};
pub use queries::AgentQueries;

use std::sync::Arc;

use agents_domain::Agents;
use agents_domain_services::AggregateProvider;
use agents_storage::PostgresAgentsStore;
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{EventBusConsumer, RepositoryError};

#[derive(Clone)]
pub struct AgentServices {
    pub commands: AgentCommands,
    pub queries: AgentQueries,
}

impl AgentServices {
    pub async fn build(store: Arc<PostgresAgentsStore>) -> Result<Self, RepositoryError> {
        store.migrate().await?;
        let bus = Arc::new(InMemoryEventBus::<Agents>::new());
        bus.subscribe(Arc::new(store.durable_handler()))
            .await
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;
        bus.subscribe(Arc::new(store.projection_handler()))
            .await
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;

        let provider = Arc::new(AggregateProvider::new(store.repository(), bus));
        let commands = AgentCommands::new(
            provider,
            store.repository(),
            store.reservations(),
            store.read_store().clone(),
        );
        let queries = AgentQueries::new(store.read_store().clone());
        Ok(Self { commands, queries })
    }
}

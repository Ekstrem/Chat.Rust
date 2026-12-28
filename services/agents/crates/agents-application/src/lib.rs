//! Agents command and query application services.

mod commands;
mod queries;
mod recipient_status;

pub use commands::{
    AgentCommand, AgentCommands, DeregisterCommand, RegisterCommand, RemoveCommand,
};
pub use queries::AgentQueries;
pub use recipient_status::{
    RecipientAccess, RecipientAccessOutcome, RecipientQueryError, RecipientRegistry,
    RecipientStatusError, RecipientStatusHandler, RecipientTarget, SenderIdentity,
    UnavailableRecipientAccess,
};

use std::sync::Arc;

use agents_domain::{Agents, AgentsContractMode};
use agents_domain_services::AggregateProvider;
use agents_storage::{PostgresAgentsStore, RegistryEventHub, RegistryEventLog};
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{EventBusConsumer, RepositoryError};

#[derive(Clone)]
pub struct AgentServices {
    pub commands: AgentCommands,
    pub queries: AgentQueries,
    pub registry: RegistryEventLog,
    pub registry_hub: RegistryEventHub,
}

impl AgentServices {
    pub async fn build(store: Arc<PostgresAgentsStore>) -> Result<Self, RepositoryError> {
        Self::build_with_mode(store, AgentsContractMode::Split).await
    }

    pub async fn build_with_mode(
        store: Arc<PostgresAgentsStore>,
        mode: AgentsContractMode,
    ) -> Result<Self, RepositoryError> {
        store.migrate().await?;
        let bus = Arc::new(InMemoryEventBus::<Agents>::new());
        bus.subscribe(Arc::new(store.durable_handler()))
            .await
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;
        bus.subscribe(Arc::new(store.projection_handler()))
            .await
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;

        let provider = Arc::new(AggregateProvider::new(store.repository(), bus, mode));
        let commands = AgentCommands::new(
            provider,
            store.repository(),
            store.reservations(),
            store.read_store().clone(),
        );
        let queries = AgentQueries::new(store.read_store().clone());
        let registry = store.registry();
        let registry_hub = store.registry_hub();
        Ok(Self {
            commands,
            queries,
            registry,
            registry_hub,
        })
    }
}

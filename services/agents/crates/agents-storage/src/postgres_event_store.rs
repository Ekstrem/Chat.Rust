use std::sync::Arc;

use agents_domain::{AgentAnemicModel, Agents, SessionBinding};
use agents_domain_services::agents_value_object_serializer;
use async_trait::async_trait;
use dtf_commandrepo_postgres::{
    DomainEventEntry, EventStreamRehydrator, PostgresAnemicModelRepository, PostgresEventStore,
    PostgresRebuildService,
};
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};

use crate::{
    AgentEventSerializer, AgentRegistryFactory, AgentSessionReservationStore,
    PostgresAgentEventHandler, PostgresAgentProjectionWriter, PostgresAgentsReadStore,
    RegistryEventHub, RegistryEventLog,
};

pub struct AgentEventStreamRehydrator {
    serializer: JsonEnvelopeValueObjectSerializer,
}

impl AgentEventStreamRehydrator {
    pub fn new(serializer: JsonEnvelopeValueObjectSerializer) -> Self {
        Self { serializer }
    }
}

impl EventStreamRehydrator<Agents, AgentAnemicModel> for AgentEventStreamRehydrator {
    fn rehydrate(
        &self,
        entries: &[DomainEventEntry],
    ) -> Result<Vec<AgentAnemicModel>, RepositoryError> {
        AgentEventSerializer::rehydrate_states(entries, &self.serializer)
            .map_err(|error| RepositoryError::Failure(format!("rehydrate Agent: {error}")))
    }
}

pub struct PostgresAgentEventStoreHandler {
    store: PostgresEventStore<Agents>,
    serializer: JsonEnvelopeValueObjectSerializer,
    registry: RegistryEventLog,
}

impl PostgresAgentEventStoreHandler {
    pub fn new(
        store: PostgresEventStore<Agents>,
        serializer: JsonEnvelopeValueObjectSerializer,
        registry: RegistryEventLog,
    ) -> Self {
        Self {
            store,
            serializer,
            registry,
        }
    }

    async fn append_registry(
        &self,
        event: &DomainEventData<Agents>,
    ) -> Result<(), EventHandlerError> {
        let entry = DomainEventEntry::from_event(event, &self.serializer)
            .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
        let registry_event = if event.command.command_name == "RegisterSession"
            && event.changed_value_objects.contains_key("SessionBinding")
        {
            let mut product = None;
            if !event.changed_value_objects.contains_key("Root") {
                if let Some(binding) = event
                    .changed_value_objects
                    .get("SessionBinding")
                    .and_then(|value| value.downcast_ref::<SessionBinding>())
                {
                    product = self
                        .registry
                        .find_product_by_reserved_session(
                            &event.command.subject_name,
                            &binding.session_id,
                        )
                        .await
                        .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
                }
                if product.is_none() {
                    product = self
                        .registry
                        .find_product_by_agent_id(event.id)
                        .await
                        .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
                }
            }
            AgentRegistryFactory::from_entry(&entry, &self.serializer, product.as_deref())
                .map_err(|error| EventHandlerError::Failure(error.to_string()))?
        } else if event.command.command_name == "DeregisterSession" {
            let product = self
                .registry
                .find_product_by_agent_id(event.id)
                .await
                .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
            product
                .as_deref()
                .filter(|product| !product.trim().is_empty())
                .and_then(|product| AgentRegistryFactory::from_deregister(&entry, product))
        } else {
            None
        };
        if let Some(registry_event) = registry_event {
            self.registry
                .append(&registry_event)
                .await
                .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
        }
        Ok(())
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Agents> for PostgresAgentEventStoreHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }
    async fn handle(&self, event: Arc<DomainEventData<Agents>>) -> Result<(), EventHandlerError> {
        self.store
            .save(&event)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
        self.append_registry(&event).await
    }
}

pub struct PostgresAgentsStore {
    event_store: PostgresEventStore<Agents>,
    read_store: PostgresAgentsReadStore,
    serializer: JsonEnvelopeValueObjectSerializer,
    registry_hub: RegistryEventHub,
}

impl PostgresAgentsStore {
    pub fn new(command_pool: sqlx::PgPool, read_pool: sqlx::PgPool) -> Self {
        let serializer = agents_value_object_serializer();
        Self {
            event_store: PostgresEventStore::new(command_pool, serializer.clone()),
            read_store: PostgresAgentsReadStore::new(read_pool),
            serializer,
            registry_hub: RegistryEventHub::new(256),
        }
    }

    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let (command_pool, read_pool) =
            tokio::try_join!(sqlx::PgPool::connect(url), sqlx::PgPool::connect(url))?;
        Ok(Self::new(command_pool, read_pool))
    }

    pub async fn migrate(&self) -> Result<(), RepositoryError> {
        self.event_store.run_migrations().await?;
        self.read_store.migrate().await
    }

    pub fn event_store(&self) -> &PostgresEventStore<Agents> {
        &self.event_store
    }
    pub fn read_store(&self) -> &PostgresAgentsReadStore {
        &self.read_store
    }

    pub fn repository(&self) -> Arc<PostgresAnemicModelRepository<Agents, AgentAnemicModel>> {
        Arc::new(PostgresAnemicModelRepository::new(
            self.event_store.clone(),
            Arc::new(AgentEventStreamRehydrator::new(self.serializer.clone())),
        ))
    }

    pub fn durable_handler(&self) -> PostgresAgentEventStoreHandler {
        PostgresAgentEventStoreHandler::new(
            self.event_store.clone(),
            self.serializer.clone(),
            self.registry(),
        )
    }

    pub fn projection_writer(&self) -> PostgresAgentProjectionWriter {
        PostgresAgentProjectionWriter::new(
            self.read_store.pool().clone(),
            self.serializer.clone(),
            self.event_store.clone(),
        )
    }

    pub fn projection_handler(&self) -> PostgresAgentEventHandler {
        PostgresAgentEventHandler::new(self.projection_writer())
    }

    pub fn reservations(&self) -> AgentSessionReservationStore {
        AgentSessionReservationStore::new(self.read_store.pool().clone())
    }

    pub fn registry(&self) -> RegistryEventLog {
        RegistryEventLog::with_hub(self.read_store.pool().clone(), self.registry_hub.clone())
    }

    pub fn registry_hub(&self) -> RegistryEventHub {
        self.registry_hub.clone()
    }

    pub fn rebuild_service(&self) -> PostgresRebuildService<Agents> {
        PostgresRebuildService::new(self.event_store.clone(), Arc::new(self.projection_writer()))
    }

    pub async fn rebuild(&self) -> Result<u64, RepositoryError> {
        use dtf_seedworks::RebuildService;
        crate::postgres_read::clear_agents(self.read_store.pool()).await?;
        self.rebuild_service().rebuild_all().await
    }
}

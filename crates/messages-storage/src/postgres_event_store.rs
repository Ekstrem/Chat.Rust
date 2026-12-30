use std::sync::Arc;

use async_trait::async_trait;
use dtf_commandrepo_postgres::{
    DomainEventEntry, EventStreamRehydrator, PostgresAnemicModelRepository, PostgresEventStore,
    PostgresRebuildService,
};
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole, RepositoryError,
};
use messages_domain::{Chat, ChatAnemicModel};
use messages_domain_services::chat_value_object_serializer;

use crate::{apply_event, postgres_diagnostics::measure_postgres_stage, PostgresChatReadStore};

/// Full Event Sourcing fold for persisted .NET-compatible entries.
pub struct MessageEventStreamRehydrator {
    serializer: dtf_seedworks::JsonEnvelopeValueObjectSerializer,
}

impl MessageEventStreamRehydrator {
    pub fn new(serializer: dtf_seedworks::JsonEnvelopeValueObjectSerializer) -> Self {
        Self { serializer }
    }
}

impl EventStreamRehydrator<Chat, ChatAnemicModel> for MessageEventStreamRehydrator {
    fn rehydrate(
        &self,
        entries: &[DomainEventEntry],
    ) -> Result<Vec<ChatAnemicModel>, RepositoryError> {
        let Some(first) = entries.first() else {
            return Ok(Vec::new());
        };
        let mut model = ChatAnemicModel::default_empty(first.id);
        let mut states = Vec::with_capacity(entries.len());
        for entry in entries {
            let event = entry
                .to_event::<Chat>(&self.serializer)
                .map_err(|error| RepositoryError::Failure(error.to_string()))?;
            apply_event(&mut model, &event);
            states.push(model.clone());
        }
        Ok(states)
    }
}

/// Durable subscriber: writes the domain event before projections are launched.
pub struct PostgresMessageEventStoreHandler {
    store: PostgresEventStore<Chat>,
}

impl PostgresMessageEventStoreHandler {
    pub fn new(store: PostgresEventStore<Chat>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for PostgresMessageEventStoreHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        measure_postgres_stage("event_store", &event, self.store.save(&event))
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

/// Composition root for PostgreSQL-backed Chat Single deployment.
pub struct PostgresChatStore {
    event_store: PostgresEventStore<Chat>,
    read_store: PostgresChatReadStore,
    serializer: dtf_seedworks::JsonEnvelopeValueObjectSerializer,
}

impl PostgresChatStore {
    /// Keep separate connection budgets even when both stores use the same database.
    pub fn new(command_pool: sqlx::PgPool, read_pool: sqlx::PgPool) -> Self {
        let serializer = chat_value_object_serializer();
        let event_store = PostgresEventStore::new(command_pool, serializer.clone());
        let read_store = PostgresChatReadStore::new(read_pool);
        Self {
            event_store,
            read_store,
            serializer,
        }
    }

    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let (command_pool, read_pool) =
            tokio::try_join!(sqlx::PgPool::connect(url), sqlx::PgPool::connect(url))?;
        Ok(Self::new(command_pool, read_pool))
    }

    pub async fn migrate(&self) -> Result<(), RepositoryError> {
        self.event_store.run_migrations().await?;
        self.read_store
            .migrate()
            .await
            .map_err(|error| RepositoryError::Failure(error.to_string()))
    }

    pub fn read_store(&self) -> &PostgresChatReadStore {
        &self.read_store
    }

    pub fn repository(&self) -> Arc<PostgresAnemicModelRepository<Chat, ChatAnemicModel>> {
        Arc::new(PostgresAnemicModelRepository::new(
            self.event_store.clone(),
            Arc::new(MessageEventStreamRehydrator::new(self.serializer.clone())),
        ))
    }

    pub fn durable_handler(&self) -> PostgresMessageEventStoreHandler {
        PostgresMessageEventStoreHandler::new(self.event_store.clone())
    }

    pub fn event_store(&self) -> &PostgresEventStore<Chat> {
        &self.event_store
    }

    pub fn projection_writer(&self) -> crate::PostgresMessageProjectionWriter {
        crate::PostgresMessageProjectionWriter::new(
            self.read_store.pool().clone(),
            self.serializer.clone(),
        )
    }

    pub fn projection_handler(&self) -> crate::PostgresMessageEventHandler {
        crate::PostgresMessageEventHandler::new(self.projection_writer(), self.event_store.clone())
    }

    pub fn rebuild_service(&self) -> PostgresRebuildService<Chat> {
        PostgresRebuildService::new(self.event_store.clone(), Arc::new(self.projection_writer()))
    }

    /// Full deterministic Rebuild for event-derived read models.
    pub async fn rebuild(&self) -> Result<u64, RepositoryError> {
        use dtf_seedworks::RebuildService;
        self.projection_writer()
            .clear_projections_for_rebuild()
            .await?;
        self.rebuild_service().rebuild_all().await
    }
}

use std::sync::Arc;

use access_control_domain::{AccessControl, AgentAccessAnemicModel};
use access_control_domain_services::access_control_value_object_serializer;
use access_control_internal_contracts::agent_access_id;
use async_trait::async_trait;
use dtf_commandrepo_postgres::{
    DomainEventEntry, EventStreamRehydrator, PostgresAnemicModelRepository, PostgresEventStore,
    PostgresRebuildService,
};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};

use crate::{
    AccessEventSerializer, PostgresAccessEventHandler, PostgresAccessProjectionWriter,
    PostgresAccessReadStore,
};

const SUBJECT_WATERMARK: &str = r#"SELECT COALESCE(MAX("Version"), 0)
    FROM "Commands"."DomainEvents" WHERE "Id" = $1 AND "BoundedContext" = $2"#;

pub struct AccessEventStreamRehydrator {
    serializer: JsonEnvelopeValueObjectSerializer,
}

impl AccessEventStreamRehydrator {
    pub fn new(serializer: JsonEnvelopeValueObjectSerializer) -> Self {
        Self { serializer }
    }
}

impl EventStreamRehydrator<AccessControl, AgentAccessAnemicModel> for AccessEventStreamRehydrator {
    fn rehydrate(
        &self,
        entries: &[DomainEventEntry],
    ) -> Result<Vec<AgentAccessAnemicModel>, RepositoryError> {
        AccessEventSerializer::rehydrate_states(entries, &self.serializer)
            .map_err(|error| RepositoryError::Failure(format!("rehydrate AgentAccess: {error}")))
    }
}

pub struct PostgresAccessEventStoreHandler {
    store: PostgresEventStore<AccessControl>,
}

impl PostgresAccessEventStoreHandler {
    pub fn new(store: PostgresEventStore<AccessControl>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<AccessControl> for PostgresAccessEventStoreHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(
        &self,
        event: Arc<DomainEventData<AccessControl>>,
    ) -> Result<(), EventHandlerError> {
        self.store
            .save(&event)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

pub struct PostgresAccessControlStore {
    event_store: PostgresEventStore<AccessControl>,
    read_store: PostgresAccessReadStore,
    serializer: JsonEnvelopeValueObjectSerializer,
}

impl PostgresAccessControlStore {
    pub fn new(command_pool: sqlx::PgPool, read_pool: sqlx::PgPool) -> Self {
        let serializer = access_control_value_object_serializer();
        Self {
            event_store: PostgresEventStore::new(command_pool, serializer.clone()),
            read_store: PostgresAccessReadStore::new(read_pool),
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
        self.read_store.migrate().await
    }

    pub async fn subject_watermark(
        &self,
        product: &str,
        role: &str,
    ) -> Result<i64, RepositoryError> {
        sqlx::query_scalar(SUBJECT_WATERMARK)
            .bind(agent_access_id(product, role))
            .bind(PostgresEventStore::<AccessControl>::bounded_context_name())
            .fetch_one(self.event_store.pool())
            .await
            .map_err(|error| map_sqlx_error("load AgentAccess subject watermark", error))
    }

    pub fn event_store(&self) -> &PostgresEventStore<AccessControl> {
        &self.event_store
    }

    pub fn read_store(&self) -> &PostgresAccessReadStore {
        &self.read_store
    }

    pub fn repository(
        &self,
    ) -> Arc<PostgresAnemicModelRepository<AccessControl, AgentAccessAnemicModel>> {
        Arc::new(PostgresAnemicModelRepository::new(
            self.event_store.clone(),
            Arc::new(AccessEventStreamRehydrator::new(self.serializer.clone())),
        ))
    }

    pub fn durable_handler(&self) -> PostgresAccessEventStoreHandler {
        PostgresAccessEventStoreHandler::new(self.event_store.clone())
    }

    pub fn projection_writer(&self) -> PostgresAccessProjectionWriter {
        PostgresAccessProjectionWriter::new(
            self.read_store.pool().clone(),
            self.serializer.clone(),
            self.event_store.clone(),
        )
    }

    pub fn projection_handler(&self) -> PostgresAccessEventHandler {
        PostgresAccessEventHandler::new(self.projection_writer())
    }

    pub fn rebuild_service(&self) -> PostgresRebuildService<AccessControl> {
        PostgresRebuildService::new(self.event_store.clone(), Arc::new(self.projection_writer()))
    }

    pub async fn rebuild(&self) -> Result<u64, RepositoryError> {
        use dtf_seedworks::RebuildService;
        crate::postgres_read::clear_projections(self.read_store.pool()).await?;
        self.rebuild_service().rebuild_all().await
    }
}

#[async_trait]
impl access_control_application::AgentAccessProjectionConsistency for PostgresAccessControlStore {
    async fn subject_watermark(&self, product: &str, role: &str) -> Result<i64, RepositoryError> {
        PostgresAccessControlStore::subject_watermark(self, product, role).await
    }

    async fn projected_version(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<i64>, RepositoryError> {
        self.read_store.projected_version(product, role).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watermark_query_uses_aggregate_id_and_bounded_context() {
        assert!(SUBJECT_WATERMARK.contains("COALESCE(MAX(\"Version\"), 0)"));
        assert!(SUBJECT_WATERMARK.contains("\"Id\" = $1"));
        assert!(SUBJECT_WATERMARK.contains("\"BoundedContext\" = $2"));
        assert_eq!(
            PostgresEventStore::<AccessControl>::bounded_context_name(),
            "IAccessControl"
        );
        for forbidden in ["INSERT", "UPDATE", "DELETE", "MERGE", "CALL"] {
            assert!(!SUBJECT_WATERMARK.contains(forbidden));
        }
    }
}

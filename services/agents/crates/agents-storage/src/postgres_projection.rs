use std::sync::Arc;

use agents_domain::Agents;
use async_trait::async_trait;
use dtf_commandrepo_postgres::{DomainEventEntry, EventProjector, PostgresEventStore};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};
use sqlx::PgPool;

use crate::{
    postgres_read::{load_agent_by_id, upsert_agent},
    AgentProjectionWriter,
};

const PROJECTION_LOCK_NAMESPACE: i32 = i32::from_be_bytes(*b"AGNT");

#[derive(Clone)]
pub struct PostgresAgentProjectionWriter {
    pool: PgPool,
    serializer: JsonEnvelopeValueObjectSerializer,
    history: PostgresEventStore<Agents>,
}

impl PostgresAgentProjectionWriter {
    pub fn new(
        pool: PgPool,
        serializer: JsonEnvelopeValueObjectSerializer,
        history: PostgresEventStore<Agents>,
    ) -> Self {
        Self {
            pool,
            serializer,
            history,
        }
    }

    pub async fn apply_entry(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| map_sqlx_error("begin Agents projection", error))?;
        sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
            .bind(PROJECTION_LOCK_NAMESPACE)
            .bind(entry.id)
            .execute(&mut *transaction)
            .await
            .map_err(|error| map_sqlx_error("lock Agent projection", error))?;
        let existing = load_agent_by_id(&mut *transaction, entry.id).await?;
        if existing
            .as_ref()
            .is_some_and(|row| row.version >= entry.version)
        {
            return transaction
                .commit()
                .await
                .map_err(|error| map_sqlx_error("commit duplicate Agent projection", error));
        }
        let mut history = self
            .history
            .load_entries_through_version(entry.id, entry.version)
            .await?;
        if !history
            .iter()
            .any(|candidate| candidate.version == entry.version)
        {
            history.push(entry.clone());
        }
        history.sort_by_key(|candidate| candidate.version);
        let mut projected = None;
        for item in &history {
            projected = AgentProjectionWriter::apply(item, &self.serializer, projected.as_ref())
                .map_err(|error| {
                    RepositoryError::Failure(format!("map Agent projection: {error}"))
                })?;
        }
        if let Some(row) = projected {
            upsert_agent(&mut *transaction, &row).await?;
        }
        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit Agent projection", error))
    }

    pub async fn project_event(
        &self,
        event: &DomainEventData<Agents>,
    ) -> Result<(), RepositoryError> {
        let entry = DomainEventEntry::from_event(event, &self.serializer)
            .map_err(|error| RepositoryError::Failure(format!("map live Agent event: {error}")))?;
        self.apply_entry(&entry).await
    }
}

#[async_trait]
impl EventProjector for PostgresAgentProjectionWriter {
    async fn project(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError> {
        self.apply_entry(entry).await
    }
}

#[derive(Clone)]
pub struct PostgresAgentEventHandler {
    writer: PostgresAgentProjectionWriter,
}

impl PostgresAgentEventHandler {
    pub fn new(writer: PostgresAgentProjectionWriter) -> Self {
        Self { writer }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Agents> for PostgresAgentEventHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }
    async fn handle(&self, event: Arc<DomainEventData<Agents>>) -> Result<(), EventHandlerError> {
        self.writer
            .project_event(&event)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

use std::sync::Arc;

use access_control_domain::AccessControl;
use async_trait::async_trait;
use dtf_commandrepo_postgres::{DomainEventEntry, EventProjector, PostgresEventStore};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};
use sqlx::{PgConnection, PgPool};

use crate::{
    postgres_read::{load_agent_access_by_id, upsert_agent_access, upsert_delegation_audit},
    AccessProjectionWriter,
};

const PROJECTION_LOCK_NAMESPACE: i32 = i32::from_be_bytes(*b"ACCS");

#[derive(Clone)]
pub struct PostgresAccessProjectionWriter {
    pool: PgPool,
    serializer: JsonEnvelopeValueObjectSerializer,
    history: PostgresEventStore<AccessControl>,
}

impl PostgresAccessProjectionWriter {
    pub fn new(
        pool: PgPool,
        serializer: JsonEnvelopeValueObjectSerializer,
        history: PostgresEventStore<AccessControl>,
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
            .map_err(|error| map_sqlx_error("begin AccessControl projection", error))?;
        sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
            .bind(PROJECTION_LOCK_NAMESPACE)
            .bind(entry.id)
            .execute(&mut *transaction)
            .await
            .map_err(|error| map_sqlx_error("lock AgentAccess projection", error))?;
        let existing = load_agent_access_by_id(&mut *transaction, entry.id).await?;
        if existing
            .as_ref()
            .is_some_and(|row| row.version >= entry.version)
        {
            if matches!(
                entry.command_name.as_str(),
                "DelegateTopic" | "RevokeDelegation"
            ) {
                self.repair_audit_from_history(&mut transaction, entry)
                    .await?;
            }
        } else if let Some((row, audit)) =
            AccessProjectionWriter::apply(entry, &self.serializer, existing.as_ref()).map_err(
                |error| RepositoryError::Failure(format!("map AgentAccess projection: {error}")),
            )?
        {
            upsert_agent_access(&mut *transaction, &row).await?;
            for audit_row in audit {
                upsert_delegation_audit(&mut *transaction, &audit_row).await?;
            }
        }
        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit AgentAccess projection", error))
    }

    pub async fn project_event(
        &self,
        event: &DomainEventData<AccessControl>,
    ) -> Result<(), RepositoryError> {
        let entry = DomainEventEntry::from_event(event, &self.serializer).map_err(|error| {
            RepositoryError::Failure(format!("map live AgentAccess event: {error}"))
        })?;
        self.apply_entry(&entry).await
    }

    async fn repair_audit_from_history(
        &self,
        connection: &mut PgConnection,
        entry: &DomainEventEntry,
    ) -> Result<(), RepositoryError> {
        let history = self
            .history
            .load_entries_through_version(entry.id, entry.version)
            .await?;
        let Some(index) = history
            .iter()
            .position(|candidate| candidate.version == entry.version)
        else {
            return Err(RepositoryError::Failure(
                "cannot repair audit without the durable delegation event".into(),
            ));
        };
        let mut previous = None;
        for predecessor in &history[..index] {
            if let Some((row, _)) =
                AccessProjectionWriter::apply(predecessor, &self.serializer, previous.as_ref())
                    .map_err(|error| {
                        RepositoryError::Failure(format!("replay delegation predecessor: {error}"))
                    })?
            {
                previous = Some(row);
            }
        }
        if let Some((_, audit)) =
            AccessProjectionWriter::apply(entry, &self.serializer, previous.as_ref()).map_err(
                |error| {
                    RepositoryError::Failure(format!("rebuild missing delegation audit: {error}"))
                },
            )?
        {
            for audit_row in audit {
                upsert_delegation_audit(&mut *connection, &audit_row).await?;
            }
        }
        Ok(())
    }
}

#[async_trait]
impl EventProjector for PostgresAccessProjectionWriter {
    async fn project(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError> {
        self.apply_entry(entry).await
    }
}

#[derive(Clone)]
pub struct PostgresAccessEventHandler {
    writer: PostgresAccessProjectionWriter,
}

impl PostgresAccessEventHandler {
    pub fn new(writer: PostgresAccessProjectionWriter) -> Self {
        Self { writer }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<AccessControl> for PostgresAccessEventHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }

    async fn handle(
        &self,
        event: Arc<DomainEventData<AccessControl>>,
    ) -> Result<(), EventHandlerError> {
        self.writer
            .project_event(&event)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

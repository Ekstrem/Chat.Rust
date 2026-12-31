//! Reconcile an interrupted projection before subscribing or binding a listener.
//! The command journal, registry and reservations are evidence, not repair targets.

use std::collections::{HashMap, HashSet};

use agents_domain::AgentRoot;
use agents_internal_contracts::{agent_id, AgentReadModel};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, RepositoryError};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    postgres_read::{decode_agent, upsert_agent, SELECT_AGENT},
    registry::RegistryPayload,
    AgentProjectionWriter, AgentRegistryFactory, PostgresAgentsStore, RegistryStoredEvent,
};

fn inconsistent() -> RepositoryError {
    RepositoryError::Failure("Agents startup: inconsistent history, registry, reservation or projection; offline audit required".into())
}

// Only an exact prefix of this stream may be advanced. A row from a different
// owner, a future version or an incomplete stream must not be overwritten.
fn replay(
    history: &[DomainEventEntry],
    serializer: &JsonEnvelopeValueObjectSerializer,
    existing: Option<&AgentReadModel>,
    registry: &mut HashMap<Uuid, RegistryStoredEvent>,
) -> Result<AgentReadModel, RepositoryError> {
    let mut matched = existing.is_none();
    let mut projected = None;
    let mut sequence = 0;
    for entry in history {
        let row = AgentProjectionWriter::apply(entry, serializer, projected.as_ref())
            .map_err(|_| inconsistent())?
            .ok_or_else(inconsistent)?;
        if !AgentRoot::create_instance(&row.product, &row.role).is_valid()
            || agent_id(&row.product, &row.role) != entry.id
            || !matches!(entry.result.as_str(), "Success" | "WithWarnings")
        {
            return Err(inconsistent());
        }
        let expected = match (entry.command_name.as_str(), row.state.as_str()) {
            ("RegisterSession", "Bound")
                if row.session_id.is_some() && row.registered_at == Some(entry.version) =>
            {
                AgentRegistryFactory::from_entry(entry, serializer, Some(&row.product))
                    .map_err(|_| inconsistent())?
            }
            ("DeregisterSession", "Unbound") => {
                AgentRegistryFactory::from_deregister(entry, &row.product)
            }
            ("RemoveAgent", "Removed") => None,
            _ => return Err(inconsistent()),
        };
        if let Some(event) = expected {
            let saved = registry.remove(&event.event_id).ok_or_else(inconsistent)?;
            if saved.sequence <= sequence || saved.event != event {
                return Err(inconsistent());
            }
            sequence = saved.sequence;
        } else if row.state != "Removed" {
            return Err(inconsistent());
        }
        matched |= existing == Some(&row);
        projected = Some(row);
    }
    projected.filter(|_| matched).ok_or_else(inconsistent)
}

impl PostgresAgentsStore {
    pub async fn prepare_for_serving(&self) -> Result<(), RepositoryError> {
        let db = |error| map_sqlx_error("prepare Agents snapshot", error);
        self.event_store().run_migrations().await?;
        // The two pools need not point at the same database. Keep the source
        // stable until commit; only the read-model transaction writes data.
        let mut source = self.event_store().pool().begin().await.map_err(db)?;
        sqlx::query(r#"LOCK TABLE "Commands"."DomainEvents" IN SHARE MODE NOWAIT"#)
            .execute(&mut *source)
            .await
            .map_err(db)?;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            r#"SELECT DISTINCT "Id" FROM "Commands"."DomainEvents"
            WHERE "BoundedContext" = 'IAgents' ORDER BY "Id""#,
        )
        .fetch_all(&mut *source)
        .await
        .map_err(db)?;

        let mut tx = self.read_store().pool().begin().await.map_err(db)?;
        sqlx::raw_sql(include_str!("../migrations/0001_read_store.sql"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query(
            r#"LOCK TABLE "ReadModel"."agents", "ReadModel"."agent_session_reservations",
            "ReadModel"."registry_events" IN SHARE ROW EXCLUSIVE MODE NOWAIT"#,
        )
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let mut current = HashMap::new();
        for raw in sqlx::query(SELECT_AGENT)
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?
        {
            let row = decode_agent(raw)?;
            current.insert(row.id, row);
        }
        let mut reserved: HashSet<(String, String, String)> = sqlx::query_as(
            r#"SELECT "Product", "Role", "SessionId" FROM "ReadModel"."agent_session_reservations""#,
        ).fetch_all(&mut *tx).await.map_err(db)?.into_iter().collect();
        let mut registry: HashMap<_, _> = sqlx::query_as::<_, (Uuid, i64, Json<RegistryPayload>)>(
            r#"SELECT "Id", "Sequence", "Payload" FROM "ReadModel"."registry_events""#,
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .into_iter()
        .map(|(id, sequence, payload)| (id, RegistryStoredEvent::from((sequence, payload))))
        .collect();
        let mut repairs = Vec::new();
        for id in ids {
            let history = self.event_store().load_entries(id).await?;
            let existing = current.remove(&id);
            let row = replay(
                &history,
                self.event_store().serializer(),
                existing.as_ref(),
                &mut registry,
            )?;
            if let Some(session) = &row.session_id {
                if !reserved.remove(&(row.product.clone(), row.role.clone(), session.clone())) {
                    return Err(inconsistent());
                }
            }
            if existing.as_ref() != Some(&row) {
                repairs.push(row);
            }
        }
        if !current.is_empty() || !reserved.is_empty() || !registry.is_empty() {
            return Err(inconsistent());
        }
        if !repairs.is_empty() {
            // A released session may already belong to another repaired row.
            // Free only stale owners, invisibly within the same transaction.
            let changed: Vec<_> = repairs.iter().map(|row| row.id).collect();
            sqlx::query(
                r#"UPDATE "ReadModel"."agents" SET "SessionId" = NULL
                WHERE "Id" = ANY($1) AND "SessionId" IS NOT NULL"#,
            )
            .bind(changed)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            for row in &repairs {
                upsert_agent(&mut *tx, row).await?;
            }
        }
        // Only install the legacy uniqueness index after ownership is proven.
        sqlx::raw_sql(include_str!(
            "../migrations/0002_agent_session_uniqueness.sql"
        ))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        source.rollback().await.map_err(db)
    }
}

//! Reconcile an interrupted projection before subscribing or binding a listener.
//! The command journal, registry and reservations are evidence, not repair targets.

use std::collections::{BTreeMap, HashMap, HashSet};

use agents_domain::AgentRoot;
use agents_internal_contracts::{agent_id, AgentReadModel};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, RepositoryError};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{
    postgres_read::{decode_agent, upsert_agent, SELECT_AGENT},
    registry::RegistryPayload,
    AgentProjectionWriter, AgentRegistryFactory, PostgresAgentsStore, RegistryStoredEvent,
};

// Only static labels and counts may cross the process boundary. In particular,
// serde/sqlx errors can include the value that failed to decode.
fn startup_failure(stage: &'static str) -> RepositoryError {
    RepositoryError::Failure(format!("Agents startup: {stage} failed"))
}

fn inconsistent(reason: &str) -> RepositoryError {
    RepositoryError::Failure(format!(
        "Agents startup: inconsistent history; {reason}; offline audit required"
    ))
}

#[derive(Default)]
struct Conflicts(BTreeMap<&'static str, usize>);

impl Conflicts {
    fn add(&mut self, reason: &'static str, count: usize) {
        if count != 0 {
            *self.0.entry(reason).or_default() += count;
        }
    }

    fn check(self) -> Result<(), RepositoryError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let summary = self
            .0
            .into_iter()
            .map(|(key, n)| format!("{key}={n}"))
            .collect::<Vec<_>>()
            .join(" ");
        Err(inconsistent(&summary))
    }
}

// Only an exact prefix of this stream may be advanced. A row from a different
// owner, a future version or an incomplete stream must not be overwritten.
fn replay(
    history: &[DomainEventEntry],
    serializer: &JsonEnvelopeValueObjectSerializer,
    existing: Option<&AgentReadModel>,
    registry: &mut HashMap<Uuid, RegistryStoredEvent>,
    conflicts: &mut Conflicts,
) -> Result<AgentReadModel, RepositoryError> {
    let mut matched = existing.is_none();
    let mut projected = None;
    let mut sequence = 0;
    for entry in history {
        let row = AgentProjectionWriter::apply(entry, serializer, projected.as_ref())
            .map_err(|_| inconsistent("history_decode"))?
            .ok_or_else(|| inconsistent("history_empty_delta"))?;
        if !AgentRoot::create_instance(&row.product, &row.role).is_valid()
            || agent_id(&row.product, &row.role) != entry.id
        {
            return Err(inconsistent("history_root_mismatch"));
        }
        if !matches!(entry.result.as_str(), "Success" | "WithWarnings") {
            return Err(inconsistent("history_result"));
        }
        let expected = match (entry.command_name.as_str(), row.state.as_str()) {
            ("RegisterSession", "Bound")
                if row.session_id.is_some() && row.registered_at == Some(entry.version) =>
            {
                AgentRegistryFactory::from_entry(entry, serializer, Some(&row.product))
                    .map_err(|_| inconsistent("history_decode"))?
            }
            ("DeregisterSession", "Unbound") => {
                AgentRegistryFactory::from_deregister(entry, &row.product)
            }
            ("RemoveAgent", "Removed") => None,
            _ => return Err(inconsistent("history_transition")),
        };
        if let Some(event) = expected {
            if let Some(saved) = registry.remove(&event.event_id) {
                if saved.sequence <= sequence {
                    conflicts.add("registry_order", 1);
                }
                if saved.event != event {
                    conflicts.add("registry_payload_mismatch", 1);
                }
                sequence = saved.sequence;
            } else {
                // Continue comparing independent evidence; never infer or insert a sequence.
                let reason = match row.state.as_str() {
                    "Unbound" => "registry_missing_deregister",
                    _ if projected.is_none() => "registry_missing_initial",
                    _ => "registry_missing_rebind",
                };
                conflicts.add(reason, 1);
            }
        } else if row.state != "Removed" {
            return Err(inconsistent("history_missing_binding"));
        }
        matched |= existing == Some(&row);
        projected = Some(row);
    }
    let row = projected.ok_or_else(|| inconsistent("history_empty"))?;
    if let Some(old) = existing.filter(|_| !matched) {
        if old.product != row.product || old.role != row.role {
            conflicts.add("projection_root_mismatch", 1);
        } else {
            conflicts.add("projection_not_prefix", 1);
        }
    }
    Ok(row)
}

impl PostgresAgentsStore {
    pub async fn prepare_for_serving(&self) -> Result<(), RepositoryError> {
        let db = |error: sqlx::Error| match error {
            sqlx::Error::Database(ref cause) if cause.code().as_deref() == Some("55P03") => {
                startup_failure("snapshot lock")
            }
            _ => startup_failure("snapshot database operation"),
        };
        self.event_store()
            .run_migrations()
            .await
            .map_err(|_| startup_failure("command migrations"))?;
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
            let row = decode_agent(raw).map_err(|_| inconsistent("projection_decode"))?;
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
        .map_err(|error| match error {
            sqlx::Error::ColumnDecode { .. } => inconsistent("registry_decode"),
            other => db(other),
        })?
        .into_iter()
        .map(|(id, sequence, payload)| (id, RegistryStoredEvent::from((sequence, payload))))
        .collect();
        let mut repairs = Vec::new();
        let mut conflicts = Conflicts::default();
        for id in ids {
            let history = self
                .event_store()
                .load_entries(id)
                .await
                .map_err(|_| startup_failure("history read"))?;
            let existing = current.remove(&id);
            let row = replay(
                &history,
                self.event_store().serializer(),
                existing.as_ref(),
                &mut registry,
                &mut conflicts,
            )?;
            if let Some(session) = &row.session_id {
                if !reserved.remove(&(row.product.clone(), row.role.clone(), session.clone())) {
                    conflicts.add("reservation_mismatch", 1);
                }
            }
            if existing.as_ref() != Some(&row) {
                repairs.push(row);
            }
        }
        conflicts.add("projection_orphan", current.len());
        conflicts.add("reservation_unmatched", reserved.len());
        conflicts.add("registry_orphan", registry.len());
        // Never apply even safe projection repairs when another stream is inconsistent.
        conflicts.check()?;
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
                upsert_agent(&mut *tx, row)
                    .await
                    .map_err(|_| startup_failure("projection catch-up"))?;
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

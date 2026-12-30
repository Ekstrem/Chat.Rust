use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

use agents_internal_contracts::AgentReadModel;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::RepositoryError;
use sqlx::{PgPool, Postgres, Row};
use tokio::sync::{OwnedRwLockWriteGuard, RwLock};
use uuid::Uuid;

pub(crate) const SELECT_AGENT: &str = r#"SELECT
    "Id", "Product", "Role", "SessionId", "RegisteredAt", "State", "Version"
    FROM "ReadModel"."agents""#;

#[derive(Clone)]
pub struct PostgresAgentsReadStore {
    pool: PgPool,
    binding_changes: Arc<RwLock<BindingState>>,
}

#[derive(Default)]
struct BindingState {
    versions: HashMap<Uuid, i64>,
    unconfirmed: HashSet<String>,
}

impl BindingState {
    fn check(&self, product: &str) -> Result<(), RepositoryError> {
        if self.unconfirmed.contains(product) {
            return Err(RepositoryError::Failure(
                "Agents binding change incomplete; offline audit required".into(),
            ));
        }
        Ok(())
    }
}

/// A durable command can leave the projection and reservation agreeing on the
/// *former* owner. Dropping an unfinished change must not certify that snapshot.
pub struct BindingChange {
    state: OwnedRwLockWriteGuard<BindingState>,
    pending: Option<String>,
}

impl BindingChange {
    pub fn begin(&mut self, product: &str) -> Result<(), RepositoryError> {
        self.state.check(product)?;
        self.pending = Some(product.to_owned());
        Ok(())
    }

    pub fn unchanged(mut self) {
        self.pending = None;
    }

    pub fn registered(mut self, id: Uuid, version: i64) {
        self.state.versions.insert(id, version);
        self.pending = None;
    }

    pub fn released(mut self, id: Uuid) {
        self.state.versions.remove(&id);
        self.pending = None;
    }
}

impl Drop for BindingChange {
    fn drop(&mut self) {
        // Still under the write lock. Only a fresh, audited startup can clear a gap.
        if let Some(product) = self.pending.take() {
            self.state.unconfirmed.insert(product);
        }
    }
}

impl PostgresAgentsReadStore {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            binding_changes: Arc::default(),
        }
    }

    // In the single writer, serialize reserve → durable event → release with
    // snapshots, but never block the asynchronous projector. A → B → A may
    // restore an identical reservation before the new RegisteredAt is visible.
    pub async fn binding_change(&self) -> BindingChange {
        BindingChange {
            state: self.binding_changes.clone().write_owned().await,
            pending: None,
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn migrate(&self) -> Result<(), RepositoryError> {
        sqlx::raw_sql(include_str!("../migrations/0001_read_store.sql"))
            .execute(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("apply Agents Read Store migration", error))?;
        sqlx::raw_sql(include_str!(
            "../migrations/0002_agent_session_uniqueness.sql"
        ))
        .execute(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("apply Agents session uniqueness migration", error))?;
        Ok(())
    }

    pub async fn by_id(&self, id: Uuid) -> Result<Option<AgentReadModel>, RepositoryError> {
        load_agent_by_id(&self.pool, id).await
    }

    pub async fn by_subject(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentReadModel>, RepositoryError> {
        let row = sqlx::query(&format!(
            "{SELECT_AGENT} WHERE \"Product\" = $1 AND \"Role\" = $2"
        ))
        .bind(product)
        .bind(role)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load Agent by subject", error))?;
        row.map(decode_agent).transpose()
    }

    pub async fn list(
        &self,
        product: Option<&str>,
    ) -> Result<Vec<AgentReadModel>, RepositoryError> {
        let mut sql = format!("{SELECT_AGENT} WHERE \"State\" <> 'Removed'");
        if product.is_some() {
            sql.push_str(" AND \"Product\" = $1");
        }
        sql.push_str(" ORDER BY \"Role\"");
        let mut query = sqlx::query(&sql);
        if let Some(product) = product {
            query = query.bind(product);
        }
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("list Agents", error))?;
        rows.into_iter().map(decode_agent).collect()
    }

    pub async fn session_bindings(
        &self,
        product: &str,
    ) -> Result<Vec<AgentReadModel>, RepositoryError> {
        // Reservations are only a consistency check, never the source of a
        // session DTO. A missing row on either side invalidates the WHOLE set.
        tokio::time::timeout(Duration::from_millis(750), async {
            loop {
                let state = self.binding_changes.read().await;
                state.check(product)?;
                let rows = sqlx::query(
                    r#"SELECT a.*,
                    a."Id" IS NULL OR r."Role" IS NULL OR a."RegisteredAt" IS NULL
                    OR btrim(a."SessionId") = '' AS stale
                    FROM (SELECT * FROM "ReadModel"."agents"
                          WHERE "Product" = $1 AND "State" = 'Bound') a
                    FULL JOIN (SELECT * FROM "ReadModel"."agent_session_reservations"
                               WHERE "Product" = $1) r
                    USING ("Product", "Role", "SessionId") ORDER BY a."Role""#,
                )
                .bind(product)
                .fetch_all(&self.pool)
                .await
                .map_err(|error| map_sqlx_error("list Agent session bindings", error))?;
                if rows.iter().all(|row| {
                    !row.get::<bool, _>("stale")
                        && state
                            .versions
                            .get(&row.get::<Uuid, _>("Id"))
                            .is_none_or(|v| row.get::<i64, _>("Version") == *v)
                }) {
                    return rows.into_iter().map(decode_agent).collect();
                }
                drop(state);
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .map_err(|_| RepositoryError::Failure("Agents snapshot not ready".into()))?
    }
}

pub(crate) async fn load_agent_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> Result<Option<AgentReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let row = sqlx::query(&format!("{SELECT_AGENT} WHERE \"Id\" = $1"))
        .bind(id)
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load Agent by id", error))?;
    row.map(decode_agent).transpose()
}

pub(crate) async fn upsert_agent<'e, E>(
    executor: E,
    row: &AgentReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agents"
        ("Id", "Product", "Role", "SessionId", "RegisteredAt", "State", "Version")
        VALUES ($1,$2,$3,$4,$5,$6,$7)
        ON CONFLICT ("Id") DO UPDATE SET
        "Product"=EXCLUDED."Product", "Role"=EXCLUDED."Role",
        "SessionId"=EXCLUDED."SessionId", "RegisteredAt"=EXCLUDED."RegisteredAt",
        "State"=EXCLUDED."State", "Version"=EXCLUDED."Version""#,
    )
    .bind(row.id)
    .bind(&row.product)
    .bind(&row.role)
    .bind(&row.session_id)
    .bind(row.registered_at)
    .bind(&row.state)
    .bind(row.version)
    .execute(executor)
    .await
    .map_err(|error| map_sqlx_error("upsert Agent", error))?;
    Ok(())
}

pub(crate) async fn clear_agents(pool: &PgPool) -> Result<(), RepositoryError> {
    sqlx::query(r#"DELETE FROM "ReadModel"."agents""#)
        .execute(pool)
        .await
        .map_err(|error| map_sqlx_error("clear Agents projection", error))?;
    Ok(())
}

pub(crate) fn decode_agent(row: sqlx::postgres::PgRow) -> Result<AgentReadModel, RepositoryError> {
    let decode = |error| map_sqlx_error("decode Agent", error);
    Ok(AgentReadModel {
        id: row.try_get("Id").map_err(decode)?,
        product: row.try_get("Product").map_err(decode)?,
        role: row.try_get("Role").map_err(decode)?,
        session_id: row.try_get("SessionId").map_err(decode)?,
        registered_at: row.try_get("RegisteredAt").map_err(decode)?,
        state: row.try_get("State").map_err(decode)?,
        version: row.try_get("Version").map_err(decode)?,
    })
}

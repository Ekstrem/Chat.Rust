use agents_internal_contracts::AgentReadModel;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::RepositoryError;
use sqlx::{PgPool, Postgres, Row};
use uuid::Uuid;

const SELECT_AGENT: &str = r#"SELECT
    "Id", "Product", "Role", "SessionId", "RegisteredAt", "State", "Version"
    FROM "ReadModel"."agents""#;

const HAS_REGISTERED_EXCLUDING_SENDER: &str = r#"SELECT EXISTS (
    SELECT 1 FROM "ReadModel"."agents"
    WHERE "Product" = $1 AND "State" = 'Bound'
      AND NULLIF(BTRIM("SessionId"), '') IS NOT NULL
      AND "RegisteredAt" IS NOT NULL
      AND NOT (
          "Product" = $2
          AND translate("Role", 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz') =
              translate($3, 'ABCDEFGHIJKLMNOPQRSTUVWXYZ', 'abcdefghijklmnopqrstuvwxyz')
      )
)"#;

#[derive(Clone)]
pub struct PostgresAgentsReadStore {
    pool: PgPool,
}

impl PostgresAgentsReadStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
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

    pub async fn recipient_state(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentReadModel>, RepositoryError> {
        self.by_subject(product, role).await
    }

    pub async fn has_registered_excluding_sender(
        &self,
        product: &str,
        sender_product: &str,
        sender_role: &str,
    ) -> Result<bool, RepositoryError> {
        sqlx::query_scalar(HAS_REGISTERED_EXCLUDING_SENDER)
            .bind(product)
            .bind(sender_product)
            .bind(sender_role)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("check registered Agent recipient", error))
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
        let rows = sqlx::query(&format!(
            "{SELECT_AGENT} WHERE \"Product\" = $1 AND \"State\" = 'Bound' AND \"SessionId\" IS NOT NULL AND \"RegisteredAt\" IS NOT NULL ORDER BY \"Role\""
        ))
            .bind(product).fetch_all(&self.pool).await
            .map_err(|error| map_sqlx_error("list Agent session bindings", error))?;
        rows.into_iter().map(decode_agent).collect()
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

fn decode_agent(row: sqlx::postgres::PgRow) -> Result<AgentReadModel, RepositoryError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_exists_query_is_targeted_and_read_only() {
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.starts_with("SELECT EXISTS"));
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.contains("\"Product\" = $1"));
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.contains("\"State\" = 'Bound'"));
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.contains("\"RegisteredAt\" IS NOT NULL"));
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.contains("\"Product\" = $2"));
        assert!(HAS_REGISTERED_EXCLUDING_SENDER.contains("translate($3"));
        for forbidden in ["INSERT", "UPDATE", "DELETE", "MERGE", "CALL"] {
            assert!(!HAS_REGISTERED_EXCLUDING_SENDER.contains(forbidden));
        }
    }
}

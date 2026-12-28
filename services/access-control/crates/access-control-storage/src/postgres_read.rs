use access_control_internal_contracts::{
    AccessTargetReadModel, AgentAccessReadModel, DelegationAuditReadModel, DelegationReadModel,
};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::RepositoryError;
use sqlx::{types::Json, PgPool, Postgres, Row};
use uuid::Uuid;

const SELECT_ACCESS: &str = r#"SELECT
    "Id", "Product", "Role", "WriteTargets", "ReadTargets", "Delegations", "Managers", "Version"
    FROM "ReadModel"."agent_access""#;

const PROJECTED_VERSION: &str = r#"SELECT "Version"
    FROM "ReadModel"."agent_access" WHERE "Product" = $1 AND "Role" = $2"#;

#[derive(Clone)]
pub struct PostgresAccessReadStore {
    pool: PgPool,
}

impl PostgresAccessReadStore {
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
            .map_err(|error| map_sqlx_error("apply AccessControl Read Store migration", error))?;
        sqlx::raw_sql(include_str!("../migrations/0002_grant_expiry.sql"))
            .execute(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("apply AccessControl grant expiry migration", error))?;
        Ok(())
    }

    pub async fn agent_access(
        &self,
        id: Uuid,
    ) -> Result<Option<AgentAccessReadModel>, RepositoryError> {
        load_agent_access_by_id(&self.pool, id).await
    }

    pub async fn by_subject(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentAccessReadModel>, RepositoryError> {
        let row = sqlx::query(&format!(
            "{SELECT_ACCESS} WHERE \"Product\" = $1 AND \"Role\" = $2"
        ))
        .bind(product)
        .bind(role)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load AgentAccess by subject", error))?;
        row.map(decode_agent_access).transpose()
    }

    pub async fn projected_version(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<i64>, RepositoryError> {
        sqlx::query_scalar(PROJECTED_VERSION)
            .bind(product)
            .bind(role)
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("load AgentAccess projected version", error))
    }

    pub async fn list(&self) -> Result<Vec<AgentAccessReadModel>, RepositoryError> {
        let rows = sqlx::query(&format!("{SELECT_ACCESS} ORDER BY \"Product\", \"Role\""))
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("list AgentAccess", error))?;
        rows.into_iter().map(decode_agent_access).collect()
    }

    pub async fn list_audit(&self) -> Result<Vec<DelegationAuditReadModel>, RepositoryError> {
        let rows = sqlx::query(
            r#"SELECT "Id", "At", "Actor", "Action", "Delegation"
            FROM "ReadModel"."delegation_audit" ORDER BY "At", "Id""#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("list delegation audit", error))?;
        rows.into_iter().map(decode_audit).collect()
    }
}

pub(crate) async fn load_agent_access_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> Result<Option<AgentAccessReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let row = sqlx::query(&format!("{SELECT_ACCESS} WHERE \"Id\" = $1"))
        .bind(id)
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load AgentAccess by id", error))?;
    row.map(decode_agent_access).transpose()
}

pub(crate) async fn upsert_agent_access<'e, E>(
    executor: E,
    row: &AgentAccessReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agent_access" (
        "Id", "Product", "Role", "WriteTargets", "ReadTargets", "Delegations", "Managers", "Version"
    ) VALUES ($1,$2,$3,$4::jsonb,$5::jsonb,$6::jsonb,$7::jsonb,$8)
    ON CONFLICT ("Id") DO UPDATE SET
        "Product" = EXCLUDED."Product", "Role" = EXCLUDED."Role",
        "WriteTargets" = EXCLUDED."WriteTargets", "ReadTargets" = EXCLUDED."ReadTargets",
        "Delegations" = EXCLUDED."Delegations", "Managers" = EXCLUDED."Managers",
        "Version" = EXCLUDED."Version""#,
    )
    .bind(row.id)
    .bind(&row.product)
    .bind(&row.role)
    .bind(Json(&row.write_targets))
    .bind(Json(&row.read_targets))
    .bind(Json(&row.delegations))
    .bind(Json(&row.managers))
    .bind(row.version)
    .execute(executor)
    .await
    .map_err(|error| map_sqlx_error("upsert AgentAccess", error))?;
    Ok(())
}

pub(crate) async fn upsert_delegation_audit<'e, E>(
    executor: E,
    row: &DelegationAuditReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."delegation_audit"
        ("Id", "At", "Actor", "Action", "Delegation")
        VALUES ($1,$2,$3,$4,$5::jsonb) ON CONFLICT ("Id") DO NOTHING"#,
    )
    .bind(row.id)
    .bind(row.at)
    .bind(&row.actor)
    .bind(&row.action)
    .bind(Json(&row.delegation))
    .execute(executor)
    .await
    .map_err(|error| map_sqlx_error("append delegation audit", error))?;
    Ok(())
}

pub(crate) async fn clear_projections(pool: &PgPool) -> Result<(), RepositoryError> {
    let mut transaction = pool
        .begin()
        .await
        .map_err(|error| map_sqlx_error("begin AccessControl rebuild cleanup", error))?;
    sqlx::query(r#"DELETE FROM "ReadModel"."delegation_audit""#)
        .execute(&mut *transaction)
        .await
        .map_err(|error| map_sqlx_error("clear delegation audit", error))?;
    sqlx::query(r#"DELETE FROM "ReadModel"."agent_access""#)
        .execute(&mut *transaction)
        .await
        .map_err(|error| map_sqlx_error("clear AgentAccess", error))?;
    transaction
        .commit()
        .await
        .map_err(|error| map_sqlx_error("commit AccessControl rebuild cleanup", error))
}

fn decode_agent_access(
    row: sqlx::postgres::PgRow,
) -> Result<AgentAccessReadModel, RepositoryError> {
    let decode = |error: sqlx::Error| map_sqlx_error("decode AgentAccess", error);
    Ok(AgentAccessReadModel {
        id: row.try_get("Id").map_err(decode)?,
        product: row.try_get("Product").map_err(decode)?,
        role: row.try_get("Role").map_err(decode)?,
        write_targets: row
            .try_get::<Json<Vec<AccessTargetReadModel>>, _>("WriteTargets")
            .map_err(decode)?
            .0,
        read_targets: row
            .try_get::<Json<Vec<AccessTargetReadModel>>, _>("ReadTargets")
            .map_err(decode)?
            .0,
        delegations: row
            .try_get::<Json<Vec<DelegationReadModel>>, _>("Delegations")
            .map_err(decode)?
            .0,
        managers: row
            .try_get::<Json<Vec<String>>, _>("Managers")
            .map_err(decode)?
            .0,
        version: row.try_get("Version").map_err(decode)?,
    })
}

fn decode_audit(row: sqlx::postgres::PgRow) -> Result<DelegationAuditReadModel, RepositoryError> {
    let decode = |error: sqlx::Error| map_sqlx_error("decode delegation audit", error);
    Ok(DelegationAuditReadModel {
        id: row.try_get("Id").map_err(decode)?,
        at: row.try_get("At").map_err(decode)?,
        actor: row.try_get("Actor").map_err(decode)?,
        action: row.try_get("Action").map_err(decode)?,
        delegation: row.try_get::<Json<_>, _>("Delegation").map_err(decode)?.0,
    })
}

#[async_trait::async_trait]
impl access_control_application::AccessQueryRepository for PostgresAccessReadStore {
    async fn by_subject(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentAccessReadModel>, RepositoryError> {
        PostgresAccessReadStore::by_subject(self, product, role).await
    }

    async fn list(&self) -> Result<Vec<AgentAccessReadModel>, RepositoryError> {
        PostgresAccessReadStore::list(self).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_version_query_is_scoped_and_read_only() {
        assert!(PROJECTED_VERSION.starts_with("SELECT \"Version\""));
        assert!(PROJECTED_VERSION.contains("\"Product\" = $1 AND \"Role\" = $2"));
        assert!(!PROJECTED_VERSION.contains("WriteTargets"));
        for forbidden in ["INSERT", "UPDATE", "DELETE", "MERGE", "CALL"] {
            assert!(!PROJECTED_VERSION.contains(forbidden));
        }
    }
}

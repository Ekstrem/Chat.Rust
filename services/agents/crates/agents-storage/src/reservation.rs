use chrono::Utc;
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::RepositoryError;
use sqlx::PgPool;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSessionReservation {
    pub success: bool,
    pub previous_session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct AgentSessionReservationRow {
    pub product: String,
    pub role: String,
    pub session_id: String,
    pub registered_at: i64,
}

/// Command-side session reservations. Session uniqueness is enforced by PostgreSQL.
#[derive(Clone)]
pub struct AgentSessionReservationStore {
    pool: PgPool,
}

impl AgentSessionReservationStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn try_reserve(
        &self,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> Result<AgentSessionReservation, RepositoryError> {
        let existing = self.current(product, role).await?;
        let previous_session_id = existing
            .as_ref()
            .map(|reservation| reservation.session_id.clone());

        if existing
            .as_ref()
            .is_some_and(|reservation| reservation.session_id == session_id)
        {
            return Ok(AgentSessionReservation {
                success: true,
                previous_session_id,
            });
        }

        let registered_at = Utc::now().timestamp_millis();
        let result = if existing.is_none() {
            sqlx::query(
                r#"INSERT INTO "ReadModel"."agent_session_reservations"
                   ("Product", "Role", "SessionId", "RegisteredAt")
                   VALUES ($1, $2, $3, $4)"#,
            )
            .bind(product)
            .bind(role)
            .bind(session_id)
            .bind(registered_at)
            .execute(&self.pool)
            .await
        } else {
            sqlx::query(
                r#"UPDATE "ReadModel"."agent_session_reservations"
                   SET "SessionId" = $3, "RegisteredAt" = $4
                   WHERE "Product" = $1 AND "Role" = $2"#,
            )
            .bind(product)
            .bind(role)
            .bind(session_id)
            .bind(registered_at)
            .execute(&self.pool)
            .await
        };

        match result {
            Ok(_) => Ok(AgentSessionReservation {
                success: true,
                previous_session_id,
            }),
            Err(error) if is_unique_violation(&error) => Ok(AgentSessionReservation {
                success: false,
                previous_session_id,
            }),
            Err(error) => Err(map_sqlx_error("reserve Agent session", error)),
        }
    }

    pub async fn rollback(
        &self,
        product: &str,
        role: &str,
        session_id: &str,
        previous_session_id: Option<&str>,
    ) -> Result<(), RepositoryError> {
        let Some(current) = self.current(product, role).await? else {
            return Ok(());
        };
        if current.session_id != session_id {
            return Ok(());
        }

        if let Some(previous_session_id) = previous_session_id {
            sqlx::query(
                r#"UPDATE "ReadModel"."agent_session_reservations"
                   SET "SessionId" = $4
                   WHERE "Product" = $1 AND "Role" = $2 AND "SessionId" = $3"#,
            )
            .bind(product)
            .bind(role)
            .bind(session_id)
            .bind(previous_session_id)
            .execute(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("roll back Agent session reservation", error))?;
        } else {
            sqlx::query(
                r#"DELETE FROM "ReadModel"."agent_session_reservations"
                   WHERE "Product" = $1 AND "Role" = $2 AND "SessionId" = $3"#,
            )
            .bind(product)
            .bind(role)
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("roll back Agent session reservation", error))?;
        }
        Ok(())
    }

    pub async fn release(&self, product: &str, role: &str) -> Result<(), RepositoryError> {
        let deleted = sqlx::query(
            r#"DELETE FROM "ReadModel"."agent_session_reservations"
               WHERE "Product" = $1 AND "Role" = $2"#,
        )
        .bind(product)
        .bind(role)
        .execute(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("release Agent session reservation", error))?;
        // An already absent reservation is a valid no-op. A suppressed DELETE
        // can also report zero affected rows, but must not certify a release.
        if deleted.rows_affected() == 0 && self.current(product, role).await?.is_some() {
            return Err(RepositoryError::Failure(
                "Agent reservation not released".into(),
            ));
        }
        Ok(())
    }

    pub async fn current(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentSessionReservationRow>, RepositoryError> {
        sqlx::query_as::<_, AgentSessionReservationRow>(
            r#"SELECT
                   "Product" AS product,
                   "Role" AS role,
                   "SessionId" AS session_id,
                   "RegisteredAt" AS registered_at
               FROM "ReadModel"."agent_session_reservations"
               WHERE "Product" = $1 AND "Role" = $2"#,
        )
        .bind(product)
        .bind(role)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load Agent session reservation", error))
    }
}

fn is_unique_violation(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|database_error| database_error.code())
        .is_some_and(|code| code.as_ref() == "23505")
}

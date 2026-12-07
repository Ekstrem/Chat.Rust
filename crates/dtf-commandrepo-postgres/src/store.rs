use std::marker::PhantomData;

use async_trait::async_trait;
use dtf_seedworks::{
    BoundedContext, CommandRepository, DomainEventData, JsonEnvelopeValueObjectSerializer,
    RepositoryError,
};
use sqlx::{postgres::PgRow, PgConnection, PgPool, Row};
use uuid::Uuid;

use crate::{DomainEventEntry, MIGRATION_SQL};

const EVENT_COLUMNS: &str = r#"
    "Id", "Version", "CorrelationToken", "BoundedContext", "CommandName",
    "SubjectName",
    COALESCE("ChangedValueObjectsJson"::text, '[]') AS "ChangedValueObjectsJson",
    COALESCE("Result", '') AS "Result", "CreatedAt"
"#;

const INSERT_EVENT: &str = r#"
    INSERT INTO "Commands"."DomainEvents" (
        "Id", "Version", "CorrelationToken", "BoundedContext", "CommandName",
        "SubjectName", "ChangedValueObjectsJson", "Result", "CreatedAt"
    ) VALUES ($1, $2, $3, $4, $5, $6, $7::jsonb, $8, $9)
"#;

const CURRENT_VERSION: &str = r#"
    SELECT COALESCE(MAX("Version"), 0)
    FROM "Commands"."DomainEvents"
    WHERE "Id" = $1 AND "BoundedContext" = $2
"#;

/// Applies the baseline `Commands` schema without sqlx compile-time macros.
/// Existing tables are not altered; use a normal migration tool for upgrades.
pub async fn migrate(pool: &PgPool) -> Result<(), RepositoryError> {
    sqlx::raw_sql(MIGRATION_SQL)
        .execute(pool)
        .await
        .map_err(|error| failure("apply Commands schema migration", error))?;
    Ok(())
}

/// Async append/read Event Store bound to one bounded context.
pub struct PostgresEventStore<BC: BoundedContext> {
    pool: PgPool,
    serializer: JsonEnvelopeValueObjectSerializer,
    bounded_context: PhantomData<fn() -> BC>,
}

impl<BC: BoundedContext> Clone for PostgresEventStore<BC> {
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            serializer: self.serializer.clone(),
            bounded_context: PhantomData,
        }
    }
}

impl<BC: BoundedContext> PostgresEventStore<BC> {
    pub fn new(pool: PgPool, serializer: JsonEnvelopeValueObjectSerializer) -> Self {
        Self {
            pool,
            serializer,
            bounded_context: PhantomData,
        }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn serializer(&self) -> &JsonEnvelopeValueObjectSerializer {
        &self.serializer
    }

    pub fn bounded_context_name() -> &'static str {
        BC::description().context_name
    }

    pub async fn run_migrations(&self) -> Result<(), RepositoryError> {
        migrate(&self.pool).await
    }

    /// Appends an event after atomically checking its acted-on version.
    ///
    /// A transaction-scoped advisory lock serializes Rust writers for the same
    /// aggregate. The persisted row still contains only the resulting command
    /// version; the acted-on value is used solely for this optimistic check.
    pub async fn save(&self, event: &DomainEventData<BC>) -> Result<(), RepositoryError> {
        let entry = DomainEventEntry::from_event(event, &self.serializer)
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| failure("begin event append", error))?;

        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(advisory_lock_key(event.id))
            .execute(&mut *transaction)
            .await
            .map_err(|error| failure("lock aggregate event stream", error))?;

        let correlated = sqlx::query_as::<_, (Uuid, i64)>(
            r#"SELECT "Id", "Version" FROM "Commands"."DomainEvents"
               WHERE "CorrelationToken" = $1"#,
        )
        .bind(event.command.correlation_token)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(|error| failure("read idempotency token", error))?;
        if let Some((existing_id, existing_version)) = correlated {
            if existing_id == event.id && existing_version == event.command.version {
                return Ok(());
            }
            return Err(RepositoryError::Failure(
                "correlation token is already assigned to another event".to_owned(),
            ));
        }

        let actual_version = sqlx::query_scalar::<_, i64>(CURRENT_VERSION)
            .bind(event.id)
            .bind(Self::bounded_context_name())
            .fetch_one(&mut *transaction)
            .await
            .map_err(|error| failure("read current aggregate version", error))?;

        if actual_version != event.version {
            return Err(RepositoryError::Concurrency {
                aggregate_id: event.id,
                expected: event.version,
                actual: actual_version,
            });
        }

        insert_entry(&mut transaction, &entry)
            .await
            .map_err(|error| failure("insert domain event", error))?;
        transaction
            .commit()
            .await
            .map_err(|error| failure("commit domain event", error))?;

        tracing::debug!(
            aggregate_id = %event.id,
            resulting_version = event.command.version,
            bounded_context = Self::bounded_context_name(),
            "domain event appended"
        );
        Ok(())
    }

    /// Loads and deserializes a complete aggregate stream in resulting-version
    /// order. See the crate documentation for the lossy acted-on version mapping.
    pub async fn load(&self, id: Uuid) -> Result<Vec<DomainEventData<BC>>, RepositoryError> {
        let entries = self.load_entries(id).await?;
        entries
            .iter()
            .map(|entry| {
                entry
                    .to_event::<BC>(&self.serializer)
                    .map_err(|error| RepositoryError::Failure(error.to_string()))
            })
            .collect()
    }

    /// Loads raw .NET-compatible rows for one aggregate and bounded context.
    pub async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM \"Commands\".\"DomainEvents\" \
             WHERE \"Id\" = $1 AND \"BoundedContext\" = $2 ORDER BY \"Version\""
        );
        sqlx::query(&sql)
            .bind(id)
            .bind(Self::bounded_context_name())
            .fetch_all(&self.pool)
            .await
            .map_err(|error| failure("load aggregate event stream", error))
            .and_then(|rows| decode_entries(&rows))
    }

    /// Loads history through the requested resulting version (inclusive).
    pub async fn load_entries_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM \"Commands\".\"DomainEvents\" \
             WHERE \"Id\" = $1 AND \"BoundedContext\" = $2 AND \"Version\" <= $3 \
             ORDER BY \"Version\""
        );
        sqlx::query(&sql)
            .bind(id)
            .bind(Self::bounded_context_name())
            .bind(version)
            .fetch_all(&self.pool)
            .await
            .map_err(|error| failure("load aggregate history through version", error))
            .and_then(|rows| decode_entries(&rows))
    }

    /// Finds the unique correlated event in this bounded context. The ORDER BY
    /// also makes reads deterministic if a legacy database allowed duplicates.
    pub async fn get_entry_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventEntry>, RepositoryError> {
        let sql = format!(
            "SELECT {EVENT_COLUMNS} FROM \"Commands\".\"DomainEvents\" \
             WHERE \"CorrelationToken\" = $1 AND \"BoundedContext\" = $2 \
             ORDER BY \"Version\", \"Id\" LIMIT 1"
        );
        sqlx::query(&sql)
            .bind(correlation_token)
            .bind(Self::bounded_context_name())
            .fetch_optional(&self.pool)
            .await
            .map_err(|error| failure("load event by correlation token", error))
            .and_then(|row| {
                row.as_ref()
                    .map(decode_entry)
                    .transpose()
                    .map_err(|error| failure("decode correlated event", error))
            })
    }

    pub(crate) async fn read_rebuild_batch(
        &self,
        after: Option<(i64, Uuid)>,
        limit: u32,
    ) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        let mut query = format!(
            "SELECT {EVENT_COLUMNS} FROM \"Commands\".\"DomainEvents\" \
             WHERE \"BoundedContext\" = $1"
        );
        if after.is_some() {
            query.push_str(" AND (\"Version\" > $2 OR (\"Version\" = $2 AND \"Id\" > $3))");
        }
        query.push_str(" ORDER BY \"Version\", \"Id\" LIMIT $");
        query.push_str(if after.is_some() { "4" } else { "2" });

        let mut query = sqlx::query(&query).bind(Self::bounded_context_name());
        if let Some((version, id)) = after {
            query = query.bind(version).bind(id);
        }
        query
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(|error| failure("read bounded-context rebuild batch", error))
            .and_then(|rows| decode_entries(&rows))
    }
}

#[async_trait]
impl<BC: BoundedContext> CommandRepository<BC> for PostgresEventStore<BC> {
    async fn save_event(&self, event: &DomainEventData<BC>) -> Result<(), RepositoryError> {
        self.save(event).await
    }

    async fn load_events(&self, id: Uuid) -> Result<Vec<DomainEventData<BC>>, RepositoryError> {
        self.load(id).await
    }
}

async fn insert_entry(
    connection: &mut PgConnection,
    entry: &DomainEventEntry,
) -> Result<(), sqlx::Error> {
    let changed_value_objects =
        serde_json::from_str::<serde_json::Value>(&entry.changed_value_objects_json)
            .map_err(|error| sqlx::Error::Encode(Box::new(error)))?;

    sqlx::query(INSERT_EVENT)
        .bind(entry.id)
        .bind(entry.version)
        .bind(entry.correlation_token)
        .bind(&entry.bounded_context)
        .bind(&entry.command_name)
        .bind(&entry.subject_name)
        .bind(changed_value_objects)
        .bind(&entry.result)
        .bind(entry.created_at)
        .execute(connection)
        .await?;
    Ok(())
}

fn advisory_lock_key(id: Uuid) -> i64 {
    // A 64-bit prefix can collide, but collisions only add serialization.
    let mut bytes = [0_u8; 8];
    bytes.copy_from_slice(&id.as_bytes()[..8]);
    i64::from_be_bytes(bytes)
}

fn decode_entries(rows: &[PgRow]) -> Result<Vec<DomainEventEntry>, RepositoryError> {
    rows.iter()
        .map(decode_entry)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| failure("decode PostgreSQL event rows", error))
}

fn decode_entry(row: &PgRow) -> Result<DomainEventEntry, sqlx::Error> {
    Ok(DomainEventEntry {
        id: row.try_get("Id")?,
        version: row.try_get("Version")?,
        correlation_token: row.try_get("CorrelationToken")?,
        bounded_context: row.try_get("BoundedContext")?,
        command_name: row.try_get("CommandName")?,
        subject_name: row.try_get("SubjectName")?,
        changed_value_objects_json: row.try_get("ChangedValueObjectsJson")?,
        result: row.try_get("Result")?,
        created_at: row.try_get("CreatedAt")?,
    })
}

fn failure(operation: &str, error: sqlx::Error) -> RepositoryError {
    RepositoryError::Failure(format!("{operation}: {error}"))
}

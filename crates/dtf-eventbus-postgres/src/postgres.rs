use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, RwLock,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use dtf_eventbus_core::DomainEventEnvelope;
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, DomainEventData, EventBusConsumer, EventBusError,
    EventBusProducer, EventHandlerRole, JsonEnvelopeValueObjectSerializer,
};
use sqlx::{postgres::PgRow, PgConnection, PgPool, Row};
use tokio::{
    sync::{watch, Mutex},
    task::{JoinHandle, JoinSet},
};
use uuid::Uuid;

use crate::options::{index_name, qualified_table, quote_identifier};
use crate::PostgresEventBusOptions;

/// A real sqlx PostgreSQL outbox producer and polling consumer for one context.
///
/// Construction only validates options; it performs no network I/O. Register
/// handlers with [`EventBusConsumer::subscribe`], then call [`Self::start_consuming`].
/// The start method runs [`Self::migrate`] when `auto_create_table` is enabled.
pub struct PostgresEventBus<BC: BoundedContext> {
    pool: PgPool,
    options: PostgresEventBusOptions,
    serializer: JsonEnvelopeValueObjectSerializer,
    sql: OutboxSql,
    dispatcher: Arc<Dispatcher<BC>>,
    consumer_state: Mutex<ConsumerState>,
    stop_tx: watch::Sender<bool>,
    stopped: AtomicBool,
}

#[derive(Default)]
struct ConsumerState {
    started: bool,
    task: Option<JoinHandle<()>>,
}

impl<BC: BoundedContext> PostgresEventBus<BC> {
    pub fn new(
        pool: PgPool,
        options: PostgresEventBusOptions,
        serializer: JsonEnvelopeValueObjectSerializer,
    ) -> Result<Self, EventBusError> {
        options.validate()?;
        let sql = OutboxSql::new(&options);
        let (stop_tx, _) = watch::channel(false);
        Ok(Self {
            pool,
            options,
            serializer,
            sql,
            dispatcher: Arc::new(Dispatcher::default()),
            consumer_state: Mutex::new(ConsumerState::default()),
            stop_tx,
            stopped: AtomicBool::new(false),
        })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn options(&self) -> &PostgresEventBusOptions {
        &self.options
    }

    pub fn context_name() -> &'static str {
        BC::description().context_name
    }

    /// Creates the configured schema, outbox table, and partial polling index.
    /// Existing objects are not altered; use a normal migration tool for upgrades.
    pub async fn migrate(&self) -> Result<(), EventBusError> {
        sqlx::raw_sql(&self.sql.migration)
            .execute(&self.pool)
            .await
            .map_err(|error| sqlx_error("apply PostgreSQL outbox migration", error))?;
        Ok(())
    }

    /// Inserts into the caller's connection without committing it.
    ///
    /// Pass `&mut *transaction` after writing the business record. Committing or
    /// rolling back that transaction then atomically determines both outcomes.
    pub async fn publish_in_transaction(
        &self,
        connection: &mut PgConnection,
        event: DomainEventData<BC>,
    ) -> Result<(), EventBusError> {
        self.ensure_running()?;
        let envelope = DomainEventEnvelope::from_event(&event, &self.serializer)
            .map_err(|error| mapping_error("serialize PostgreSQL outbox event", error))?;
        insert_envelope(connection, &self.sql.insert, &envelope).await
    }

    /// Starts the idempotent polling worker. Poll errors are logged and retried.
    pub async fn start_consuming(&self) -> Result<(), EventBusError> {
        self.ensure_running()?;
        let mut state = self.consumer_state.lock().await;
        if state.started {
            return Ok(());
        }
        if self.options.auto_create_table {
            self.migrate().await?;
        }
        // Shutdown may have begun while migration was awaiting the database.
        self.ensure_running()?;

        let pool = self.pool.clone();
        let options = self.options.clone();
        let serializer = self.serializer.clone();
        let sql = self.sql.clone();
        let dispatcher = Arc::clone(&self.dispatcher);
        let stop = self.stop_tx.subscribe();
        state.task = Some(tokio::spawn(async move {
            consume_loop(pool, options, serializer, sql, dispatcher, stop).await;
        }));
        state.started = true;
        tracing::info!(
            bounded_context = Self::context_name(),
            polling_interval = ?self.options.polling_interval,
            "PostgreSQL outbox consumer started"
        );
        Ok(())
    }

    /// Stops polling, finishes an in-flight batch, and drains tracked projections.
    /// Subsequent publish, subscribe, and start calls fail. This method is idempotent.
    pub async fn shutdown(&self) -> Result<(), EventBusError> {
        self.stopped.store(true, Ordering::Release);
        self.stop_tx.send_replace(true);
        let task = {
            let mut state = self.consumer_state.lock().await;
            state.started = false;
            state.task.take()
        };

        let mut result = Ok(());
        if let Some(task) = task {
            if let Err(error) = task.await {
                result = Err(EventBusError::Failure(format!(
                    "PostgreSQL outbox consumer task failed: {error}"
                )));
            }
        }
        self.dispatcher.wait_for_idle().await;
        result
    }

    fn ensure_running(&self) -> Result<(), EventBusError> {
        if self.stopped.load(Ordering::Acquire) {
            Err(EventBusError::Failure(
                "PostgreSQL event bus has been shut down".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

impl<BC: BoundedContext> Drop for PostgresEventBus<BC> {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.stop_tx.send_replace(true);
        // Drop cannot await. Use shutdown() to finish a batch and drain projections.
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusProducer<BC> for PostgresEventBus<BC> {
    async fn publish(&self, event: DomainEventData<BC>) -> Result<(), EventBusError> {
        self.ensure_running()?;
        let envelope = DomainEventEnvelope::from_event(&event, &self.serializer)
            .map_err(|error| mapping_error("serialize PostgreSQL outbox event", error))?;
        let mut connection =
            self.pool.acquire().await.map_err(|error| {
                sqlx_error("acquire PostgreSQL outbox publisher connection", error)
            })?;
        insert_envelope(&mut connection, &self.sql.insert, &envelope).await
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusConsumer<BC> for PostgresEventBus<BC> {
    async fn subscribe(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError> {
        self.ensure_running()?;
        self.dispatcher.add_handler(handler)
    }
}

#[derive(Clone)]
struct OutboxSql {
    migration: String,
    insert: String,
    select: String,
    mark_processed: String,
}

impl OutboxSql {
    fn new(options: &PostgresEventBusOptions) -> Self {
        let schema = quote_identifier(&options.schema_name);
        let table = qualified_table(options);
        let index = quote_identifier(&index_name(&options.table_name));
        let migration = format!(
            r#"
CREATE SCHEMA IF NOT EXISTS {schema};
CREATE TABLE IF NOT EXISTS {table} (
    id UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    bounded_context TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    version BIGINT NOT NULL,
    correlation_token UUID NOT NULL,
    command_name TEXT NOT NULL,
    subject_name TEXT NOT NULL,
    command_version BIGINT NOT NULL,
    changed_value_objects JSONB NOT NULL DEFAULT '{{}}',
    result TEXT NOT NULL,
    reason TEXT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    processed_at TIMESTAMPTZ NULL
);
CREATE INDEX IF NOT EXISTS {index}
    ON {table} (created_at, id) WHERE processed_at IS NULL;
"#
        );
        let insert = format!(
            r#"INSERT INTO {table}
    (bounded_context, aggregate_id, version, correlation_token,
     command_name, subject_name, command_version,
     changed_value_objects, result, reason, created_at)
VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)"#
        );
        let select = format!(
            r#"SELECT id, bounded_context, aggregate_id, version, correlation_token,
       command_name, subject_name, command_version,
       changed_value_objects::text AS changed_value_objects, result, reason, created_at
FROM {table}
WHERE processed_at IS NULL AND bounded_context = $1
ORDER BY created_at, id
LIMIT $2
FOR UPDATE SKIP LOCKED"#
        );
        let mark_processed = format!(
            "UPDATE {table} SET processed_at = NOW() WHERE id = $1 AND processed_at IS NULL"
        );
        Self {
            migration,
            insert,
            select,
            mark_processed,
        }
    }
}

async fn insert_envelope(
    connection: &mut PgConnection,
    sql: &str,
    envelope: &DomainEventEnvelope,
) -> Result<(), EventBusError> {
    let changed_value_objects = serde_json::from_str::<serde_json::Value>(
        &envelope.changed_value_objects_json,
    )
    .map_err(|error| {
        EventBusError::Failure(format!(
            "encode PostgreSQL outbox changed value objects as JSONB: {error}"
        ))
    })?;
    let result = sqlx::query(sql)
        .bind(&envelope.bounded_context)
        .bind(envelope.aggregate_id)
        .bind(envelope.version)
        .bind(envelope.correlation_token)
        .bind(&envelope.command_name)
        .bind(&envelope.subject_name)
        .bind(envelope.command_version)
        .bind(changed_value_objects)
        .bind(&envelope.result)
        .bind(&envelope.reason)
        .bind(envelope.created_at)
        .execute(connection)
        .await
        .map_err(|error| sqlx_error("insert PostgreSQL outbox event", error))?;
    if result.rows_affected() != 1 {
        return Err(EventBusError::Failure(format!(
            "PostgreSQL outbox INSERT affected {} rows instead of one",
            result.rows_affected()
        )));
    }
    Ok(())
}

struct OutboxRow {
    id: Uuid,
    aggregate_id: Uuid,
    version: i64,
    correlation_token: Uuid,
    bounded_context: String,
    command_name: String,
    subject_name: String,
    command_version: i64,
    changed_value_objects: String,
    result: String,
    reason: Option<String>,
    created_at: DateTime<Utc>,
}

impl OutboxRow {
    fn from_pg_row(row: &PgRow) -> Result<Self, sqlx::Error> {
        Ok(Self {
            id: row.try_get("id")?,
            aggregate_id: row.try_get("aggregate_id")?,
            version: row.try_get("version")?,
            correlation_token: row.try_get("correlation_token")?,
            bounded_context: row.try_get("bounded_context")?,
            command_name: row.try_get("command_name")?,
            subject_name: row.try_get("subject_name")?,
            command_version: row.try_get("command_version")?,
            changed_value_objects: row.try_get("changed_value_objects")?,
            result: row.try_get("result")?,
            reason: row.try_get("reason")?,
            created_at: row.try_get("created_at")?,
        })
    }

    fn into_envelope(self) -> DomainEventEnvelope {
        DomainEventEnvelope {
            aggregate_id: self.aggregate_id,
            version: self.version,
            correlation_token: self.correlation_token,
            bounded_context: self.bounded_context,
            command_name: self.command_name,
            subject_name: self.subject_name,
            command_version: self.command_version,
            changed_value_objects_json: self.changed_value_objects,
            result: self.result,
            reason: self.reason.unwrap_or_default(),
            created_at: self.created_at,
        }
    }
}

async fn consume_loop<BC: BoundedContext>(
    pool: PgPool,
    options: PostgresEventBusOptions,
    serializer: JsonEnvelopeValueObjectSerializer,
    sql: OutboxSql,
    dispatcher: Arc<Dispatcher<BC>>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        if *stop.borrow() {
            return;
        }

        // Deliberately do not select on shutdown here: an in-flight locked batch
        // and its durable handlers are allowed to reach commit or rollback.
        let wait_before_next_poll = match poll_batch(
            &pool,
            &options,
            &serializer,
            &sql,
            &dispatcher,
        )
        .await
        {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => {
                tracing::error!(
                    bounded_context = BC::description().context_name,
                    error = %error,
                    "PostgreSQL outbox poll failed; the transaction was rolled back and will be retried"
                );
                true
            }
        };

        if *stop.borrow() || !wait_before_next_poll {
            if *stop.borrow() {
                return;
            }
            continue;
        }
        tokio::select! {
            biased;
            _ = stop.changed() => return,
            _ = tokio::time::sleep(options.polling_interval) => {}
        }
    }
}

async fn poll_batch<BC: BoundedContext>(
    pool: &PgPool,
    options: &PostgresEventBusOptions,
    serializer: &JsonEnvelopeValueObjectSerializer,
    sql: &OutboxSql,
    dispatcher: &Dispatcher<BC>,
) -> Result<usize, EventBusError> {
    let mut transaction = pool
        .begin()
        .await
        .map_err(|error| sqlx_error("begin PostgreSQL outbox poll transaction", error))?;
    let rows = sqlx::query(&sql.select)
        .bind(BC::description().context_name)
        .bind(i64::from(options.batch_size))
        .fetch_all(&mut *transaction)
        .await
        .map_err(|error| sqlx_error("lock PostgreSQL outbox batch", error))?;
    let count = rows.len();
    let mut pending_projections = Vec::with_capacity(count);

    for row in rows {
        let row = OutboxRow::from_pg_row(&row)
            .map_err(|error| sqlx_error("decode PostgreSQL outbox row", error))?;
        let row_id = row.id;
        let event = row
            .into_envelope()
            .to_event::<BC>(serializer)
            .map_err(|error| mapping_error("map PostgreSQL outbox event", error))?;

        // No UPDATE occurs before every durable handler for this event succeeds.
        let pending = dispatcher.run_durable(event).await?;
        let result = sqlx::query(&sql.mark_processed)
            .bind(row_id)
            .execute(&mut *transaction)
            .await
            .map_err(|error| sqlx_error("mark PostgreSQL outbox event processed", error))?;
        if result.rows_affected() != 1 {
            return Err(EventBusError::Failure(format!(
                "PostgreSQL outbox processed_at UPDATE for event {row_id} affected {} rows",
                result.rows_affected()
            )));
        }
        pending_projections.push(pending);
    }

    transaction
        .commit()
        .await
        .map_err(|error| sqlx_error("commit PostgreSQL outbox batch", error))?;

    // Projection failures do not change processed_at and are not redelivered.
    for pending in pending_projections {
        dispatcher.start_projections(pending).await;
    }
    Ok(count)
}

pub(crate) struct Dispatcher<BC: BoundedContext> {
    handlers: RwLock<Vec<Arc<dyn AsyncDomainEventHandler<BC>>>>,
    projection_tasks: Mutex<JoinSet<()>>,
}

impl<BC: BoundedContext> Default for Dispatcher<BC> {
    fn default() -> Self {
        Self {
            handlers: RwLock::new(Vec::new()),
            projection_tasks: Mutex::new(JoinSet::new()),
        }
    }
}

impl<BC: BoundedContext> Dispatcher<BC> {
    pub(crate) fn add_handler(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError> {
        self.handlers
            .write()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .push(handler);
        Ok(())
    }

    /// Runs durable handlers sequentially and returns projections still unstarted.
    /// The caller must commit processed_at before calling `start_projections`.
    pub(crate) async fn run_durable(
        &self,
        event: DomainEventData<BC>,
    ) -> Result<PendingProjections<BC>, EventBusError> {
        let handlers = self
            .handlers
            .read()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .clone();
        let (durable, projections): (Vec<_>, Vec<_>) = handlers
            .into_iter()
            .partition(|handler| handler.role() == EventHandlerRole::Durable);
        let event = Arc::new(event);
        for handler in durable {
            handler.handle(Arc::clone(&event)).await.map_err(|error| {
                EventBusError::Failure(format!(
                    "durable PostgreSQL outbox handler failed for event {}: {error}",
                    event.id
                ))
            })?;
        }
        Ok(PendingProjections { event, projections })
    }

    pub(crate) async fn start_projections(&self, pending: PendingProjections<BC>) {
        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.try_join_next() {
            log_projection_task_result(result);
        }
        for handler in pending.projections {
            let event = Arc::clone(&pending.event);
            tasks.spawn(async move {
                if let Err(error) = handler.handle(Arc::clone(&event)).await {
                    tracing::error!(
                        event_id = %event.id,
                        error = %error,
                        "PostgreSQL outbox projection handler failed"
                    );
                }
            });
        }
    }

    pub(crate) async fn wait_for_idle(&self) {
        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.join_next().await {
            log_projection_task_result(result);
        }
    }
}

pub(crate) struct PendingProjections<BC: BoundedContext> {
    event: Arc<DomainEventData<BC>>,
    projections: Vec<Arc<dyn AsyncDomainEventHandler<BC>>>,
}

fn log_projection_task_result(result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        tracing::error!(error = %error, "PostgreSQL outbox projection task failed");
    }
}

fn sqlx_error(operation: &str, error: sqlx::Error) -> EventBusError {
    EventBusError::Failure(format!("{operation}: {error}"))
}

fn mapping_error(operation: &str, error: impl std::fmt::Display) -> EventBusError {
    EventBusError::Failure(format!("{operation}: {error}"))
}

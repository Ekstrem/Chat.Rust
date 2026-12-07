//! Explicit integration tests for an already running PostgreSQL instance.
//!
//! These tests are ignored by default. When `--ignored` is supplied, a missing
//! `DTF_TEST_POSTGRES` or an unavailable database is a hard test failure.

use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

use async_trait::async_trait;
use dtf_eventbus_postgres::{PostgresEventBus, PostgresEventBusOptions};
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, BoundedContextDescription, CommandToAggregate,
    DomainEventData, DomainOperationResult, EventBusConsumer, EventBusError, EventBusProducer,
    EventHandlerError, EventHandlerRole, JsonEnvelopeValueObjectSerializer, ValueObjectMap,
    ValueObjectTypeRegistry,
};
use serde::{Deserialize, Serialize};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tokio::sync::mpsc;
use uuid::Uuid;

enum DeliberatelyUnrelatedRustTypeName {}
impl BoundedContext for DeliberatelyUnrelatedRustTypeName {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "PostgresOutboxIntegration",
            microservice_version: 1,
        }
    }
}

type Context = DeliberatelyUnrelatedRustTypeName;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
#[serde(transparent)]
struct DynamicValue(serde_json::Value);

fn serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(
        ValueObjectTypeRegistry::new().with_at::<DynamicValue>("Root", "DynamicValue"),
    )
}

fn event() -> DomainEventData<Context> {
    let mut changed = ValueObjectMap::new();
    changed.insert(
        "Root".to_owned(),
        Box::new(DynamicValue(serde_json::json!({"value": "payload"}))),
    );
    DomainEventData::new(
        Uuid::new_v4(),
        1,
        CommandToAggregate::commit(Uuid::new_v4(), "Create", "subject", 2),
        changed,
        DomainOperationResult::Success,
        String::new(),
    )
}

fn options(schema_name: String) -> PostgresEventBusOptions {
    PostgresEventBusOptions {
        schema_name,
        table_name: "events".to_owned(),
        polling_interval: Duration::from_millis(20),
        batch_size: 10,
        auto_create_table: true,
    }
}

async fn pool_from_required_environment() -> PgPool {
    let database_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("DTF_TEST_POSTGRES is required when explicitly running ignored integration tests");
    PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("the PostgreSQL database supplied for explicit integration testing is unavailable")
}

fn unique_schema() -> String {
    format!("dtf_outbox_{}", Uuid::new_v4().simple())
}

fn quoted(name: &str) -> String {
    format!("\"{name}\"")
}

async fn outbox_count(pool: &PgPool, schema: &str) -> i64 {
    let sql = format!(
        "SELECT COUNT(*) FROM {}.{}",
        quoted(schema),
        quoted("events")
    );
    sqlx::query_scalar::<_, i64>(&sql)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn drop_schema(pool: &PgPool, schema: &str) {
    sqlx::raw_sql(&format!("DROP SCHEMA IF EXISTS {} CASCADE", quoted(schema)))
        .execute(pool)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires DTF_TEST_POSTGRES; absence or unavailability is a failure when selected"]
async fn publish_is_atomic_with_the_callers_business_transaction() {
    let pool = pool_from_required_environment().await;
    let schema = unique_schema();
    let bus = PostgresEventBus::<Context>::new(pool.clone(), options(schema.clone()), serializer())
        .unwrap();
    bus.migrate().await.unwrap();
    let business_table = format!("{}.{}", quoted(&schema), quoted("business_records"));
    sqlx::query(&format!(
        "CREATE TABLE {business_table} (id UUID PRIMARY KEY, payload TEXT NOT NULL)"
    ))
    .execute(&pool)
    .await
    .unwrap();

    let rolled_back = event();
    let rolled_back_id = rolled_back.id;
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query(&format!(
        "INSERT INTO {business_table} (id, payload) VALUES ($1, 'rolled back')"
    ))
    .bind(rolled_back_id)
    .execute(&mut *transaction)
    .await
    .unwrap();
    bus.publish_in_transaction(&mut transaction, rolled_back)
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert_eq!(outbox_count(&pool, &schema).await, 0);
    let business_count = sqlx::query_scalar::<_, i64>(&format!(
        "SELECT COUNT(*) FROM {business_table} WHERE id = $1"
    ))
    .bind(rolled_back_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(business_count, 0);

    let committed = event();
    let committed_id = committed.id;
    let mut transaction = pool.begin().await.unwrap();
    sqlx::query(&format!(
        "INSERT INTO {business_table} (id, payload) VALUES ($1, 'committed')"
    ))
    .bind(committed_id)
    .execute(&mut *transaction)
    .await
    .unwrap();
    bus.publish_in_transaction(&mut transaction, committed)
        .await
        .unwrap();
    transaction.commit().await.unwrap();
    assert_eq!(outbox_count(&pool, &schema).await, 1);

    EventBusProducer::publish(&bus, event()).await.unwrap();
    assert_eq!(outbox_count(&pool, &schema).await, 2);

    drop_schema(&pool, &schema).await;
    pool.close().await;
}

struct RetryOnceDurable {
    attempts: Arc<AtomicUsize>,
}

#[async_trait]
impl AsyncDomainEventHandler<Context> for RetryOnceDurable {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(&self, _event: Arc<DomainEventData<Context>>) -> Result<(), EventHandlerError> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt == 1 {
            Err(EventHandlerError::Failure(
                "intentional first-attempt failure".to_owned(),
            ))
        } else {
            Ok(())
        }
    }
}

struct ProjectionObserver {
    pool: PgPool,
    outbox_table: String,
    correlation_token: Uuid,
    sender: mpsc::UnboundedSender<(Uuid, bool)>,
}

#[async_trait]
impl AsyncDomainEventHandler<Context> for ProjectionObserver {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }

    async fn handle(&self, event: Arc<DomainEventData<Context>>) -> Result<(), EventHandlerError> {
        let sql = format!(
            "SELECT processed_at IS NOT NULL FROM {} WHERE correlation_token = $1",
            self.outbox_table
        );
        let processed = sqlx::query_scalar::<_, bool>(&sql)
            .bind(self.correlation_token)
            .fetch_one(&self.pool)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))?;
        self.sender
            .send((event.id, processed))
            .map_err(|_| EventHandlerError::Failure("test receiver closed".to_owned()))
    }
}

#[tokio::test]
#[ignore = "requires DTF_TEST_POSTGRES; absence or unavailability is a failure when selected"]
async fn failed_durable_delivery_is_retried_and_projection_observes_commit() {
    let pool = pool_from_required_environment().await;
    let schema = unique_schema();
    let bus = PostgresEventBus::<Context>::new(pool.clone(), options(schema.clone()), serializer())
        .unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    EventBusConsumer::subscribe(
        &bus,
        Arc::new(RetryOnceDurable {
            attempts: Arc::clone(&attempts),
        }),
    )
    .await
    .unwrap();

    let published = event();
    let published_id = published.id;
    let correlation_token = published.command.correlation_token;
    let (sender, mut receiver) = mpsc::unbounded_channel();
    let outbox_table = format!("{}.{}", quoted(&schema), quoted("events"));
    EventBusConsumer::subscribe(
        &bus,
        Arc::new(ProjectionObserver {
            pool: pool.clone(),
            outbox_table,
            correlation_token,
            sender,
        }),
    )
    .await
    .unwrap();
    bus.start_consuming().await.unwrap();
    bus.start_consuming().await.unwrap();
    EventBusProducer::publish(&bus, published).await.unwrap();

    let (projected_id, processed_before_projection) =
        tokio::time::timeout(Duration::from_secs(10), receiver.recv())
            .await
            .expect("outbox delivery did not complete before the integration-test deadline")
            .expect("projection sender closed without delivering the event");
    assert_eq!(projected_id, published_id);
    assert!(processed_before_projection);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);

    bus.shutdown().await.unwrap();
    bus.shutdown().await.unwrap();
    assert!(matches!(
        EventBusProducer::publish(&bus, event()).await,
        Err(EventBusError::Failure(_))
    ));
    drop_schema(&pool, &schema).await;
    pool.close().await;
}

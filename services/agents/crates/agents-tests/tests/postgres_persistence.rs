use agents_domain::{AgentAggregate, AgentAnemicModel, Aggregate};
use agents_domain_services::agents_value_object_serializer;
use agents_internal_contracts::agent_id;
use agents_storage::{AgentEventSerializer, AgentRegistryFactory, PostgresAgentsStore};
use chrono::{DateTime, Utc};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{AnemicModelRepository, CommandToAggregate, RepositoryError};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

const EVENTS_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/Agents/golden/domain-events.json");

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct EntryJson {
    id: Uuid,
    version: i64,
    correlation_token: Uuid,
    bounded_context: String,
    command_name: String,
    subject_name: String,
    changed_value_objects_json: String,
    result: String,
    created_at: DateTime<Utc>,
}

impl From<&DomainEventEntry> for EntryJson {
    fn from(value: &DomainEventEntry) -> Self {
        Self {
            id: value.id,
            version: value.version,
            correlation_token: value.correlation_token,
            bounded_context: value.bounded_context.clone(),
            command_name: value.command_name.clone(),
            subject_name: value.subject_name.clone(),
            changed_value_objects_json: value.changed_value_objects_json.clone(),
            result: value.result.clone(),
            created_at: value.created_at,
        }
    }
}

impl From<EntryJson> for DomainEventEntry {
    fn from(value: EntryJson) -> Self {
        Self {
            id: value.id,
            version: value.version,
            correlation_token: value.correlation_token,
            bounded_context: value.bounded_context,
            command_name: value.command_name,
            subject_name: value.subject_name,
            changed_value_objects_json: value.changed_value_objects_json,
            result: value.result,
            created_at: value.created_at,
        }
    }
}

fn golden_entries() -> Vec<DomainEventEntry> {
    serde_json::from_str::<Vec<EntryJson>>(EVENTS_GOLDEN)
        .unwrap()
        .into_iter()
        .map(Into::into)
        .collect()
}

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for Agents PostgreSQL tests");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_test_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{database}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url
        .rsplit_once('/')
        .expect("database URL must contain a path");
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    format!("{base}/{database}?{query}")
}

async fn insert_entry(pool: &PgPool, entry: &DomainEventEntry) {
    sqlx::query(
        r#"INSERT INTO "Commands"."DomainEvents" (
        "Id", "Version", "CorrelationToken", "BoundedContext", "CommandName",
        "SubjectName", "ChangedValueObjectsJson", "Result", "CreatedAt"
    ) VALUES ($1,$2,$3,$4,$5,$6,$7::jsonb,$8,$9)"#,
    )
    .bind(entry.id)
    .bind(entry.version)
    .bind(entry.correlation_token)
    .bind(&entry.bounded_context)
    .bind(&entry.command_name)
    .bind(&entry.subject_name)
    .bind(&entry.changed_value_objects_json)
    .bind(&entry.result)
    .bind(entry.created_at)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn dotnet_rows_rehydrate_project_rebuild_and_ignore_stale_versions() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    for entry in &entries {
        insert_entry(store.event_store().pool(), entry).await;
    }

    let states = store.repository().get_by_id(entries[0].id).await.unwrap();
    assert_eq!(states.len(), 3);
    assert!(states.last().unwrap().state.is_removed());
    assert!(states.last().unwrap().binding().is_none());
    let model = AgentEventSerializer::rehydrate(&entries, &agents_value_object_serializer())
        .unwrap()
        .unwrap();
    assert_eq!(model.version, 3_000);

    for entry in &entries {
        store.projection_writer().apply_entry(entry).await.unwrap();
    }
    let incremental = store
        .read_store()
        .by_id(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incremental.state, "Removed");
    assert_eq!(incremental.session_id, None);
    assert_eq!(store.read_store().list(None).await.unwrap().len(), 0);

    assert_eq!(store.rebuild().await.unwrap(), 3);
    let rebuilt = store
        .read_store()
        .by_id(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rebuilt, incremental);

    let writer = store.projection_writer();
    let (left, right) = tokio::join!(
        writer.apply_entry(&entries[1]),
        writer.apply_entry(&entries[1])
    );
    left.unwrap();
    right.unwrap();
    writer.apply_entry(&entries[0]).await.unwrap();
    assert_eq!(
        store
            .read_store()
            .by_id(entries[0].id)
            .await
            .unwrap()
            .unwrap(),
        incremental
    );

    assert_eq!(store.rebuild().await.unwrap(), 3);
    store
        .projection_writer()
        .apply_entry(&entries[2])
        .await
        .unwrap();
    let out_of_order = store
        .read_store()
        .by_id(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out_of_order, incremental);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn reservation_race_rollback_and_release_follow_dotnet_semantics() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let reservations = store.reservations();

    let first = reservations
        .try_reserve("Chat", "@BE", "session-a")
        .await
        .unwrap();
    assert!(first.success && first.previous_session_id.is_none());
    let original = reservations.current("Chat", "@BE").await.unwrap().unwrap();
    let same = reservations
        .try_reserve("Chat", "@BE", "session-a")
        .await
        .unwrap();
    assert!(same.success && same.previous_session_id.as_deref() == Some("session-a"));
    assert_eq!(
        reservations
            .current("Chat", "@BE")
            .await
            .unwrap()
            .unwrap()
            .registered_at,
        original.registered_at
    );
    let conflict = reservations
        .try_reserve("Chat", "@TE", "session-a")
        .await
        .unwrap();
    assert!(!conflict.success);

    let rebound = reservations
        .try_reserve("Chat", "@BE", "session-b")
        .await
        .unwrap();
    assert!(rebound.success && rebound.previous_session_id.as_deref() == Some("session-a"));
    let rebound_row = reservations.current("Chat", "@BE").await.unwrap().unwrap();
    reservations
        .rollback("Chat", "@BE", "session-b", Some("session-a"))
        .await
        .unwrap();
    let restored = reservations.current("Chat", "@BE").await.unwrap().unwrap();
    assert_eq!(restored.session_id, "session-a");
    assert_eq!(restored.registered_at, rebound_row.registered_at);
    reservations
        .rollback("Chat", "@BE", "session-a", None)
        .await
        .unwrap();
    assert!(reservations.current("Chat", "@BE").await.unwrap().is_none());

    let left = reservations.clone();
    let right = reservations.clone();
    let (left, right) = tokio::join!(
        left.try_reserve("Chat", "@BE", "session-race"),
        right.try_reserve("Chat", "@TE", "session-race"),
    );
    let successes = [left.unwrap(), right.unwrap()]
        .into_iter()
        .filter(|result| result.success)
        .count();
    assert_eq!(successes, 1);
    reservations.release("Chat", "@BE").await.unwrap();
    reservations.release("Chat", "@TE").await.unwrap();
    assert!(reservations.current("Chat", "@BE").await.unwrap().is_none());
    assert!(reservations.current("Chat", "@TE").await.unwrap().is_none());
    let after_release = reservations
        .try_reserve("Chat", "@TE", "session-race")
        .await
        .unwrap();
    assert!(after_release.success);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn retry_of_old_rust_row_keeps_original_jsonb_sequence_and_live_stream() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    let registered =
        AgentRegistryFactory::from_entry(&entries[0], &agents_value_object_serializer(), None)
            .unwrap()
            .unwrap();
    let pool = store.read_store().pool();
    let original = serde_json::to_value(&registered).unwrap();
    assert_eq!(original["product"], "Chat");
    let sequence: i64 = sqlx::query_scalar(
        r#"INSERT INTO "ReadModel"."registry_events" ("Id", "Payload") VALUES ($1, $2) RETURNING "Sequence""#,
    ).bind(registered.event_id).bind(&original).fetch_one(pool).await.unwrap();

    let registry = store.registry();
    let mut live = store.registry_hub().subscribe();
    let retry = registry.append(&registered).await.unwrap();
    assert_eq!(retry.sequence, sequence);
    assert_eq!(retry.event, registered);
    assert!(matches!(
        live.try_recv(),
        Err(tokio::sync::broadcast::error::TryRecvError::Empty)
    ));
    let deregistered = AgentRegistryFactory::from_deregister(&entries[1], "Chat").unwrap();
    let next = registry.append(&deregistered).await.unwrap();
    assert_eq!(live.try_recv().unwrap(), next);
    assert_eq!(
        registry.replay_after(None, "Chat").await.unwrap(),
        [retry, next]
    );
    assert!(registry
        .replay_after(None, "chat")
        .await
        .unwrap()
        .is_empty());
    assert_eq!(registry.count().await.unwrap(), 2);
    let unchanged: (i64, serde_json::Value) = sqlx::query_as(
        r#"SELECT "Sequence", "Payload" FROM "ReadModel"."registry_events" WHERE "Id" = $1"#,
    )
    .bind(registered.event_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(unchanged, (sequence, original));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn registry_is_idempotent_and_rebuild_preserves_crash_gap_and_reservations() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    let serializer = agents_value_object_serializer();
    let registered = AgentRegistryFactory::from_entry(&entries[0], &serializer, None)
        .unwrap()
        .unwrap();
    let deregistered = AgentRegistryFactory::from_deregister(&entries[1], "Chat").unwrap();
    assert!(
        AgentRegistryFactory::from_entry(&entries[2], &serializer, Some("Chat"))
            .unwrap()
            .is_none()
    );
    assert!(AgentRegistryFactory::from_deregister(&entries[0], "Chat").is_none());

    let registry = store.registry();
    let first = registry.append(&registered).await.unwrap();
    let duplicate = registry.append(&registered).await.unwrap();
    assert_eq!(duplicate.sequence, first.sequence);
    assert_eq!(registry.count().await.unwrap(), 1);
    let second = registry.append(&deregistered).await.unwrap();
    assert!(second.sequence > first.sequence);
    let replay = registry.replay_after(None, "Chat").await.unwrap();
    assert_eq!(replay.len(), 2);
    assert_eq!(replay[0].event.role, "@BE");
    assert_eq!(replay[1].event.role, "@BE@Chat");
    assert_eq!(
        registry
            .replay_after(Some(first.sequence), "Chat")
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(registry
        .replay_after(None, "XDiary")
        .await
        .unwrap()
        .is_empty());

    for entry in &entries {
        insert_entry(store.event_store().pool(), entry).await;
    }
    let mut crash_gap = entries[0].clone();
    crash_gap.version = 4_000;
    crash_gap.correlation_token = Uuid::new_v4();
    insert_entry(store.event_store().pool(), &crash_gap).await;
    store
        .reservations()
        .try_reserve("Chat", "@LM", "persistent-reservation")
        .await
        .unwrap();

    assert_eq!(store.rebuild().await.unwrap(), 4);
    assert_eq!(
        registry.count().await.unwrap(),
        2,
        "Rebuild must not heal DomainEvents -> registry crash-gap"
    );
    assert!(store
        .reservations()
        .current("Chat", "@LM")
        .await
        .unwrap()
        .is_some());
    let event_count: i64 = sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#)
        .fetch_one(store.event_store().pool())
        .await
        .unwrap();
    assert_eq!(event_count, 4);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn rust_writes_use_dotnet_context_and_reject_stale_versions() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let id = agent_id("Chat", "@BE");
    let aggregate = Aggregate::create_instance(AgentAnemicModel::default_empty(id));
    let result = aggregate.register_session(
        &CommandToAggregate::commit(Uuid::new_v4(), "RegisterSession", "@BE@Chat", 1_000),
        "Chat",
        "@BE",
        "session-a",
    );
    let event = result.try_event().unwrap();
    assert_eq!(event.context_name, "IAgents");
    store.event_store().save(&event).await.unwrap();
    store.event_store().save(&event).await.unwrap();

    let stale = Aggregate::create_instance(AgentAnemicModel::default_empty(id)).register_session(
        &CommandToAggregate::commit(Uuid::new_v4(), "RegisterSession", "@BE@Chat", 1_001),
        "Chat",
        "@BE",
        "session-b",
    );
    let error = store
        .event_store()
        .save(&stale.try_event().unwrap())
        .await
        .unwrap_err();
    assert!(matches!(error, RepositoryError::Concurrency { .. }));

    let entries = store.event_store().load_entries(id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].bounded_context, "IAgents");
    if let Ok(path) = std::env::var("AGENTS_RUST_EVENT_OUT") {
        let export = entries.iter().map(EntryJson::from).collect::<Vec<_>>();
        std::fs::write(path, serde_json::to_string_pretty(&export).unwrap()).unwrap();
    }
    store
        .projection_writer()
        .apply_entry(&entries[0])
        .await
        .unwrap();
    let projected = store.read_store().by_id(id).await.unwrap().unwrap();
    assert_eq!(projected.state, "Bound");
    assert_eq!(projected.session_id.as_deref(), Some("session-a"));
    let model = store
        .repository()
        .get_by_id(id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert!(model.state.is_bound());
    assert_eq!(model.binding().unwrap().registered_at, 1_000);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn replay_and_live_can_duplicate_but_idempotent_retry_does_not_republish() {
    let store = PostgresAgentsStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    let registered =
        AgentRegistryFactory::from_entry(&entries[0], &agents_value_object_serializer(), None)
            .unwrap()
            .unwrap();
    let hub = store.registry_hub();
    let mut live = hub.subscribe();
    let appended = store.registry().append(&registered).await.unwrap();
    let replay = store
        .registry()
        .replay_after(Some(0), "Chat")
        .await
        .unwrap();
    assert_eq!(replay.len(), 1);
    assert_eq!(replay[0].event.event_id, appended.event.event_id);
    let live_event = live.recv().await.unwrap();
    assert_eq!(
        live_event.event.event_id, replay[0].event.event_id,
        "baseline has no replay/live dedup"
    );

    let duplicate = store.registry().append(&registered).await.unwrap();
    assert_eq!(duplicate.sequence, appended.sequence);
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(50), live.recv())
            .await
            .is_err()
    );
}

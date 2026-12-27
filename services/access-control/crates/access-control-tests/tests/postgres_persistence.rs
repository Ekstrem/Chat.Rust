use access_control_domain::{AgentAccessAggregate, AgentAccessAnemicModel, Aggregate};
use access_control_storage::PostgresAccessControlStore;
use chrono::{DateTime, Utc};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{AnemicModelRepository, CommandToAggregate, RepositoryError};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

const EVENTS_GOLDEN: &str =
    include_str!("../../../../../docs/Discovery/AccessControl/golden/domain-events.json");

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
        .expect("set DTF_TEST_POSTGRES for AccessControl PostgreSQL tests");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("access_control_test_{}", Uuid::new_v4().simple());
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
async fn dotnet_rows_rehydrate_project_and_rebuild_semantically() {
    let store = PostgresAccessControlStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    for entry in &entries {
        insert_entry(store.event_store().pool(), entry).await;
    }
    let model = store
        .repository()
        .get_by_id(entries[0].id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(model.root.product, "Chat");
    assert_eq!(model.version, entries[2].version);
    assert_eq!(model.delegations.items.len(), 1);

    for entry in &entries {
        store.projection_writer().apply_entry(entry).await.unwrap();
    }
    let incremental = store
        .read_store()
        .agent_access(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incremental.version, entries[2].version);
    assert_eq!(incremental.write_targets.len(), 1);
    assert_eq!(incremental.read_targets.len(), 1);
    assert_eq!(store.read_store().list_audit().await.unwrap().len(), 1);

    assert_eq!(store.rebuild().await.unwrap(), 3);
    let rebuilt = store
        .read_store()
        .agent_access(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rebuilt, incremental);
    assert_eq!(store.read_store().list_audit().await.unwrap().len(), 1);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn duplicate_out_of_order_and_audit_only_loss_are_repaired_without_regression() {
    let store = PostgresAccessControlStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let entries = golden_entries();
    for entry in &entries {
        insert_entry(store.event_store().pool(), entry).await;
        store.projection_writer().apply_entry(entry).await.unwrap();
    }
    sqlx::query(r#"DELETE FROM "ReadModel"."delegation_audit""#)
        .execute(store.read_store().pool())
        .await
        .unwrap();

    let writer = store.projection_writer();
    let (old, audit_repair) = tokio::join!(
        writer.apply_entry(&entries[1]),
        writer.apply_entry(&entries[1])
    );
    old.unwrap();
    audit_repair.unwrap();
    store
        .projection_writer()
        .apply_entry(&entries[0])
        .await
        .unwrap();

    let current = store
        .read_store()
        .agent_access(entries[0].id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.version, entries[2].version);
    let audit = store.read_store().list_audit().await.unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].action, "delegated");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn rust_writes_use_dotnet_context_and_reject_stale_versions() {
    let store = PostgresAccessControlStore::connect(&database_url().await)
        .await
        .unwrap();
    store.migrate().await.unwrap();
    let id = Uuid::new_v4();
    let aggregate = Aggregate::create_instance(AgentAccessAnemicModel::default_empty(id));
    let result = aggregate.grant_write(
        &CommandToAggregate::commit(Uuid::new_v4(), "GrantWriteAccess", "@EX@Chat", 1_000),
        "Chat",
        "@BE",
        "@TE@Chat",
        5_000,
        None,
    );
    let event = result.try_event().unwrap();
    assert_eq!(event.context_name, "IAccessControl");
    store.event_store().save(&event).await.unwrap();
    store.event_store().save(&event).await.unwrap();

    let stale = Aggregate::create_instance(AgentAccessAnemicModel::default_empty(id)).grant_write(
        &CommandToAggregate::commit(Uuid::new_v4(), "GrantWriteAccess", "@EX@Chat", 1_001),
        "Chat",
        "@BE",
        "@TE@Chat",
        5_000,
        None,
    );
    let error = store
        .event_store()
        .save(&stale.try_event().unwrap())
        .await
        .unwrap_err();
    assert!(matches!(error, RepositoryError::Concurrency { .. }));

    let entries = store.event_store().load_entries(id).await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].bounded_context, "IAccessControl");
    if let Ok(path) = std::env::var("ACCESS_CONTROL_RUST_EVENT_OUT") {
        let export = entries.iter().map(EntryJson::from).collect::<Vec<_>>();
        std::fs::write(path, serde_json::to_string_pretty(&export).unwrap()).unwrap();
    }
    store
        .projection_writer()
        .apply_entry(&entries[0])
        .await
        .unwrap();
    assert_eq!(
        store
            .read_store()
            .agent_access(id)
            .await
            .unwrap()
            .unwrap()
            .version,
        1_000
    );
}

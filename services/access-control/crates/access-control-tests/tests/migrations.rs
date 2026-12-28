use access_control_storage::PostgresAccessReadStore;
use sqlx::PgPool;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn grant_expiry_backfills_existing_legacy_write_and_read_targets() {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("access_expiry_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url.rsplit_once('/').unwrap();
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    let pool = PgPool::connect(&format!("{base}/{name}?{query}"))
        .await
        .unwrap();
    sqlx::raw_sql(include_str!(
        "../../access-control-storage/migrations/0001_read_store.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agent_access"
        ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
        VALUES ($1,'Chat','@BE',
            '[{"Target":"XDiary","GrantedAt":1,"RevokedAt":null,"Throttle":null}]'::jsonb,
            '[{"Target":"XDiary","GrantedAt":1,"RevokedAt":null,"Throttle":null}]'::jsonb,
            '[]'::jsonb,'[]'::jsonb,1)"#,
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let store = PostgresAccessReadStore::new(pool.clone());
    store.migrate().await.unwrap();
    store.migrate().await.unwrap();
    let (write, read): (serde_json::Value, serde_json::Value) = sqlx::query_as(
        r#"SELECT "WriteTargets","ReadTargets" FROM "ReadModel"."agent_access" WHERE "Id"=$1"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    for targets in [write, read] {
        assert_eq!(targets[0]["expiresAt"], 1_796_774_399_000_i64);
    }
}

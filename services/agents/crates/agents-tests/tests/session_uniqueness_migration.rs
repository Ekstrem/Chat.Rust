use agents_storage::PostgresAgentsReadStore;
use sqlx::PgPool;
use uuid::Uuid;

async fn insert(pool: &PgPool, id: Uuid, product: &str, role: &str, registered_at: i64) {
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agents"
        ("Id","Product","Role","SessionId","RegisteredAt","State","Version")
        VALUES ($1,$2,$3,'shared-session',$4,'Bound',1)"#,
    )
    .bind(id)
    .bind(product)
    .bind(role)
    .bind(registered_at)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn session_uniqueness_deduplicates_legacy_rows_and_rejects_new_conflict() {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("agents_unique_{}", Uuid::new_v4().simple());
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
        "../../agents-storage/migrations/0001_read_store.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let old = Uuid::new_v4();
    let current = Uuid::new_v4();
    let composite = Uuid::new_v4();
    insert(&pool, old, "Chat", "@OLD", 1).await;
    insert(&pool, current, "XDiary", "@NEW", 2).await;
    insert(&pool, composite, "XDiary", "@DO@DigiTFactory", 3).await;
    let store = PostgresAgentsReadStore::new(pool.clone());
    store.migrate().await.unwrap();
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        r#"SELECT "Id","State","SessionId" FROM "ReadModel"."agents" ORDER BY "RegisteredAt" NULLS LAST, "Id""#,
    ).fetch_all(&pool).await.unwrap();
    assert!(rows
        .iter()
        .any(|row| row.0 == old && row.1 == "Unbound" && row.2.is_none()));
    assert!(rows.iter().any(|row| row.0 == current
        && row.1 == "Bound"
        && row.2.as_deref() == Some("shared-session")));
    assert!(rows
        .iter()
        .any(|row| row.0 == composite && row.1 == "Unbound" && row.2.is_none()));
    let conflict = sqlx::query(
        r#"INSERT INTO "ReadModel"."agents"
        ("Id","Product","Role","SessionId","RegisteredAt","State","Version")
        VALUES ($1,'Chat','@RACE','shared-session',3,'Bound',1)"#,
    )
    .bind(Uuid::new_v4())
    .execute(&pool)
    .await;
    assert!(conflict.is_err());
}

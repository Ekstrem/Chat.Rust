use messages_application::{ChatQueries, ChatQueryRepository, SearchQuery};
use messages_storage::PostgresChatReadStore;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

async fn pool() -> PgPool {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("chat_migration_{}", Uuid::new_v4().simple());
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
    PgPool::connect(&format!("{base}/{name}?{query}"))
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn addressee_and_inbox_backfills_convert_existing_legacy_rows() {
    let pool = pool().await;
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0001_read_store.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let id = Uuid::new_v4();
    sqlx::query(r#"INSERT INTO "ReadModel"."messages"
        ("Id","Product","Role","Timestamp","To","Text","Attachments","ReplyTo","ExtendedFields","ReadReceipts","Version","CreatedAt","UpdatedAt")
        VALUES ($1,'Chat','@BE',1000,'["@DO"]'::jsonb,'legacy','[]'::jsonb,NULL,'{}'::jsonb,'[{"addressee":"@LM","moment":123}]'::jsonb,1000,'','')"#)
        .bind(id).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO "ReadModel"."inbox"
        ("Id","Product","Role","MessageId","From","Text","Timestamp","ReadAt","SourceProduct","Version")
        VALUES ($1,NULL,'@BE',$2,'@LM','legacy',1000,NULL,NULL,1000)"#)
        .bind(Uuid::new_v4()).bind(id).execute(&pool).await.unwrap();
    sqlx::query(r#"INSERT INTO "ReadModel"."inbox"
        ("Id","Product","Role","MessageId","From","Text","Timestamp","ReadAt","SourceProduct","Version")
        VALUES ($1,NULL,'@BE',$2,'@LM','orphan',1000,NULL,NULL,1000)"#)
        .bind(Uuid::new_v4()).bind(Uuid::new_v4()).execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0002_inbox_product.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0003_addressee_product_routing.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0004_last_read_product.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();

    let to: serde_json::Value =
        sqlx::query_scalar(r#"SELECT "To" FROM "ReadModel"."messages" WHERE "Id"=$1"#)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(to[0]["Product"], "Chat");
    assert_eq!(to[0]["Role"], "@DO");
    let receipts: serde_json::Value =
        sqlx::query_scalar(r#"SELECT "ReadReceipts" FROM "ReadModel"."messages" WHERE "Id"=$1"#)
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts[0]["Product"], "Chat");
    assert_eq!(receipts[0]["Role"], "@LM");
    assert_eq!(receipts[0]["Moment"], 123);
    let (product, source): (String, String) = sqlx::query_as(
        r#"SELECT "Product","SourceProduct" FROM "ReadModel"."inbox" WHERE "MessageId"=$1"#,
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((product, source), ("Chat".into(), "Chat".into()));
    let orphan_product: String =
        sqlx::query_scalar(r#"SELECT "Product" FROM "ReadModel"."inbox" WHERE "Text"='orphan'"#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(orphan_product, "Chat");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_legacy_pascal_case_jsonb_decodes_and_serializes_camel_case() {
    let pool = pool().await;
    let store = PostgresChatReadStore::new(pool);
    store.migrate().await.unwrap();
    let message_id = Uuid::new_v4();
    sqlx::query(
        r#"INSERT INTO "ReadModel"."messages"
        ("Id","Product","Role","Timestamp","To","Text","Attachments","ReplyTo","ExtendedFields","ReadReceipts","Version","CreatedAt","UpdatedAt")
        VALUES ($1,'Chat','@BE',1000,'[{"Product":"Chat","Role":"@DO"}]'::jsonb,'legacy PascalCase','[]'::jsonb,NULL,'{}'::jsonb,'[{"Product":"Chat","Role":"@DO","Moment":123}]'::jsonb,1000,'legacy','legacy')"#,
    )
    .bind(message_id)
    .execute(store.pool())
    .await
    .unwrap();

    let repository: Arc<dyn ChatQueryRepository> = Arc::new(store);
    let queries = ChatQueries::new(repository);
    let found = queries
        .search(&SearchQuery {
            text: Some("legacy PascalCase".into()),
            product: Some("Chat".into()),
            limit: 1,
            ..SearchQuery::default()
        })
        .await
        .unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, message_id);
    assert_eq!(found[0].to.len(), 1);
    assert_eq!(found[0].to[0].product, "Chat");
    assert_eq!(found[0].to[0].role, "@DO");
    assert_eq!(found[0].read_receipts.len(), 1);
    assert_eq!(found[0].read_receipts[0].product, "Chat");
    assert_eq!(found[0].read_receipts[0].role, "@DO");
    assert_eq!(found[0].read_receipts[0].moment, 123);

    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(
        json["to"][0],
        serde_json::json!({"product":"Chat","role":"@DO"})
    );
    assert_eq!(
        json["readReceipts"][0],
        serde_json::json!({"product":"Chat","role":"@DO","moment":123})
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn last_read_migration_preserves_chat_and_clones_global_cursor() {
    let pool = pool().await;
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0001_read_store.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let legacy = Uuid::new_v4();
    sqlx::query(r#"INSERT INTO "ReadModel"."last_read" ("Id","Role","LastReadAt","Product") VALUES ($1,'@BE',123,'Chat')"#)
        .bind(legacy).execute(&pool).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0004_last_read_product.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!(
        "../../messages-storage/migrations/0004_last_read_product.sql"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let rows: Vec<(Uuid, String, Option<i64>)> =
        sqlx::query_as(r#"SELECT "Id","Product","LastReadAt" FROM "ReadModel"."last_read""#)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows.len(), 2);
    let chat = rows.iter().find(|row| row.1 == "Chat").unwrap();
    let global = rows.iter().find(|row| row.1.is_empty()).unwrap();
    assert_eq!(chat.0, legacy);
    assert_eq!(chat.2, Some(123));
    assert_ne!(global.0, legacy);
    assert_eq!(global.2, Some(123));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn legacy_null_product_is_empty_unfiltered_and_hidden_from_chat() {
    let pool = pool().await;
    let store = PostgresChatReadStore::new(pool.clone());
    store.migrate().await.unwrap();
    let message_id = Uuid::new_v4();
    sqlx::query(r#"INSERT INTO "ReadModel"."inbox"
        ("Id","Product","Role","MessageId","From","Text","Timestamp","ReadAt","SourceProduct","Version")
        VALUES ($1,NULL,'@BE',$2,'@LM','legacy-null-product',1000,NULL,NULL,1000)"#)
        .bind(Uuid::new_v4()).bind(message_id).execute(&pool).await.unwrap();
    let repository: Arc<dyn ChatQueryRepository> = Arc::new(store);
    let queries = ChatQueries::new(repository);
    let unfiltered = queries.read_inbox("@BE", None).await.unwrap();
    assert_eq!(unfiltered.messages.len(), 1);
    assert_eq!(unfiltered.messages[0].message_id, message_id);
    assert_eq!(unfiltered.messages[0].product, "");
    let chat = queries.read_inbox("@BE", Some("Chat")).await.unwrap();
    assert!(chat.messages.is_empty());
}

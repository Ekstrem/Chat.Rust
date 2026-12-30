use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::build_postgres_app;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> (Router, PgPool) {
    let admin_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the text-integrity PostgreSQL tests");
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&admin_url)
        .await
        .expect("connect to the PostgreSQL fixture admin database");
    let name = format!("text_integrity_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{name}""#))
        .execute(&admin)
        .await
        .expect("create a unique text-integrity database");
    admin.close().await;

    let (base, current) = admin_url
        .rsplit_once('/')
        .expect("DTF_TEST_POSTGRES must contain a database path");
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    let database_url = if query.is_empty() {
        format!("{base}/{name}")
    } else {
        format!("{base}/{name}?{query}")
    };
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&database_url)
        .await
        .expect("connect to the unique text-integrity database");
    let encoding: String = sqlx::query_scalar("SHOW server_encoding")
        .fetch_one(&pool)
        .await
        .expect("read PostgreSQL server encoding");
    assert_eq!(encoding, "UTF8");
    let app = build_postgres_app(pool.clone(), pool.clone(), true)
        .await
        .expect("build the PostgreSQL HTTP app");
    (app, pool)
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_search_preserves_all_long_text_boundaries_and_metadata() {
    let (app, pool) = fixture().await;

    for length in [199, 200, 201, 399, 400, 401, 5000] {
        let product = unique_product(&format!("search-{length}"));
        let text = build_text(length);
        assert_eq!(text.chars().count(), length);
        let message_id = send(&app, &product, "@DO", &text).await;

        assert_search_exact(&app, &pool, &product, message_id, &text).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_recent_preserves_long_text_exactly() {
    let (app, pool) = fixture().await;
    let product = unique_product("recent");
    let text = build_text(1500);
    let message_id = send(&app, &product, "@DO", &text).await;
    let (_, timestamp) = persisted_text_and_timestamp(&pool, message_id).await;

    let (status, recent) = json_call(
        &app,
        get(&format!(
            "/messages/recent?since=0&limit=200&product={product}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let messages = recent["messages"].as_array().expect("recent messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["messageId"], message_id.to_string());
    assert_eq!(messages[0]["timestamp"], timestamp);
    assert_text_exact(&messages[0], &text);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_inbox_preserves_long_text_exactly() {
    let (app, pool) = fixture().await;
    let product = unique_product("inbox");
    let role = format!("@r{}", Uuid::new_v4().simple());
    let text = build_text(1500);
    let message_id = send(&app, &product, &role, &text).await;
    let (_, timestamp) = persisted_text_and_timestamp(&pool, message_id).await;

    let encoded_role = role.replacen('@', "%40", 1);
    let (status, inbox) = json_call(
        &app,
        get(&format!(
            "/messages/inbox?role={encoded_role}&product={product}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(inbox["role"], role);
    assert_eq!(inbox["product"], product);
    let messages = inbox["messages"].as_array().expect("inbox messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["messageId"], message_id.to_string());
    assert_eq!(messages[0]["timestamp"], timestamp);
    assert_text_exact(&messages[0], &text);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_search_preserves_edge_whitespace_exactly() {
    let (app, pool) = fixture().await;
    let product = unique_product("whitespace");
    let text = "  \t начало и конец с пробелами и табом \t  ";
    let message_id = send(&app, &product, "@DO", text).await;

    assert_search_exact(&app, &pool, &product, message_id, text).await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_search_preserves_unicode_byte_for_byte() {
    let (app, pool) = fixture().await;
    let product = unique_product("unicode");
    let text = "ёжик 🚀 λäß œuf 你好 — «кавычки» ".repeat(40);
    let message_id = send(&app, &product, "@DO", &text).await;

    assert_search_exact(&app, &pool, &product, message_id, &text).await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_search_preserves_text_at_exact_utf8_size_limit() {
    let (app, pool) = fixture().await;
    let product = unique_product("size-limit");
    let text = format!("{}{}", "б".repeat(8192), "a".repeat(16 * 1024));
    assert_eq!(text.len(), 32 * 1024);
    let message_id = send(&app, &product, "@DO", &text).await;

    assert_search_exact(&app, &pool, &product, message_id, &text).await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_send_rejects_text_over_utf8_size_limit() {
    let (app, _) = fixture().await;
    let product = unique_product("over-limit");
    let text = "a".repeat(32 * 1024 + 1);
    let (status, body) = json_call(
        &app,
        post("/messages/send", send_body(&product, "@DO", &text)),
    )
    .await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["success"], false);
    assert!(body["reasons"]
        .as_array()
        .expect("failure reasons")
        .iter()
        .any(|reason| reason
            .as_str()
            .is_some_and(|reason| reason.starts_with("text:"))));
    let (recent_status, recent) =
        json_call(&app, get(&format!("/messages/recent?product={product}"))).await;
    assert_eq!(recent_status, StatusCode::OK);
    assert_eq!(recent["messages"], json!([]));
}

fn unique_product(label: &str) -> String {
    format!("TextIntegrity-{label}-{}", Uuid::new_v4().simple())
}

fn build_text(length: usize) -> String {
    let mut text = format!("#{}#", Uuid::new_v4().simple());
    while text.chars().count() < length {
        text.push_str(
            "Строка длинного сообщения, которую микросервис обязан вернуть без обрезки. ",
        );
    }
    text.chars().take(length).collect()
}

async fn send(app: &Router, product: &str, to: &str, text: &str) -> Uuid {
    let (status, body) = json_call(app, post("/messages/send", send_body(product, to, text))).await;
    assert_eq!(status, StatusCode::OK, "send failed: {body}");
    assert_eq!(body["success"], true);
    let message_id =
        Uuid::parse_str(body["messageId"].as_str().expect("messageId")).expect("valid messageId");
    assert_ne!(message_id, Uuid::nil());
    message_id
}

async fn assert_search_exact(
    app: &Router,
    pool: &PgPool,
    product: &str,
    message_id: Uuid,
    expected_text: &str,
) {
    let (stored_text, timestamp) = persisted_text_and_timestamp(pool, message_id).await;
    assert_eq!(stored_text, expected_text);
    assert_eq!(stored_text.as_bytes(), expected_text.as_bytes());

    let (status, found) = json_call(
        app,
        get(&format!(
            "/messages/search?product={product}&limit=200&timestamp={timestamp}"
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let messages = found.as_array().expect("search result array");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0]["id"], message_id.to_string());
    assert_eq!(messages[0]["timestamp"], timestamp);
    assert_text_exact(&messages[0], expected_text);
}

async fn persisted_text_and_timestamp(pool: &PgPool, message_id: Uuid) -> (String, i64) {
    sqlx::query_as(r#"SELECT "Text", "Timestamp" FROM "ReadModel"."messages" WHERE "Id" = $1"#)
        .bind(message_id)
        .fetch_one(pool)
        .await
        .expect("projected message row")
}

fn assert_text_exact(message: &Value, expected_text: &str) {
    let actual = message["text"].as_str().expect("message text");
    assert_eq!(actual, expected_text);
    assert_eq!(actual.as_bytes(), expected_text.as_bytes());
}

fn send_body(product: &str, to: &str, text: &str) -> Value {
    json!({
        "correlationToken": Uuid::new_v4(),
        "product": product,
        "role": "@BE",
        "to": to,
        "text": text
    })
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap()
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

async fn json_call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("HTTP body collection")
        .to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("JSON response body")
    };
    (status, body)
}

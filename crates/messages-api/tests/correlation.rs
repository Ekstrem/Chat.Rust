use std::time::Duration;

use axum::{
    body::Body,
    http::{HeaderMap, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::build_postgres_app;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> Router {
    let admin_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the correlation-token PostgreSQL tests");
    let admin = PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&admin_url)
        .await
        .expect("connect to the PostgreSQL fixture admin database");
    let name = format!("correlation_{}", Uuid::new_v4().simple());
    sqlx::query(&format!(r#"CREATE DATABASE "{name}""#))
        .execute(&admin)
        .await
        .expect("create a unique correlation-token database");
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
        .expect("connect to the unique correlation-token database");
    build_postgres_app(pool.clone(), pool, true)
        .await
        .expect("build the PostgreSQL HTTP app")
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_commands_reject_missing_and_empty_correlation_tokens() {
    let app = fixture().await;
    let message_id = Uuid::new_v4();
    let requests = [
        (
            "/messages/send".to_owned(),
            json!({
                "product": "Chat",
                "role": "@BE",
                "to": "@DO",
                "text": "текст"
            }),
        ),
        (
            format!("/messages/{message_id}/attachments"),
            json!({
                "role": "@BE",
                "attachmentId": Uuid::new_v4()
            }),
        ),
        (
            format!("/messages/{message_id}/read"),
            json!({ "addressee": "@DO" }),
        ),
    ];

    for (path, body) in requests {
        let (status, _, response) = json_call(&app, post(&path, body.clone())).await;
        assert_bad_correlation_token(status, &response, &path, "missing");

        let mut empty = body;
        empty["correlationToken"] = json!(Uuid::nil());
        let (status, _, response) = json_call(&app, post(&path, empty)).await;
        assert_bad_correlation_token(status, &response, &path, "Guid.Empty");
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_unknown_attachment_and_read_return_404_without_internal_flag() {
    let app = fixture().await;
    let message_id = Uuid::new_v4();
    let requests = [
        (
            format!("/messages/{message_id}/attachments"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "role": "@BE",
                "attachmentId": Uuid::new_v4()
            }),
        ),
        (
            format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": "@DO"
            }),
        ),
    ];

    for (path, body) in requests {
        let (status, _, response) = json_call(&app, post(&path, body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {response}");
        assert_eq!(response["success"], false, "{path}");
        assert!(
            !response["reasons"]
                .as_array()
                .expect("not-found reasons")
                .is_empty(),
            "{path} must return non-empty reasons"
        );
        assert!(
            response.get("isNotFound").is_none(),
            "{path} leaked isNotFound: {response}"
        );
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_valid_send_echoes_the_exact_correlation_header() {
    let app = fixture().await;
    let token = Uuid::new_v4();
    let product = format!("Correlation-{}", Uuid::new_v4().simple());
    let body = json!({
        "correlationToken": token,
        "product": product,
        "role": "@BE",
        "to": "@DO",
        "text": "trace correlation token"
    });

    let (status, headers, response) = json_call(&app, post("/messages/send", body)).await;

    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["success"], true);
    assert_ne!(response["messageId"], json!(Uuid::nil()));
    assert_eq!(
        headers
            .get("x-correlation-id")
            .expect("x-correlation-id response header")
            .to_str()
            .expect("ASCII correlation header"),
        token.to_string()
    );
}

fn assert_bad_correlation_token(status: StatusCode, body: &Value, path: &str, case: &str) {
    assert_eq!(status, StatusCode::BAD_REQUEST, "{path} {case}: {body}");
    assert_eq!(body["success"], false, "{path} {case}");
    assert!(
        body["reasons"]
            .as_array()
            .expect("correlation failure reasons")
            .iter()
            .any(|reason| reason
                .as_str()
                .is_some_and(|reason| reason.contains("correlationToken"))),
        "{path} {case} must name correlationToken: {body}"
    );
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

async fn json_call(app: &Router, request: Request<Body>) -> (StatusCode, HeaderMap, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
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
    (status, headers, body)
}

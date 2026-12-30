use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::{build_budget_cqrs_host, BudgetCqrsOptions, BudgetCqrsSecurity};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

async fn pool() -> PgPool {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("notifications_{}", Uuid::new_v4().simple());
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
async fn host(heartbeat: Duration) -> (messages_api::BudgetCqrsHost, PgPool) {
    let pool = pool().await;
    let host = build_budget_cqrs_host(
        pool.clone(),
        pool.clone(),
        BudgetCqrsOptions {
            notification_heartbeat: heartbeat,
            ..Default::default()
        },
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    (host, pool)
}
async fn subscribe(app: &Router, product: &str, cursor: Option<&str>) -> axum::response::Response {
    let mut request = Request::get(format!("/notifications/stream?product={product}"))
        .body(Body::empty())
        .unwrap();
    if let Some(cursor) = cursor {
        request
            .headers_mut()
            .insert("last-event-id", cursor.parse().unwrap());
    }
    app.clone().oneshot(request).await.unwrap()
}
async fn chunk(body: &mut Body) -> String {
    let bytes = body.frame().await.unwrap().unwrap().into_data().unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}
async fn read_until(body: &mut Body, marker: &str) -> String {
    let mut text = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !text.contains(marker) {
            text.push_str(&chunk(body).await);
        }
    })
    .await
    .unwrap();
    text
}
async fn send(app: &Router, product: &str, text: &str) -> Value {
    let response = app.clone().oneshot(Request::post("/messages/send").header("content-type", "application/json")
        .body(Body::from(json!({"correlationToken":Uuid::new_v4(),"product":product,"role":"@BE","to":"@DO","text":text}).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn idle_heartbeat_and_unknown_cursor_match_dotnet() {
    let (host, _) = host(Duration::from_millis(50)).await;
    let app = host.router();
    let missing = subscribe(&app, "Chat", Some(&Uuid::new_v4().to_string())).await;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let mut live = subscribe(&app, "Chat", None).await;
    assert_eq!(live.status(), StatusCode::OK);
    assert!(read_until(live.body_mut(), ": heartbeat")
        .await
        .contains(": heartbeat"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn broken_legacy_entry_is_skipped_and_live_frame_survives() {
    let (host, pool) = host(Duration::from_millis(100)).await;
    sqlx::query(r#"INSERT INTO "Commands"."DomainEvents"
        ("Id","Version","CorrelationToken","BoundedContext","CommandName","SubjectName","ChangedValueObjectsJson","Result","CreatedAt")
        VALUES ($1,$2,$3,'Chat','SendMessage','@BE','[1,2,3]'::jsonb,'Success',now())"#)
        .bind(Uuid::new_v4()).bind(1_000_i64).bind(Uuid::new_v4()).execute(&pool).await.unwrap();
    host.repair_notification_log().await.unwrap();
    let app = host.router();
    let mut live = subscribe(&app, "Chat", None).await;
    assert_eq!(live.status(), StatusCode::OK);
    assert!(read_until(live.body_mut(), ": heartbeat")
        .await
        .contains(": heartbeat"));
    send(&app, "Chat", "after legacy").await;
    assert!(read_until(live.body_mut(), "chat.message-addressed.v1")
        .await
        .contains("chat.message-addressed.v1"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and a 61-second stream"]
async fn stream_lives_longer_than_sixty_seconds_with_heartbeat() {
    let (host, _) = host(Duration::from_secs(15)).await;
    let app = host.router();
    let mut live = subscribe(&app, "Chat", None).await;
    assert_eq!(live.status(), StatusCode::OK);
    let body = live.body_mut();
    let mut text = String::new();
    let _ = tokio::time::timeout(Duration::from_secs(61), async {
        loop {
            text.push_str(&chunk(body).await);
        }
    })
    .await;
    assert!(
        text.matches(": heartbeat").count() >= 3,
        "expected >=3 heartbeats, got {text}"
    );
}

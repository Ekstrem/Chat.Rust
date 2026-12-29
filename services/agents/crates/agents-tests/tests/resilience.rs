use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agents_api::{build_postgres_app, AgentsAuth};
use agents_internal_contracts::agent_id;
use agents_storage::PostgresAgentsStore;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "agents-resilience-fixture-key-32-bytes";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_resilience_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{database}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url.rsplit_once('/').unwrap();
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    format!("{base}/{database}?{query}")
}

async fn fixture() -> (String, PgPool, Router) {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let app = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AgentsAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    (url, pool, app)
}

fn jwt(role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss":"chat", "aud":"chat", "exp":now+600,
            "product":"Chat", "role":role, "kind":kind,
        }),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

async fn request(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    let request = builder
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn post(app: &Router, path: &str, token: Option<&str>, body: Value) -> (StatusCode, Value) {
    request(app, "POST", path, token, Some(body)).await
}

fn register_body(token: Uuid, role: &str, session: &str) -> Value {
    json!({"correlationToken":token,"product":"Chat","role":role,"sessionId":session})
}

async fn wait_session(app: &Router, service: &str, role: &str, expected: Option<&str>) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let uri = format!(
                "/agents/current-session?product=Chat&role={}",
                role.replace('@', "%40")
            );
            let (status, body) = request(app, "GET", &uri, Some(service), None).await;
            match expected {
                Some(session) if status == StatusCode::OK && body["sessionId"] == session => return,
                None if status == StatusCode::NOT_FOUND => return,
                _ => tokio::time::sleep(Duration::from_millis(25)).await,
            }
        }
    })
    .await
    .unwrap();
}

async fn scalar(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn concurrent_retries_rebind_and_terminal_remove_keep_one_consistent_state() {
    let (_url, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let owner = jwt("@EX", "agent");
    let token = Uuid::new_v4();
    let body = register_body(token, "@RL", "session-a");
    let (a, b, c, d) = tokio::join!(
        post(&app, "/agents/register", None, body.clone()),
        post(&app, "/agents/register", None, body.clone()),
        post(&app, "/agents/register", None, body.clone()),
        post(&app, "/agents/register", None, body.clone()),
    );
    for result in [a, b, c, d] {
        if result.0 != StatusCode::OK {
            assert!(
                [StatusCode::BAD_REQUEST, StatusCode::INTERNAL_SERVER_ERROR].contains(&result.0)
            );
            assert_eq!(
                post(&app, "/agents/register", None, body.clone()).await.0,
                StatusCode::OK
            );
        }
    }
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        1
    );
    wait_session(&app, &service, "@RL", Some("session-a")).await;

    let left_token = Uuid::new_v4();
    let right_token = Uuid::new_v4();
    let left_body = register_body(left_token, "@RL", "session-b");
    let right_body = register_body(right_token, "@RL", "session-c");
    let (left, right) = tokio::join!(
        post(&app, "/agents/register", None, left_body.clone()),
        post(&app, "/agents/register", None, right_body.clone()),
    );
    if left.0 != StatusCode::OK {
        assert_eq!(
            post(&app, "/agents/register", None, left_body).await.0,
            StatusCode::OK
        );
    }
    if right.0 != StatusCode::OK {
        assert_eq!(
            post(&app, "/agents/register", None, right_body).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        3
    );

    let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
    assert_eq!(store.rebuild().await.unwrap(), 3);
    let projected = store
        .read_store()
        .by_id(agent_id("Chat", "@RL"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(projected.state, "Bound");
    assert!(matches!(
        projected.session_id.as_deref(),
        Some("session-b" | "session-c")
    ));
    let reservation = store
        .reservations()
        .current("Chat", "@RL")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        reservation.session_id,
        projected.session_id.clone().unwrap()
    );

    let (deregistered, removed) = tokio::join!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RL"})
        ),
        post(
            &app,
            "/agents/remove",
            Some(&owner),
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RL"})
        ),
    );
    assert!([
        StatusCode::OK,
        StatusCode::BAD_REQUEST,
        StatusCode::INTERNAL_SERVER_ERROR
    ]
    .contains(&deregistered.0));
    assert!([
        StatusCode::OK,
        StatusCode::BAD_REQUEST,
        StatusCode::INTERNAL_SERVER_ERROR
    ]
    .contains(&removed.0));
    store.rebuild().await.unwrap();
    let current = store
        .read_store()
        .by_id(agent_id("Chat", "@RL"))
        .await
        .unwrap()
        .unwrap();
    if current.state != "Removed" {
        assert_eq!(
            post(
                &app,
                "/agents/remove",
                Some(&owner),
                json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RL"})
            )
            .await
            .0,
            StatusCode::OK
        );
        store.rebuild().await.unwrap();
    }
    let terminal = store
        .read_store()
        .by_id(agent_id("Chat", "@RL"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(terminal.state, "Removed");
    assert!(store
        .reservations()
        .current("Chat", "@RL")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        scalar(
            &pool,
            r#"SELECT COUNT(DISTINCT ("Id", "Version")) FROM "Commands"."DomainEvents""#
        )
        .await
    );
    assert_eq!(
        post(&app, "/agents/register", None, body).await.0,
        StatusCode::OK,
        "original correlation retry remains successful without a new event"
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn restart_rebuild_and_closed_database_pool_recover_without_duplicate_writes() {
    let (_url, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@RE", "session-a")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@RE", Some("session-a")).await;
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@RE", "session-b")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@RE", Some("session-b")).await;
    drop(app);

    let restarted = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AgentsAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    wait_session(&restarted, &service, "@RE", Some("session-b")).await;
    let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
    assert_eq!(store.rebuild().await.unwrap(), 2);
    assert_eq!(
        scalar(
            &pool,
            r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#
        )
        .await,
        2
    );
    assert_eq!(
        store
            .reservations()
            .current("Chat", "@RE")
            .await
            .unwrap()
            .unwrap()
            .session_id,
        "session-b"
    );
    assert_eq!(
        post(
            &restarted,
            "/agents/deregister",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RE"})
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_session(&restarted, &service, "@RE", None).await;
    assert!(store
        .reservations()
        .current("Chat", "@RE")
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        3
    );

    let (_other_url, closed_pool, closed_app) = fixture().await;
    let observer = PgPool::connect(&_other_url).await.unwrap();
    let retry_body = register_body(Uuid::new_v4(), "@DB", "session-db");
    closed_pool.close().await;
    assert_eq!(
        post(&closed_app, "/agents/register", None, retry_body.clone())
            .await
            .0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(
        scalar(
            &observer,
            r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#
        )
        .await,
        0
    );
    assert_eq!(
        scalar(
            &observer,
            r#"SELECT COUNT(*) FROM "ReadModel"."agent_session_reservations""#
        )
        .await,
        0
    );
    let recovered_pool = PgPool::connect(&_other_url).await.unwrap();
    let recovered = build_postgres_app(
        recovered_pool,
        observer.clone(),
        AgentsAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(
        post(&recovered, "/agents/register", None, retry_body)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        scalar(
            &observer,
            r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#
        )
        .await,
        1
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn registry_failure_after_durable_save_recovers_by_correlation_without_healing_gap() {
    let (_url, pool, app) = fixture().await;
    sqlx::query(r#"DROP TABLE "ReadModel"."registry_events""#)
        .execute(&pool)
        .await
        .unwrap();
    let token = Uuid::new_v4();
    let body = register_body(token, "@CR", "session-cr");
    assert_eq!(
        post(&app, "/agents/register", None, body.clone()).await.0,
        StatusCode::OK,
        "correlation lookup recovers a durable event even when registry append failed"
    );
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        1
    );
    sqlx::query(
        r#"CREATE TABLE "ReadModel"."registry_events" (
        "Id" uuid NOT NULL, "Sequence" bigint GENERATED BY DEFAULT AS IDENTITY NOT NULL,
        "Payload" jsonb NOT NULL, CONSTRAINT "PK_registry_events" PRIMARY KEY ("Id"),
        CONSTRAINT "AK_registry_events_Sequence" UNIQUE ("Sequence"))"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        post(&app, "/agents/register", None, body).await.0,
        StatusCode::OK
    );
    assert_eq!(
        scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await,
        1
    );
    assert_eq!(
        scalar(
            &pool,
            r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#
        )
        .await,
        0
    );
    let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
    assert!(store
        .reservations()
        .current("Chat", "@CR")
        .await
        .unwrap()
        .is_some());
    assert_eq!(store.rebuild().await.unwrap(), 1);
    assert_eq!(
        scalar(
            &pool,
            r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#
        )
        .await,
        0
    );
}

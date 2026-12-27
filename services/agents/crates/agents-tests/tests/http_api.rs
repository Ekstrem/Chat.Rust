use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agents_api::{build_postgres_app, AgentsAuth};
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

const KEY: &str = "agents-http-fixture-key-32-bytes-long";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_http_test_{}", Uuid::new_v4().simple());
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

async fn app(auth: AgentsAuth) -> (Router, PgPool) {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let app = build_postgres_app(pool.clone(), pool.clone(), auth)
        .await
        .unwrap();
    (app, pool)
}

fn jwt(product: &str, role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss":"chat", "aud":"chat", "exp":now+600,
            "product":product, "role":role, "kind":kind,
        }),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn request(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if body.is_some() {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
    }
    builder
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap()
}

async fn respond(app: &Router, request: Request<Body>) -> (StatusCode, Value, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let value = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(Value::String(text.clone()))
    };
    (status, value, text)
}

async fn get(app: &Router, uri: &str, token: Option<&str>) -> (StatusCode, Value, String) {
    respond(app, request("GET", uri, token, None)).await
}

async fn post(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value, String) {
    respond(app, request("POST", uri, token, Some(body))).await
}

fn register_body(token: Uuid, role: &str, session: &str) -> Value {
    json!({"correlationToken":token,"product":"Chat","role":role,"sessionId":session})
}

async fn wait_current(app: &Router, service: &str, role: &str, expected: Option<&str>) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (status, body, _) = get(
                app,
                &format!(
                    "/agents/current-session?product=Chat&role={}",
                    role.replace('@', "%40")
                ),
                Some(service),
            )
            .await;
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

async fn event_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn stream_response(
    app: &Router,
    token: Option<&str>,
    cursor: Option<&str>,
) -> axum::response::Response {
    let mut request = request("GET", "/notifications/stream?product=Chat", token, None);
    if let Some(cursor) = cursor {
        request
            .headers_mut()
            .insert("last-event-id", cursor.parse().unwrap());
    }
    app.clone().oneshot(request).await.unwrap()
}

async fn next_frame(body: &mut Body) -> String {
    let packet = tokio::time::timeout(Duration::from_secs(3), body.frame())
        .await
        .expect("SSE frame timeout")
        .expect("SSE stream closed")
        .unwrap()
        .into_data()
        .unwrap();
    String::from_utf8(packet.to_vec()).unwrap()
}

fn frame_payload(frame: &str) -> (String, Value) {
    let id = frame
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap()
        .to_owned();
    let data = frame
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap();
    let payload: Value = serde_json::from_str(data).unwrap();
    assert_eq!(payload["eventId"], id);
    (id, payload)
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn register_query_auth_retry_noop_metrics_and_remove_work_over_real_postgres() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let agent = jwt("Chat", "@BE", "agent");
    let owner = jwt("Chat", "@EX", "agent");
    assert_eq!(get(&app, "/hc", None).await.0, StatusCode::OK);
    assert_eq!(get(&app, "/health", None).await.0, StatusCode::OK);
    assert_eq!(
        get(&app, "/agents/resolve?product=Chat&role=%40BE", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let composite = post(
        &app,
        "/agents/register",
        None,
        json!({"correlationToken":Uuid::new_v4(),"product":"XDiary","role":"@DO@DigiTFactory","sessionId":"s"}),
    )
    .await;
    assert_eq!(composite.0, StatusCode::BAD_REQUEST);
    assert!(composite.2.contains("composite role not allowed"));

    let token = Uuid::new_v4();
    let body = register_body(token, "@BE", "session-a");
    let (status, success, _) = post(&app, "/agents/register", Some("invalid"), body.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(success["success"], true);
    let retry = post(&app, "/agents/register", None, body).await;
    assert_eq!(retry.0, StatusCode::OK);
    assert_eq!(retry.1["agentId"], success["agentId"]);
    assert_eq!(event_count(&pool).await, 1);
    wait_current(&app, &service, "@BE", Some("session-a")).await;

    let resolved = get(
        &app,
        "/agents/resolve?product=Chat&role=%40BE",
        Some(&service),
    )
    .await;
    assert_eq!(resolved.0, StatusCode::OK);
    assert_eq!(resolved.1["registered"], true);
    let listed = get(&app, "/agents?product=Chat", Some(&agent)).await;
    assert_eq!(listed.0, StatusCode::OK);
    assert_eq!(listed.1[0]["sessionId"], Value::Null);
    assert_eq!(
        get(&app, "/agents?product=XDiary", Some(&agent)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/agents/resolve?product=Chat&role=%40BE",
            Some(&agent)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/agents/current-session?product=Chat&role=%40BE",
            Some(&agent)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/agents/session-bindings?product=Chat",
            Some(&service)
        )
        .await
        .1[0]["sessionId"],
        "session-a"
    );
    let wrong_service = jwt("XDiary", "@Messages", "service");
    assert_eq!(
        get(
            &app,
            "/agents/session-bindings?product=Chat",
            Some(&wrong_service)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    let no_op_token = Uuid::new_v4();
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(no_op_token, "@BE", "session-a")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(event_count(&pool).await, 1);
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(no_op_token, "@BE", "session-b")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        event_count(&pool).await,
        2,
        "no-op correlation token must not be persisted"
    );
    wait_current(&app, &service, "@BE", Some("session-b")).await;

    assert_eq!(
        post(
            &app,
            "/agents/remove",
            Some(&agent),
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@BE"})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            &app,
            "/agents/remove",
            Some(&owner),
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@BE"})
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_current(&app, &service, "@BE", None).await;
    assert_eq!(
        get(
            &app,
            "/agents/resolve?product=Chat&role=%40BE",
            Some(&service)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let registry_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        registry_count, 2,
        "register+rebind are logged; no-op and Remove are not"
    );
    let metrics = get(&app, "/metrics", None).await;
    assert_eq!(metrics.0, StatusCode::OK);
    assert!(metrics.2.contains("chat-agents"));
    assert!(metrics.2.contains("agents/register"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn deregister_reservation_concurrency_and_bypass_rules_match_baseline() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@BE", "session-a")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_current(&app, &service, "@BE", Some("session-a")).await;
    let deregister_token = Uuid::new_v4();
    let deregister = json!({"correlationToken":deregister_token,"product":"Chat","role":"@BE"});
    assert_eq!(
        post(&app, "/agents/deregister", None, deregister.clone())
            .await
            .0,
        StatusCode::OK
    );
    wait_current(&app, &service, "@BE", None).await;
    assert_eq!(
        post(&app, "/agents/deregister", None, deregister).await.0,
        StatusCode::OK
    );
    assert_eq!(event_count(&pool).await, 2);
    assert_eq!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@BE"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(event_count(&pool).await, 2);
    assert_eq!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@NO"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@TE", "session-a")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_current(&app, &service, "@TE", Some("session-a")).await;
    let left = post(
        &app,
        "/agents/register",
        None,
        register_body(Uuid::new_v4(), "@C1", "session-race"),
    );
    let right = post(
        &app,
        "/agents/register",
        None,
        register_body(Uuid::new_v4(), "@C2", "session-race"),
    );
    let (left, right) = tokio::join!(left, right);
    let statuses = [left.0, right.0];
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::OK)
            .count(),
        1
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|status| **status == StatusCode::BAD_REQUEST)
            .count(),
        1
    );

    let bypass = build_postgres_app(pool.clone(), pool.clone(), AgentsAuth::Bypass)
        .await
        .unwrap();
    assert_eq!(
        get(&bypass, "/agents/session-bindings?product=Chat", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(get(&bypass, "/agents", None).await.0, StatusCode::OK);
    assert_eq!(
        get(
            &bypass,
            "/agents/current-session?product=Chat&role=%40TE",
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(
            &bypass,
            "/agents/remove",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@TE"})
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn registry_stream_live_replay_cursor_heartbeat_and_remove_match_baseline() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let owner = jwt("Chat", "@EX", "agent");
    assert_eq!(
        get(&app, "/notifications/stream?product=Chat", None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&app, "/notifications/stream", None).await.0,
        StatusCode::BAD_REQUEST
    );
    let other_agent = jwt("XDiary", "@BE", "agent");
    assert_eq!(
        get(
            &app,
            "/notifications/stream?product=Chat",
            Some(&other_agent)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    let live = stream_response(&app, Some(&service), None).await;
    assert_eq!(live.status(), StatusCode::OK);
    assert_eq!(
        live.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(live.headers()[header::CACHE_CONTROL], "no-cache, no-store");
    let mut live_body = live.into_body();
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@RS", "session-rs")
        )
        .await
        .0,
        StatusCode::OK
    );
    let (registered_id, registered) = frame_payload(&next_frame(&mut live_body).await);
    assert_eq!(registered["eventType"], "chat.agent-registered.v1");
    assert_eq!(registered["role"], "@RS");
    assert_eq!(registered["sessionId"], "session-rs");
    wait_current(&app, &service, "@RS", Some("session-rs")).await;

    assert_eq!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RS"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (deregistered_id, deregistered) = frame_payload(&next_frame(&mut live_body).await);
    assert_eq!(deregistered["eventType"], "chat.agent-deregistered.v1");
    assert_eq!(deregistered["sessionId"], Value::Null);
    assert_eq!(deregistered["registeredAt"], Value::Null);

    let replay = stream_response(&app, Some(&service), Some(&registered_id)).await;
    assert_eq!(replay.status(), StatusCode::OK);
    let mut replay_body = replay.into_body();
    let (replayed_id, replayed) = frame_payload(&next_frame(&mut replay_body).await);
    assert_eq!(replayed_id, deregistered_id);
    assert_eq!(replayed["eventType"], "chat.agent-deregistered.v1");

    let unknown = stream_response(&app, Some(&service), Some(&Uuid::new_v4().to_string())).await;
    assert_eq!(unknown.status(), StatusCode::CONFLICT);
    let malformed = stream_response(&app, Some(&service), Some("not-a-guid")).await;
    assert_eq!(malformed.status(), StatusCode::CONFLICT);

    let no_cursor = stream_response(&app, Some(&service), None).await;
    let mut no_cursor_body = no_cursor.into_body();
    assert!(
        tokio::time::timeout(Duration::from_millis(100), no_cursor_body.frame())
            .await
            .is_err(),
        "no cursor must be live-only"
    );
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@RS2", "session-rs2")
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, second) = frame_payload(&next_frame(&mut no_cursor_body).await);
    assert_eq!(second["role"], "@RS2");
    assert_eq!(
        post(
            &app,
            "/agents/remove",
            Some(&owner),
            json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RS2"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(100), no_cursor_body.frame())
            .await
            .is_err(),
        "Remove must not emit registry event"
    );
    let registry_count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(registry_count, 3);

    std::env::set_var("Sse__HeartbeatMs", "30");
    let heartbeat = stream_response(&app, Some(&service), None).await;
    let mut heartbeat_body = heartbeat.into_body();
    assert_eq!(next_frame(&mut heartbeat_body).await, ": heartbeat\n\n");
    std::env::remove_var("Sse__HeartbeatMs");
}

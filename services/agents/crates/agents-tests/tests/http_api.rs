use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agents_api::{
    build_app, build_postgres_app, build_postgres_app_with_mode, build_postgres_host_with_mode,
    build_services, AgentsAuth,
};
use agents_domain::AgentsContractMode;
use agents_internal_contracts::agent_id;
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

fn jwt_without_product(role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss":"chat", "aud":"chat", "exp":now+600,
            "role":role, "kind":kind,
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

async fn wait_resolve(
    app: &Router,
    service: &str,
    product: &str,
    role: &str,
    registered: bool,
    session: Option<&str>,
) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let path = format!(
                "/agents/resolve?product={product}&role={}",
                role.replace('@', "%40")
            );
            let (status, body, _) = get(app, &path, Some(service)).await;
            if status == StatusCode::OK
                && body["registered"] == registered
                && session.is_none_or(|session| body["sessionId"] == session)
            {
                return;
            }
            assert!(status == StatusCode::OK || status == StatusCode::NOT_FOUND);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
}

async fn wait_registry_count(pool: &PgPool, expected: i64) {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let count: i64 =
                sqlx::query_scalar(r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            if count == expected {
                return;
            }
            assert!(count < expected);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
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
    assert!(frame
        .lines()
        .any(|line| line == format!("event: {}", payload["eventType"].as_str().unwrap())));
    (id, payload)
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn missing_identity_deregister_defaults_to_split_400_and_legacy_200_without_writes() {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let default_services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let default_app = build_app(default_services, AgentsAuth::Bypass).unwrap();
    let legacy_app = build_postgres_app_with_mode(
        pool.clone(),
        pool.clone(),
        AgentsAuth::Bypass,
        AgentsContractMode::Legacy,
    )
    .await
    .unwrap();
    let body = json!({
        "correlationToken": Uuid::new_v4(),
        "product": "Chat",
        "role": "@MISSING"
    });

    let split = post(&default_app, "/agents/deregister", None, body.clone()).await;
    assert_eq!(split.0, StatusCode::BAD_REQUEST);
    assert_eq!(split.1["success"], false);
    assert!(split.2.contains("product/role"));

    let expected_id = agent_id("Chat", "@MISSING");
    assert_ne!(expected_id, Uuid::nil());
    let legacy = post(&legacy_app, "/agents/deregister", None, body.clone()).await;
    assert_eq!(legacy.0, StatusCode::OK);
    assert_eq!(legacy.1["success"], true);
    assert_eq!(legacy.1["agentId"], expected_id.to_string());
    assert_eq!(legacy.1["reasons"], json!([]));

    let retry = post(&legacy_app, "/agents/deregister", None, body).await;
    assert_eq!(retry.0, StatusCode::OK);
    assert_eq!(retry.1, legacy.1);

    assert_eq!(event_count(&pool).await, 0);
    for table in [
        r#""ReadModel"."registry_events""#,
        r#""ReadModel"."agent_session_reservations""#,
        r#""ReadModel"."agents""#,
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "unexpected rows in {table}");
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_host_deep_health_probes_both_pools_independently() {
    let url = database_url().await;
    let command_pool = PgPool::connect(&url).await.unwrap();
    let read_pool = PgPool::connect(&url).await.unwrap();
    let (app, _) = build_postgres_host_with_mode(
        command_pool,
        read_pool.clone(),
        AgentsAuth::required(KEY).unwrap(),
        AgentsContractMode::Split,
    )
    .await
    .unwrap();

    let (status, body, _) = get(&app, "/health/deep", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["checks"]["postgres_command"]["status"], "ok");
    assert_eq!(body["checks"]["postgres_read"]["status"], "ok");

    read_pool.close().await;
    let (status, body, _) = get(&app, "/health/deep", None).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["status"], "degraded");
    assert_eq!(body["checks"]["postgres_command"]["status"], "ok");
    assert_eq!(body["checks"]["postgres_read"]["status"], "fail");
    assert_eq!(get(&app, "/health", None).await.0, StatusCode::OK);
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
    assert!(listed
        .1
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["role"] == "@BE" && row["registered"] == true));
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
    let identity = metrics
        .2
        .lines()
        .find(|line| line.starts_with("agents_service_info{"))
        .expect("missing agents identity gauge");
    assert!(identity.contains(r#"service="agents""#));
    assert!(identity.contains(r#"service_name="agents""#));
    assert!(identity.ends_with(" 1"));
    assert!(metrics.2.contains("agents/register"));
    // Owner-approved platform exclusion: process_runtime_dotnet_gc is .NET-only.
    // Rust exports real CPU/memory below; no fictitious GC series is emitted.
    for expected in [
        "process_cpu_time_seconds_total",
        "process_memory_usage_bytes",
        "http_server_request_duration",
    ] {
        assert!(metrics.2.contains(expected), "missing metric {expected}");
    }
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
    wait_resolve(&app, &service, "Chat", "@BE", false, None).await;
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

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn authenticated_session_subject_matches_both_journals_and_sse() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let live = stream_response(&app, Some(&service), None).await;
    assert_eq!(live.status(), StatusCode::OK);
    let mut stream = live.into_body();
    let mut history = Vec::new();
    for (product, role, session, expected) in [
        ("Chat", "@BE", Some("first"), "@BE"),
        ("XDiary", "@BE", Some("foreign"), "@BE@XDiary"),
        ("Chat", "@DO", Some("other"), "@DO@Chat"),
        ("Chat", "@BE", Some("rebound"), "@BE"),
        ("Chat", "@BE", None, "@BE"),
    ] {
        let actor = jwt(product, role, "agent");
        let token = Uuid::new_v4();
        let (path, body) = match session {
            Some(id) => ("/agents/register", register_body(token, "@BE", id)),
            None => (
                "/agents/deregister",
                json!({"correlationToken":token,"product":"Chat","role":"@BE"}),
            ),
        };
        let (status, _, _) = post(&app, path, Some(&actor), body).await;
        assert_eq!(status, StatusCode::OK);
        // frame_payload also compares the SSE id line with data.eventId.
        let (id, frame) = frame_payload(&next_frame(&mut stream).await);
        let (subject, stored): (String, String) = sqlx::query_as(
            r#"SELECT d."SubjectName", r."Payload"->>'Role'
               FROM "Commands"."DomainEvents" d JOIN "ReadModel"."registry_events" r
               ON r."Payload"->>'CorrelationId' = d."CorrelationToken"::text
               WHERE d."CorrelationToken" = $1 AND d."Id" = $2
                 AND r."Id"::text = $3 AND r."Payload"->>'EventId' = r."Id"::text"#,
        )
        .bind(token)
        .bind(agent_id("Chat", "@BE"))
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(subject, expected);
        assert_eq!(stored, subject);
        assert_eq!(frame["role"], stored);
        assert_eq!(frame["product"], "Chat");
        assert_eq!(frame["correlationId"], token.to_string());
        wait_current(&app, &service, "@BE", session).await;
        history.push((id, frame));
    }
    drop(stream);
    assert_eq!(event_count(&pool).await, 5);
    wait_registry_count(&pool, 5).await;

    // All writes have completed. Every cursor must replay exactly the remaining
    // live frames, including a zero-length suffix after the final release.
    for (index, (cursor, _)) in history.iter().enumerate() {
        let replay = stream_response(&app, Some(&service), Some(cursor)).await;
        assert_eq!(replay.status(), StatusCode::OK);
        let mut body = replay.into_body();
        for expected in &history[index + 1..] {
            let actual = frame_payload(&next_frame(&mut body).await);
            assert_eq!(&actual, expected);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(100), body.frame())
                .await
                .is_err(),
            "unexpected extra frame or closed stream after cursor {index}"
        );
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn mixed_registry_replays_both_cursor_formats_and_keeps_camel_case_sse() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let dotnet = |id: Uuid, product: &str, version: i64| {
        json!({
            "EventId":id, "EventType":"chat.agent-deregistered.v1", "OccurredAt":version,
            "Version":version, "Product":product, "Role":"@NET", "SessionId":null,
            "RegisteredAt":null, "CorrelationId":null
        })
    };
    let legacy = |id: Uuid, product: &str| {
        json!({
            "eventId":id, "eventType":"chat.agent-registered.v1", "occurredAt":900,
            "version":900, "product":product, "role":"@OLD", "sessionId":"legacy",
            "registeredAt":900, "correlationId":null
        })
    };
    // Neither event IDs nor aggregate versions define registry replay order.
    let net_cursor = Uuid::from_u128(5);
    let rust_cursor = Uuid::from_u128(4);
    let foreign_net = Uuid::from_u128(3);
    let foreign_rust = Uuid::from_u128(2);
    let removed = Uuid::from_u128(1);
    for (id, payload) in [
        (net_cursor, dotnet(net_cursor, "Chat", 100)),
        (rust_cursor, legacy(rust_cursor, "Chat")),
        (foreign_net, dotnet(foreign_net, "XDiary", 110)),
        (foreign_rust, legacy(foreign_rust, "XDiary")),
        (removed, dotnet(removed, "Chat", 120)),
    ] {
        sqlx::query(
            r#"INSERT INTO "ReadModel"."registry_events" ("Id", "Payload") VALUES ($1, $2)"#,
        )
        .bind(id)
        .bind(payload)
        .execute(&pool)
        .await
        .unwrap();
    }
    let expected_removed = json!({
        "eventId":removed, "eventType":"chat.agent-deregistered.v1", "occurredAt":120,
        "version":120, "product":"Chat", "role":"@NET", "sessionId":null,
        "registeredAt":null, "correlationId":null
    });
    let replay = stream_response(&app, Some(&service), Some(&net_cursor.to_string())).await;
    assert_eq!(replay.status(), StatusCode::OK);
    let mut body = replay.into_body();
    assert_eq!(
        frame_payload(&next_frame(&mut body).await).1,
        legacy(rust_cursor, "Chat")
    );
    assert_eq!(
        frame_payload(&next_frame(&mut body).await).1,
        expected_removed
    );

    let token = Uuid::new_v4();
    let command = register_body(token, "@NEW", "current");
    assert_eq!(
        post(&app, "/agents/register", None, command).await.0,
        StatusCode::OK
    );
    let (id, live) = frame_payload(&next_frame(&mut body).await);
    let stored: Value = sqlx::query_scalar(
        r#"SELECT "Payload" FROM "ReadModel"."registry_events" WHERE "Id" = $1"#,
    )
    .bind(Uuid::parse_str(&id).unwrap())
    .fetch_one(&pool)
    .await
    .unwrap();
    let version = stored["Version"].as_i64().unwrap();
    assert_eq!(
        stored,
        json!({
            "EventId":id, "EventType":"chat.agent-registered.v1", "OccurredAt":version,
            "Version":version, "Product":"Chat", "Role":"@NEW", "SessionId":"current",
            "RegisteredAt":version, "CorrelationId":token
        })
    );
    assert_eq!(
        live,
        json!({
            "eventId":id, "eventType":"chat.agent-registered.v1", "occurredAt":version,
            "version":version, "product":"Chat", "role":"@NEW", "sessionId":"current",
            "registeredAt":version, "correlationId":token
        })
    );

    let resumed = stream_response(&app, Some(&service), Some(&rust_cursor.to_string())).await;
    assert_eq!(resumed.status(), StatusCode::OK);
    let mut body = resumed.into_body();
    assert_eq!(
        frame_payload(&next_frame(&mut body).await).1,
        expected_removed
    );
    assert_eq!(frame_payload(&next_frame(&mut body).await).1, live);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cross_product_session_conflict_body_and_release_match_dotnet() {
    let (app, _pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register_body(Uuid::new_v4(), "@FIRST", "shared-session")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_resolve(
        &app,
        &service,
        "Chat",
        "@FIRST",
        true,
        Some("shared-session"),
    )
    .await;

    let rejected = post(&app, "/agents/register", None, json!({
        "correlationToken":Uuid::new_v4(),"product":"XDiary","role":"@SECOND","sessionId":"shared-session"
    })).await;
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    assert!(rejected.2.contains("session bound to another identity"));
    assert_eq!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({
                "correlationToken":Uuid::new_v4(),"product":"Chat","role":"@FIRST"
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_resolve(&app, &service, "Chat", "@FIRST", false, None).await;

    assert_eq!(post(&app, "/agents/register", None, json!({
        "correlationToken":Uuid::new_v4(),"product":"XDiary","role":"@SECOND","sessionId":"shared-session"
    })).await.0, StatusCode::OK);
    wait_resolve(
        &app,
        &service,
        "XDiary",
        "@SECOND",
        true,
        Some("shared-session"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn full_registry_sequence_preserves_counts_and_distinct_registered_ids() {
    let (app, pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let register = |token, session: &str| register_body(token, "@RG", session);
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register(Uuid::new_v4(), "session-1")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_registry_count(&pool, 1).await;
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register(Uuid::new_v4(), "session-1")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(scalar_registry_count(&pool).await, 1);
    assert_eq!(
        post(
            &app,
            "/agents/deregister",
            None,
            json!({
                "correlationToken":Uuid::new_v4(),"product":"Chat","role":"@RG"
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_registry_count(&pool, 2).await;
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register(Uuid::new_v4(), "session-2")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_registry_count(&pool, 3).await;
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register(Uuid::new_v4(), "session-3")
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_registry_count(&pool, 4).await;
    assert_eq!(
        post(
            &app,
            "/agents/register",
            None,
            register(Uuid::new_v4(), "session-3")
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(scalar_registry_count(&pool).await, 4);

    let registered = sqlx::query_scalar::<_, Value>(
        r#"SELECT "Payload" FROM "ReadModel"."registry_events"
           WHERE "Payload"->>'EventType' = 'chat.agent-registered.v1' ORDER BY "Sequence""#,
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(registered.len(), 3);
    assert_eq!(
        registered
            .iter()
            .map(|row| row["SessionId"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["session-1", "session-2", "session-3"]
    );
    assert!(registered.iter().all(|row| row["Product"] == "Chat"));
    let mut ids = registered
        .iter()
        .map(|row| row["EventId"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 3);
}

async fn scalar_registry_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn session_bindings_dual_product_isolation_and_full_auth_matrix_match_dotnet() {
    let (app, _pool) = app(AgentsAuth::required(KEY).unwrap()).await;
    let chat_service = jwt("Chat", "@service", "service");
    let diary_service = jwt("XDiary", "@service", "service");
    assert_eq!(post(&app, "/agents/register", None, json!({
        "correlationToken":Uuid::new_v4(),"product":"Chat","role":"@SB","sessionId":"chat-session"
    })).await.0, StatusCode::OK);
    assert_eq!(post(&app, "/agents/register", None, json!({
        "correlationToken":Uuid::new_v4(),"product":"XDiary","role":"@SB","sessionId":"diary-session"
    })).await.0, StatusCode::OK);
    wait_resolve(
        &app,
        &chat_service,
        "Chat",
        "@SB",
        true,
        Some("chat-session"),
    )
    .await;
    wait_resolve(
        &app,
        &chat_service,
        "XDiary",
        "@SB",
        true,
        Some("diary-session"),
    )
    .await;

    let chat = get(
        &app,
        "/agents/session-bindings?product=Chat",
        Some(&chat_service),
    )
    .await;
    let diary = get(
        &app,
        "/agents/session-bindings?product=XDiary",
        Some(&diary_service),
    )
    .await;
    assert_eq!(chat.0, StatusCode::OK);
    assert_eq!(diary.0, StatusCode::OK);
    assert_eq!(chat.1.as_array().unwrap().len(), 1);
    assert_eq!(diary.1.as_array().unwrap().len(), 1);
    assert_eq!(chat.1[0]["product"], "Chat");
    assert_eq!(diary.1[0]["product"], "XDiary");
    assert_eq!(chat.1[0]["sessionId"], "chat-session");
    assert_eq!(diary.1[0]["sessionId"], "diary-session");
    assert!(chat.1[0]["registeredAt"].as_i64().unwrap() > 0);
    assert!(diary.1[0]["registeredAt"].as_i64().unwrap() > 0);
    assert_ne!(chat.1[0]["sessionId"], diary.1[0]["sessionId"]);
    let public = get(&app, "/agents?product=Chat", Some(&chat_service)).await;
    assert_eq!(public.0, StatusCode::OK);
    let public_rows = public
        .1
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["role"] == "@SB")
        .collect::<Vec<_>>();
    assert_eq!(public_rows.len(), 1);
    assert_eq!(public_rows[0]["sessionId"], Value::Null);

    let no_agents = jwt("NoAgents", "@service", "service");
    let no_agents_result = get(
        &app,
        "/agents/session-bindings?product=NoAgents",
        Some(&no_agents),
    )
    .await;
    assert_eq!(no_agents_result.0, StatusCode::OK);
    assert_eq!(no_agents_result.1, json!([]));
    assert_eq!(
        get(&app, "/agents/session-bindings?product=Chat", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(
            &app,
            "/agents/session-bindings?product=Chat",
            Some("invalid")
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let agent = jwt("Chat", "@SB", "agent");
    assert_eq!(
        get(&app, "/agents/session-bindings?product=Chat", Some(&agent))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/agents/session-bindings?product=XDiary",
            Some(&chat_service)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let without_product = jwt_without_product("@service", "service");
    assert_eq!(
        get(
            &app,
            "/agents/session-bindings?product=Chat",
            Some(&without_product)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&app, "/agents/session-bindings", Some(&chat_service))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

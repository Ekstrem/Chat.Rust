use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use agents_api::{
    build_app, build_app_with_session_access, build_services, AgentsAuth, SessionAccess,
    SessionAccessIssuerError, SessionAccessMap, SessionAccessRevision, SessionCredentialIssuer,
    SessionTokenIssuer,
};
use agents_internal_contracts::AgentRegistrationReceipt;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "agents-session-access-test-key-32-bytes";
const SOURCE_COMMIT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const MAPPING: &str = r#"{
  "schemaVersion":1,
  "mappingVersion":1,
  "sessions":[
    {"sessionName":"mrd-plans","product":"Chat","role":"@MRD"},
    {"sessionName":"pd-client","product":"Chat","role":"@PD"}
  ]
}"#;

struct TestResponse {
    status: StatusCode,
    body: Value,
    text: String,
    cache_control: Option<String>,
}

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit Agents session-access PG run");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_access_{}", Uuid::new_v4().simple());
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

fn mapping() -> SessionAccessMap {
    let revision = SessionAccessRevision::for_mapping(SOURCE_COMMIT, MAPPING.as_bytes()).unwrap();
    SessionAccessMap::from_bytes(MAPPING.as_bytes(), revision).unwrap()
}

async fn app_with_issuer(pool: PgPool, issuer: Arc<dyn SessionCredentialIssuer>) -> Router {
    let services = build_services(pool.clone(), pool).await.unwrap();
    build_app_with_session_access(
        services,
        AgentsAuth::Bypass,
        Some(SessionAccess::new(mapping(), issuer)),
    )
    .unwrap()
}

async fn credential_app(pool: PgPool) -> Router {
    app_with_issuer(pool, Arc::new(SessionTokenIssuer::new(KEY, 300).unwrap())).await
}

fn credential_body(token: Uuid, name: &str, role: &str, session: &str) -> Value {
    json!({
        "correlationToken":token,
        "product":"Chat",
        "role":role,
        "sessionId":session,
        "sessionName":name
    })
}

async fn post(app: &Router, path: &str, body: Value) -> TestResponse {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let cache_control = response
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    TestResponse {
        status,
        body,
        text,
        cache_control,
    }
}

fn assert_no_credential(response: &TestResponse) {
    assert_eq!(response.cache_control.as_deref(), Some("no-store"));
    assert!(response.body.get("accessToken").is_none());
    assert!(response.body.get("accessExpiresAt").is_none());
}

fn claims(response: &TestResponse) -> Value {
    assert_eq!(response.status, StatusCode::OK, "{}", response.text);
    assert_eq!(response.cache_control.as_deref(), Some("no-store"));
    let mut validation = Validation::new(Algorithm::HS256);
    validation.set_issuer(&["chat"]);
    validation.set_audience(&["chat"]);
    decode::<Value>(
        response.body["accessToken"].as_str().unwrap(),
        &DecodingKey::from_secret(KEY.as_bytes()),
        &validation,
    )
    .unwrap()
    .claims
}

async fn event_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn credential_first_noop_replay_rebind_recreate_and_conflicts_use_canonical_session() {
    let pool = PgPool::connect(&database_url().await).await.unwrap();
    let app = credential_app(pool.clone()).await;
    let first_token = Uuid::new_v4();
    let first_body = credential_body(first_token, "mrd-plans", "@MRD", "runtime-a");
    let first = post(&app, "/agents/register", first_body.clone()).await;
    let first_claims = claims(&first);
    assert_eq!(first.body["success"], true);
    assert_eq!(first.body["sessionId"], "runtime-a");
    assert_eq!(first_claims["product"], "Chat");
    assert_eq!(first_claims["role"], "@MRD");
    assert_eq!(first_claims["sessionId"], "runtime-a");
    assert_eq!(first_claims["kind"], "agent");
    assert_eq!(
        first.body["accessExpiresAt"].as_u64().unwrap(),
        first_claims["exp"].as_u64().unwrap() * 1_000
    );
    assert_eq!(event_count(&pool).await, 1);

    let no_op = post(
        &app,
        "/agents/register",
        credential_body(Uuid::new_v4(), "mrd-plans", "@MRD", "runtime-a"),
    )
    .await;
    assert_eq!(claims(&no_op)["sessionId"], "runtime-a");
    assert_ne!(
        no_op.body["accessToken"], first.body["accessToken"],
        "a no-op gets a fresh API credential without a DomainEvent"
    );
    assert_eq!(event_count(&pool).await, 1);

    let replay = post(&app, "/agents/register", first_body.clone()).await;
    assert_eq!(claims(&replay)["sessionId"], "runtime-a");
    assert_eq!(event_count(&pool).await, 1);

    for invalid in [
        credential_body(Uuid::new_v4(), "unknown", "@MRD", "runtime-x"),
        credential_body(Uuid::new_v4(), "MRD-PLANS", "@MRD", "runtime-x"),
        credential_body(Uuid::new_v4(), "mrd-plan", "@MRD", "runtime-x"),
        credential_body(Uuid::new_v4(), "", "@MRD", "runtime-x"),
        credential_body(Uuid::new_v4(), "mrd-plans", "@PD", "runtime-x"),
        credential_body(Uuid::new_v4(), "mrd-plans", "@MRD", ""),
    ] {
        let response = post(&app, "/agents/register", invalid).await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST);
        assert_eq!(response.body["errorCode"], "invalid-session-mapping");
        assert_no_credential(&response);
    }
    assert_eq!(
        event_count(&pool).await,
        1,
        "mapping failures write nothing"
    );

    let mismatch = post(
        &app,
        "/agents/register",
        credential_body(first_token, "mrd-plans", "@MRD", "different-runtime"),
    )
    .await;
    assert_eq!(mismatch.status, StatusCode::CONFLICT);
    assert_eq!(mismatch.body["errorCode"], "correlation-conflict");
    assert_no_credential(&mismatch);
    let other_mapping = post(
        &app,
        "/agents/register",
        credential_body(first_token, "pd-client", "@PD", "runtime-a"),
    )
    .await;
    assert_eq!(other_mapping.status, StatusCode::CONFLICT);
    assert_eq!(other_mapping.body["errorCode"], "correlation-conflict");
    assert_no_credential(&other_mapping);

    let rebind_token = Uuid::new_v4();
    let rebind_body = credential_body(rebind_token, "mrd-plans", "@MRD", "runtime-b");
    let rebind = post(&app, "/agents/register", rebind_body.clone()).await;
    assert_eq!(claims(&rebind)["sessionId"], "runtime-b");
    assert_eq!(event_count(&pool).await, 2);
    let superseded = post(&app, "/agents/register", first_body).await;
    assert_eq!(superseded.status, StatusCode::CONFLICT);
    assert_eq!(superseded.body["errorCode"], "registration-superseded");
    assert_no_credential(&superseded);

    let deregister_token = Uuid::new_v4();
    let deregister = post(
        &app,
        "/agents/deregister",
        json!({"correlationToken":deregister_token,"product":"Chat","role":"@MRD"}),
    )
    .await;
    assert_eq!(deregister.status, StatusCode::OK);
    let recreated = post(
        &app,
        "/agents/register",
        credential_body(Uuid::new_v4(), "mrd-plans", "@MRD", "runtime-c"),
    )
    .await;
    assert_eq!(claims(&recreated)["sessionId"], "runtime-c");
    assert_eq!(event_count(&pool).await, 4);
    let old_rebind = post(&app, "/agents/register", rebind_body).await;
    assert_eq!(old_rebind.status, StatusCode::CONFLICT);
    assert_eq!(old_rebind.body["errorCode"], "registration-superseded");
    assert_no_credential(&old_rebind);

    let command_type_mismatch = post(
        &app,
        "/agents/register",
        credential_body(deregister_token, "mrd-plans", "@MRD", "runtime-c"),
    )
    .await;
    assert_eq!(command_type_mismatch.status, StatusCode::CONFLICT);
    assert_eq!(
        command_type_mismatch.body["errorCode"],
        "correlation-conflict"
    );
    assert_no_credential(&command_type_mismatch);

    let legacy = post(
        &app,
        "/agents/register",
        json!({
            "correlationToken":Uuid::new_v4(),
            "product":"Chat",
            "role":"@MRD",
            "sessionId":"runtime-c"
        }),
    )
    .await;
    assert_eq!(legacy.status, StatusCode::OK);
    assert!(legacy.body.get("accessToken").is_none());
    assert!(legacy.body.get("accessExpiresAt").is_none());
    assert!(legacy.body.get("sessionId").is_none());
    assert_eq!(event_count(&pool).await, 4);

    let disabled_services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let disabled = build_app(disabled_services, AgentsAuth::Bypass).unwrap();
    let unavailable = post(
        &disabled,
        "/agents/register",
        credential_body(Uuid::new_v4(), "pd-client", "@PD", "runtime-pd"),
    )
    .await;
    assert_eq!(unavailable.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(unavailable.body["errorCode"], "session-access-unavailable");
    assert_no_credential(&unavailable);
    assert_eq!(event_count(&pool).await, 4);
}

struct FlakyIssuer {
    fail: AtomicBool,
    inner: SessionTokenIssuer,
}

impl SessionCredentialIssuer for FlakyIssuer {
    fn issue(
        &self,
        receipt: &AgentRegistrationReceipt,
    ) -> Result<agents_api::IssuedSessionAccess, SessionAccessIssuerError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(SessionAccessIssuerError);
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        self.inner.issue_at(receipt, now)
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn issuer_failure_same_token_retry_keeps_one_event_and_no_token_in_storage_or_metrics() {
    let pool = PgPool::connect(&database_url().await).await.unwrap();
    let issuer = Arc::new(FlakyIssuer {
        fail: AtomicBool::new(true),
        inner: SessionTokenIssuer::new(KEY, 300).unwrap(),
    });
    let app = app_with_issuer(pool.clone(), issuer.clone()).await;
    let body = credential_body(Uuid::new_v4(), "mrd-plans", "@MRD", "runtime-retry");

    let failed = post(&app, "/agents/register", body.clone()).await;
    assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(failed.body["success"], true);
    assert_eq!(failed.body["registrationCommitted"], true);
    assert_eq!(failed.body["errorCode"], "access-token-unavailable");
    assert_no_credential(&failed);
    assert_eq!(event_count(&pool).await, 1);

    issuer.fail.store(false, Ordering::SeqCst);
    let retry = post(&app, "/agents/register", body.clone()).await;
    let retry_claims = claims(&retry);
    assert_eq!(retry_claims["sessionId"], "runtime-retry");
    assert_eq!(event_count(&pool).await, 1);
    let second_retry = post(&app, "/agents/register", body).await;
    assert_eq!(claims(&second_retry)["sessionId"], "runtime-retry");
    assert_ne!(retry.body["accessToken"], second_retry.body["accessToken"]);
    assert_eq!(event_count(&pool).await, 1);

    let marker = retry.body["accessToken"].as_str().unwrap();
    assert_token_is_absent(&pool, marker).await;
    let metrics = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/metrics")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let metrics = metrics.into_body().collect().await.unwrap().to_bytes();
    assert!(!String::from_utf8_lossy(&metrics).contains(marker));
}

async fn assert_token_is_absent(pool: &PgPool, marker: &str) {
    for (table, columns) in [
        (
            r#""Commands"."DomainEvents""#,
            &[
                "BoundedContext",
                "CommandName",
                "SubjectName",
                "ChangedValueObjectsJson",
                "Result",
            ][..],
        ),
        (
            r#""ReadModel"."agents""#,
            &["Product", "Role", "SessionId", "State"][..],
        ),
        (
            r#""ReadModel"."agent_session_reservations""#,
            &["Product", "Role", "SessionId"][..],
        ),
        (r#""ReadModel"."registry_events""#, &["Payload"][..]),
    ] {
        for column in columns {
            let count: i64 = sqlx::query_scalar(&format!(
                "SELECT COUNT(*) FROM {table} WHERE CAST(\"{column}\" AS TEXT) LIKE $1"
            ))
            .bind(format!("%{marker}%"))
            .fetch_one(pool)
            .await
            .unwrap();
            assert_eq!(count, 0, "credential leaked into {table}.{column}");
        }
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn concurrent_same_token_requests_never_issue_mismatched_credential() {
    let pool = PgPool::connect(&database_url().await).await.unwrap();
    let app = credential_app(pool.clone()).await;
    let token = Uuid::new_v4();
    let left_body = credential_body(token, "mrd-plans", "@MRD", "runtime-left");
    let right_body = credential_body(token, "mrd-plans", "@MRD", "runtime-right");
    let (left, right) = tokio::join!(
        post(&app, "/agents/register", left_body),
        post(&app, "/agents/register", right_body)
    );
    let responses = [left, right];
    assert_eq!(
        responses
            .iter()
            .filter(|response| response.status == StatusCode::OK)
            .count(),
        1
    );
    let conflict = responses
        .iter()
        .find(|response| response.status != StatusCode::OK)
        .unwrap();
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.body["errorCode"], "correlation-conflict");
    assert_no_credential(conflict);
    let issued = responses
        .iter()
        .find(|response| response.status == StatusCode::OK)
        .unwrap();
    let session = claims(issued)["sessionId"].as_str().unwrap().to_owned();
    // ChangedValueObjectsJson is the DTF envelope ARRAY:
    // [{"key":"Root","type":"AgentRoot","payload":{...}}, {"key":"SessionBinding","type":"SessionBinding","payload":{"sessionId":...}}]
    let persisted = sqlx::query_scalar::<_, String>(
        r#"SELECT envelope->'payload'->>'sessionId'
           FROM "Commands"."DomainEvents",
                jsonb_array_elements("ChangedValueObjectsJson"::jsonb) AS envelope
           WHERE envelope->>'key' = 'SessionBinding'"#,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(session, persisted);
    assert_eq!(event_count(&pool).await, 1);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn credential_database_absence_returns_no_token_and_writes_nothing() {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let observer = PgPool::connect(&url).await.unwrap();
    let app = credential_app(pool.clone()).await;
    pool.close().await;
    let response = post(
        &app,
        "/agents/register",
        credential_body(Uuid::new_v4(), "mrd-plans", "@MRD", "runtime-db"),
    )
    .await;
    assert_eq!(response.status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.cache_control.as_deref(), Some("no-store"));
    assert!(response.body.get("accessToken").is_none());
    assert_eq!(event_count(&observer).await, 0);
}

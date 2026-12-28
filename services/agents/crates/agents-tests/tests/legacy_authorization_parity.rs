use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agents_api::{build_postgres_app, AgentsAuth};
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

const KEY: &str = "agents-legacy-parity-fixture-key-32-bytes";

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn agents_without_product_lists_all_products_and_hides_sessions() {
    let app = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let chat_role = format!("@chat{}", Uuid::new_v4().simple());
    let diary_role = format!("@xd{}", Uuid::new_v4().simple());
    register(&app, "Chat", &chat_role, "chat-session", None).await;
    register(&app, "XDiary", &diary_role, "xdiary-session", None).await;
    wait_resolve(
        &app,
        &service,
        "Chat",
        &chat_role,
        true,
        Some("chat-session"),
    )
    .await;
    wait_resolve(
        &app,
        &service,
        "XDiary",
        &diary_role,
        true,
        Some("xdiary-session"),
    )
    .await;

    let listed = get(&app, "/agents", Some(&service)).await;
    assert_eq!(listed.0, StatusCode::OK);
    let rows = listed.1.as_array().unwrap();
    assert!(rows.iter().any(|row| {
        row["role"] == chat_role && row["product"] == "Chat" && row["sessionId"].is_null()
    }));
    assert!(rows.iter().any(|row| {
        row["role"] == diary_role && row["product"] == "XDiary" && row["sessionId"].is_null()
    }));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn session_conflicts_preserve_owner_and_return_domain_body_for_race() {
    let app = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let owner = format!("@owner{}", Uuid::new_v4().simple());
    let intruder = format!("@other{}", Uuid::new_v4().simple());
    register(&app, "Chat", &owner, "shared-session", None).await;
    wait_resolve(&app, &service, "Chat", &owner, true, Some("shared-session")).await;
    let rejected = post(
        &app,
        "/agents/register",
        None,
        register_body("XDiary", &intruder, "shared-session"),
    )
    .await;
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    assert!(rejected.2.contains("session bound to another identity"));
    let original = wait_resolve(&app, &service, "Chat", &owner, true, Some("shared-session")).await;
    assert_eq!(original["sessionId"], "shared-session");

    let first = format!("@first{}", Uuid::new_v4().simple());
    let second = format!("@second{}", Uuid::new_v4().simple());
    let session = format!("race-{}", Uuid::new_v4().simple());
    let (left, right) = tokio::join!(
        post(
            &app,
            "/agents/register",
            None,
            register_body("Chat", &first, &session),
        ),
        post(
            &app,
            "/agents/register",
            None,
            register_body("XDiary", &second, &session),
        )
    );
    assert!([left.0, right.0]
        .into_iter()
        .all(|status| status != StatusCode::INTERNAL_SERVER_ERROR && !status.is_server_error()));
    let conflicts = [&left, &right]
        .into_iter()
        .filter(|response| response.0 == StatusCode::BAD_REQUEST)
        .collect::<Vec<_>>();
    assert_eq!(conflicts.len(), 1, "left={left:?}; right={right:?}");
    assert!(conflicts[0].2.contains("session bound to another identity"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn rejected_composite_and_deregister_release_session_for_reuse() {
    let app = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let session = format!("released-{}", Uuid::new_v4().simple());
    let rejected = post(
        &app,
        "/agents/register",
        None,
        register_body("Chat", "@DO@DigiTFactory", &session),
    )
    .await;
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);

    let first = format!("@first{}", Uuid::new_v4().simple());
    register(&app, "XDiary", &first, &session, None).await;
    wait_resolve(&app, &service, "XDiary", &first, true, Some(&session)).await;
    let removed = post(
        &app,
        "/agents/deregister",
        None,
        json!({"correlationToken":Uuid::new_v4(),"product":"XDiary","role":first}),
    )
    .await;
    assert_eq!(removed.0, StatusCode::OK);
    wait_resolve(&app, &service, "XDiary", &first, false, None).await;

    let second = format!("@second{}", Uuid::new_v4().simple());
    register(&app, "Chat", &second, &session, None).await;
    let rebound = wait_resolve(&app, &service, "Chat", &second, true, Some(&session)).await;
    assert_eq!(rebound["sessionId"], json!(session));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn empty_session_is_rejected_without_rebinding_existing_identity() {
    let app = app(AgentsAuth::required(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let role = format!("@empty{}", Uuid::new_v4().simple());
    register(&app, "Chat", &role, "session-old", None).await;
    wait_resolve(&app, &service, "Chat", &role, true, Some("session-old")).await;
    let rejected = post(
        &app,
        "/agents/register",
        None,
        register_body("Chat", &role, ""),
    )
    .await;
    assert_eq!(rejected.0, StatusCode::BAD_REQUEST);
    assert!(rejected.2.to_lowercase().contains("sessionid"));
    let original = wait_resolve(&app, &service, "Chat", &role, true, Some("session-old")).await;
    assert_eq!(original["sessionId"], "session-old");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn optional_mode_allows_anonymous_onboarding_and_product_scoped_registration() {
    let app = app(AgentsAuth::optional(KEY).unwrap()).await;
    let service = jwt("Chat", "@Messages", "service");
    let xdiary = jwt("XDiary", "@BE", "agent");
    let optional = post(
        &app,
        "/agents/register",
        None,
        register_body("Chat", "@NEW", "session-optional"),
    )
    .await;
    assert_eq!(optional.0, StatusCode::OK);
    let scoped = post(
        &app,
        "/agents/register",
        Some(&xdiary),
        register_body("XDiary", "@BE", "session-scoped"),
    )
    .await;
    assert_eq!(scoped.0, StatusCode::OK);
    let open = post(
        &app,
        "/agents/register",
        None,
        register_body("XDiary", "@OPEN", "session-new"),
    )
    .await;
    assert_eq!(open.0, StatusCode::OK);
    wait_resolve(
        &app,
        &service,
        "Chat",
        "@NEW",
        true,
        Some("session-optional"),
    )
    .await;
    wait_resolve(
        &app,
        &service,
        "XDiary",
        "@BE",
        true,
        Some("session-scoped"),
    )
    .await;
    wait_resolve(&app, &service, "XDiary", "@OPEN", true, Some("session-new")).await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn legacy_session_duplicates_are_deduplicated_before_unique_index() {
    let url = database_url("agents_legacy_migration").await;
    let pool = PgPool::connect(&url).await.unwrap();
    sqlx::raw_sql(
        r#"CREATE SCHEMA "ReadModel";
        CREATE TABLE "ReadModel"."agents" (
            "Id" uuid NOT NULL,
            "Product" varchar(64) NOT NULL,
            "Role" varchar(64) NOT NULL,
            "SessionId" text NULL,
            "RegisteredAt" bigint NULL,
            "State" varchar(16) NOT NULL,
            "Version" bigint NOT NULL,
            CONSTRAINT "PK_agents" PRIMARY KEY ("Id")
        );"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let old = Uuid::new_v4();
    let current = Uuid::new_v4();
    let composite = Uuid::new_v4();
    for (id, product, role, registered) in [
        (old, "Chat", "@OLD", 1),
        (current, "XDiary", "@NEW", 2),
        (composite, "XDiary", "@DO@DigiTFactory", 3),
    ] {
        insert_legacy_agent(&pool, id, product, role, registered)
            .await
            .unwrap();
    }

    let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
    store.migrate().await.unwrap();
    store.migrate().await.unwrap();
    let rows: Vec<(Uuid, String, Option<String>)> = sqlx::query_as(
        r#"SELECT "Id","State","SessionId" FROM "ReadModel"."agents" ORDER BY "RegisteredAt" NULLS LAST,"Id""#,
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(rows
        .iter()
        .any(|(id, state, session)| *id == old && state == "Unbound" && session.is_none()));
    assert!(rows.iter().any(|(id, state, session)| *id == current
        && state == "Bound"
        && session.as_deref() == Some("shared-session")));
    assert!(rows
        .iter()
        .any(|(id, state, session)| *id == composite && state == "Unbound" && session.is_none()));

    let error = insert_legacy_agent(&pool, Uuid::new_v4(), "Chat", "@RACE", 3)
        .await
        .unwrap_err();
    assert_eq!(
        error
            .as_database_error()
            .and_then(|database| database.code())
            .as_deref(),
        Some("23505")
    );
}

async fn insert_legacy_agent(
    pool: &PgPool,
    id: Uuid,
    product: &str,
    role: &str,
    registered: i64,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agents"
        ("Id","Product","Role","SessionId","RegisteredAt","State","Version")
        VALUES ($1,$2,$3,'shared-session',$4,'Bound',1)"#,
    )
    .bind(id)
    .bind(product)
    .bind(role)
    .bind(registered)
    .execute(pool)
    .await
}

async fn app(auth: AgentsAuth) -> Router {
    let url = database_url("agents_legacy_auth").await;
    let pool = PgPool::connect(&url).await.unwrap();
    build_postgres_app(pool.clone(), pool, auth).await.unwrap()
}

async fn register(app: &Router, product: &str, role: &str, session: &str, token: Option<&str>) {
    let response = post(
        app,
        "/agents/register",
        token,
        register_body(product, role, session),
    )
    .await;
    assert_eq!(response.0, StatusCode::OK, "{}", response.2);
}

fn register_body(product: &str, role: &str, session: &str) -> Value {
    json!({"correlationToken":Uuid::new_v4(),"product":product,"role":role,"sessionId":session})
}

async fn wait_resolve(
    app: &Router,
    service: &str,
    product: &str,
    role: &str,
    registered: bool,
    session: Option<&str>,
) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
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
                return body;
            }
            assert!(status == StatusCode::OK || status == StatusCode::NOT_FOUND);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn database_url(prefix: &str) -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("{prefix}_{}", Uuid::new_v4().simple());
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

fn jwt(product: &str, role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({"iss":"chat","aud":"chat","exp":now+600,"product":product,"role":role,"kind":kind}),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn get_request(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

fn post_request(uri: &str, token: Option<&str>, body: Value) -> Request<Body> {
    let mut request = Request::post(uri).header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::from(body.to_string())).unwrap()
}

async fn get(app: &Router, uri: &str, token: Option<&str>) -> (StatusCode, Value, String) {
    call(app, get_request(uri, token)).await
}

async fn post(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value, String) {
    call(app, post_request(uri, token, body)).await
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value, String) {
    let response = tokio::time::timeout(Duration::from_secs(15), app.clone().oneshot(request))
        .await
        .expect("HTTP request timed out")
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.clone()))
    };
    (status, body, text)
}

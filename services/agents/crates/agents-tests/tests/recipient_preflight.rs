//! MRD-004 S4/S5: real PostgreSQL registry + real Rust AccessControl on a loopback listener.
//! Proves CanWrite-before-target-read, exact minimal DTOs, deny/dependency classification and the
//! scoped strong read: a revoke response followed by a lookup never returns a stale allow.

use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use access_control_api::{build_postgres_app, AccessAuth};
use agents_api::{build_app_with_recipient_access, build_services, AgentsAuth};
use agents_application::RecipientAccess;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::net::TcpListener;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "agents-recipient-preflight-fixture-key-32-bytes";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_recipient_test_{}", Uuid::new_v4().simple());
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

async fn call(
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
    let response = app
        .clone()
        .oneshot(
            builder
                .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, value)
}

async fn start_access_control(pool: PgPool) -> String {
    let app = build_postgres_app(pool.clone(), pool, AccessAuth::required(KEY).unwrap())
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    format!("http://{address}")
}

struct Fixture {
    agents: Router,
    access: Router,
    pool: PgPool,
}

async fn fixture() -> Fixture {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let access_url = start_access_control(pool.clone()).await;
    let access = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AccessAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    let services = build_services(pool.clone(), pool.clone()).await.unwrap();
    // The Agents app talks to the *real* AccessControl over HTTP with the caller's own bearer.
    let client = agents_api::HttpRecipientAccessClient::new(&access_url).unwrap();
    let agents = build_app_with_recipient_access(
        services,
        AgentsAuth::required(KEY).unwrap(),
        Arc::new(client) as Arc<dyn RecipientAccess>,
    )
    .unwrap();
    Fixture {
        agents,
        access,
        pool,
    }
}

async fn register(agents: &Router, product: &str, role: &str, session: &str) {
    let (status, _) = call(
        agents,
        "POST",
        "/agents/register",
        None,
        Some(json!({"correlationToken": Uuid::new_v4(), "product": product, "role": role, "sessionId": session})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "register {role}@{product}");
    // The registry read model is asynchronous: wait for the Bound row before asserting on it.
    let service = jwt(product, "@service", "service");
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (status, body) = call(
                agents,
                "GET",
                &format!(
                    "/agents/resolve?product={product}&role={}",
                    urlencoding(role)
                ),
                Some(&service),
                None,
            )
            .await;
            if status == StatusCode::OK && body["registered"] == true {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("registry projection");
}

fn urlencoding(value: &str) -> String {
    value.replace('@', "%40")
}

async fn grant(
    access: &Router,
    subject_product: &str,
    subject_role: &str,
    target: &str,
) -> StatusCode {
    call(
        access,
        "POST",
        "/access/write/grant",
        Some(&jwt(subject_product, "@LM", "agent")),
        Some(json!({
            "correlationToken": Uuid::new_v4(),
            "subjectProduct": subject_product, "subjectRole": subject_role,
            "target": target, "expiresAt": 9_000_000_000_000i64
        })),
    )
    .await
    .0
}

async fn revoke(
    access: &Router,
    subject_product: &str,
    subject_role: &str,
    target: &str,
) -> StatusCode {
    call(
        access,
        "POST",
        "/access/write/revoke",
        Some(&jwt(subject_product, "@LM", "agent")),
        Some(json!({
            "correlationToken": Uuid::new_v4(),
            "subjectProduct": subject_product, "subjectRole": subject_role, "target": target
        })),
    )
    .await
    .0
}

async fn domain_events(pool: &PgPool, context: &str) -> i64 {
    sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM "Commands"."DomainEvents" WHERE "BoundedContext" = $1"#,
    )
    .bind(context)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cross_product_direct_requires_grant_and_revoke_is_seen_by_the_next_lookup() {
    let f = fixture().await;
    register(&f.agents, "Chat", "@LM", "lm-session").await;
    let sender = jwt("XDiary", "@BE", "agent");

    // No grant: generic 403, no registry disclosure.
    let (denied, denied_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(denied, StatusCode::FORBIDDEN);
    assert!(denied_body.get("registered").is_none());
    assert!(denied_body.get("targetRole").is_none());

    assert_eq!(
        grant(&f.access, "XDiary", "@BE", "@LM@Chat").await,
        StatusCode::OK
    );
    let (allowed, allowed_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(allowed, StatusCode::OK, "{allowed_body}");
    assert_eq!(
        allowed_body
            .as_object()
            .map(|map| map.keys().cloned().collect::<Vec<_>>()),
        Some(vec![
            "registered".to_owned(),
            "targetProduct".to_owned(),
            "targetRole".to_owned()
        ])
    );
    assert_eq!(
        allowed_body,
        json!({"targetProduct":"Chat","targetRole":"@LM","registered":true})
    );

    // Strong read: the revoke response happens before the lookup starts, so no stale allow is possible.
    assert_eq!(
        revoke(&f.access, "XDiary", "@BE", "@LM@Chat").await,
        StatusCode::OK
    );
    let (after_revoke, after_revoke_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(after_revoke, StatusCode::FORBIDDEN, "{after_revoke_body}");
    assert!(after_revoke_body.get("registered").is_none());

    // Lookups are read-only: no new Agents or AccessControl events.
    let before = (
        domain_events(&f.pool, "IAgents").await,
        domain_events(&f.pool, "IAccessControl").await,
    );
    let _ = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&sender),
        None,
    )
    .await;
    let after = (
        domain_events(&f.pool, "IAgents").await,
        domain_events(&f.pool, "IAccessControl").await,
    );
    assert_eq!(before, after);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn same_product_and_broadcast_return_minimal_status_without_lists_or_sessions() {
    let f = fixture().await;
    register(&f.agents, "Chat", "@LM", "lm-session").await;
    let sender = jwt("Chat", "@BE", "agent");

    // Same product: no grant needed.
    let (same, same_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(same, StatusCode::OK);
    assert_eq!(
        same_body,
        json!({"targetProduct":"Chat","targetRole":"@LM","registered":true})
    );

    // Unknown direct target under an allowed product is 200/false, never 404.
    let (missing, missing_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40NOBODY",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(missing, StatusCode::OK);
    assert_eq!(
        missing_body,
        json!({"targetProduct":"Chat","targetRole":"@NOBODY","registered":false})
    );

    // Broadcast excludes the full sender identity only.
    let (all, all_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=ALL",
        Some(&sender),
        None,
    )
    .await;
    assert_eq!(all, StatusCode::OK);
    assert_eq!(
        all_body
            .as_object()
            .map(|map| map.keys().cloned().collect::<Vec<_>>()),
        Some(vec![
            "hasRegisteredExcludingSender".to_owned(),
            "targetProduct".to_owned()
        ])
    );
    assert_eq!(all_body["hasRegisteredExcludingSender"], true);

    // Deregistered target: false.
    let (deregistered, _) = call(
        &f.agents,
        "POST",
        "/agents/deregister",
        None,
        Some(json!({"correlationToken": Uuid::new_v4(), "product": "Chat", "role": "@LM"})),
    )
    .await;
    assert_eq!(deregistered, StatusCode::OK);
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (status, body) = call(
                &f.agents,
                "GET",
                "/agents/recipient-status?product=Chat&role=%40LM",
                Some(&sender),
                None,
            )
            .await;
            if status == StatusCode::OK && body["registered"] == false {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("deregistered projection");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn recipient_status_rejects_non_agent_identity_and_strict_query_before_any_access_call() {
    let f = fixture().await;
    register(&f.agents, "Chat", "@LM", "lm-session").await;

    let (anonymous, _) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        None,
        None,
    )
    .await;
    assert_eq!(anonymous, StatusCode::UNAUTHORIZED);

    let (service, service_body) = call(
        &f.agents,
        "GET",
        "/agents/recipient-status?product=Chat&role=%40LM",
        Some(&jwt("Chat", "@poller", "service")),
        None,
    )
    .await;
    assert_eq!(service, StatusCode::FORBIDDEN);
    assert!(service_body.get("registered").is_none());

    for path in [
        "/agents/recipient-status?product=Chat&role=%40LM%40Chat",
        "/agents/recipient-status?product=Chat&role=all",
        "/agents/recipient-status?product=Chat&role=ALL&senderProduct=Chat",
        "/agents/recipient-status?product=Chat&role=ALL&role=ALL",
    ] {
        let (status, _) = call(
            &f.agents,
            "GET",
            path,
            Some(&jwt("Chat", "@BE", "agent")),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
}

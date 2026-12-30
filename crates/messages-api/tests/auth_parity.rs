use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use messages_api::{build_budget_cqrs_host, BudgetCqrsHost, BudgetCqrsOptions, BudgetCqrsSecurity};
use messages_application::{AccessVerdict, AccessVerdictClient};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "messages-auth-parity-fixture-key-32-bytes";

struct MessagesFixture {
    app: Router,
    _host: BudgetCqrsHost,
}

impl MessagesFixture {
    async fn new() -> Self {
        let url = database_url("messages_auth").await;
        let command = PgPool::connect(&url).await.unwrap();
        let read = PgPool::connect(&url).await.unwrap();
        let security = BudgetCqrsSecurity::required(KEY, Arc::new(LegacyAccess)).unwrap();
        let host = build_budget_cqrs_host(command, read, BudgetCqrsOptions::default(), security)
            .await
            .unwrap();
        let app = host.router();
        Self { app, _host: host }
    }
}

/// AccessControl policy needed by the legacy Messages-only factory. Dynamic
/// grants are exercised against the real AccessControl service in its own
/// cross-service PostgreSQL suite; this fixture must not silently grant them.
struct LegacyAccess;

#[async_trait]
impl AccessVerdictClient for LegacyAccess {
    async fn can_read(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        if product.eq_ignore_ascii_case(target) || role.eq_ignore_ascii_case("@LM") {
            allowed()
        } else {
            denied("нет права на чтение цели")
        }
    }

    async fn can_write(&self, product: &str, role: &str, target: &str) -> AccessVerdict {
        let target_product = target
            .rsplit_once('@')
            .map(|(_, product)| product)
            .unwrap_or(target);
        let lm_bridge = role.eq_ignore_ascii_case("@LM")
            && target
                .rsplit_once('@')
                .is_some_and(|(role, _)| role.eq_ignore_ascii_case("@LM"));
        if lm_bridge || product.eq_ignore_ascii_case(target_product) {
            allowed()
        } else {
            denied("нет права на адресат")
        }
    }
}

fn allowed() -> AccessVerdict {
    AccessVerdict {
        allowed: true,
        reason: "разрешено".into(),
        escalation_role: None,
    }
}

fn denied(reason: &str) -> AccessVerdict {
    AccessVerdict {
        allowed: false,
        reason: reason.into(),
        escalation_role: Some("@LM".into()),
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract() {
    let fixture = MessagesFixture::new().await;
    let app = &fixture.app;
    let lm = jwt("Chat", "@LM", "agent");
    let ar = jwt("Chat", "@AR", "agent");
    let be = jwt("Chat", "@BE", "agent");

    assert_eq!(
        call(app, get("/messages/inbox?role=%40AR&product=Chat", None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(
            app,
            get("/messages/inbox?role=%40AR&product=Chat", Some(&lm)),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            app,
            get("/messages/inbox?role=%40AR&product=Chat", Some(&ar)),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(app, get("/messages/recent?product=XDiary", Some(&be)))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(app, send(&be, "Chat", "@AR", "impersonation", "@DO"),)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(app, send(&be, "Chat", "@LM@XDiary", "denied", "@BE"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(app, send(&lm, "Chat", "@LM@XDiary", "lm bridge", "@LM"))
            .await
            .0,
        StatusCode::OK
    );

    assert_eq!(
        call(app, send(&be, "Chat", "@AR@XDiary", "denied", "@BE"))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(app, send(&be, "Chat", "Chat", "broadcast", "@BE"))
            .await
            .0,
        StatusCode::OK
    );
    let other_product = call(app, send(&be, "Chat", "DO", "no grant", "@BE")).await;
    assert_eq!(other_product.0, StatusCode::FORBIDDEN);
    assert!(other_product.2.contains("нет права"));

    let xdiary = jwt("XDiary", "@BE", "agent");
    assert_eq!(
        call(
            app,
            send(&xdiary, "XDiary", "@AR@XDiary", "own product", "@BE"),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            app,
            send(&be, "XDiary", "@AR@XDiary", "wrong product", "@BE"),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            app,
            get("/messages/inbox?role=%40BE&product=XDiary", Some(&xdiary)),
        )
        .await
        .0,
        StatusCode::OK
    );

    let service = jwt("Chat", "@poller", "service");
    assert_eq!(
        call(app, get("/messages/recent?product=XDiary", Some(&service)))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            app,
            send(&service, "Chat", "@AR", "service write", "@poller"),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    let (health_status, health, _) = call(app, get("/hc", None)).await;
    assert_eq!(health_status, StatusCode::OK);
    assert_eq!(health, json!("ok"));
    let (health_status, health, _) = call(app, get("/health", None)).await;
    assert_eq!(health_status, StatusCode::OK);
    assert_eq!(health, json!({"status":"ok"}));
    assert_eq!(
        call(app, get("/messages/send", Some(&be))).await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn messages_api_rejects_invalid_addressee_with_400() {
    let fixture = MessagesFixture::new().await;
    let be = jwt("Chat", "@BE", "agent");
    let response = call(
        &fixture.app,
        send(&be, "Chat", "bad target", "текст", "@BE"),
    )
    .await;
    assert_eq!(response.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn authorization_malformed_target_exposes_dotnet_reason() {
    let fixture = MessagesFixture::new().await;
    let be = jwt("Chat", "@BE", "agent");
    let response = call(&fixture.app, send(&be, "Chat", "bad target", "bad", "@BE")).await;
    assert_eq!(response.0, StatusCode::BAD_REQUEST);
    assert!(response.2.contains("неверный формат"), "{}", response.2);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn optional_jwt_postgres_keeps_business_routes_closed_and_service_push_alive() {
    // main.rs deliberately maps AuthMode=optional to the same Messages policy:
    // only onboarding in Agents, health and metrics are anonymous. Constructing
    // the required Messages verifier here is therefore the production optional
    // policy, not a substitute with relaxed authentication.
    let fixture = MessagesFixture::new().await;
    let app = &fixture.app;
    let be = jwt("Chat", "@BE", "agent");

    for uri in [
        "/messages/inbox?role=%40AR&product=Chat",
        "/messages/inbox?role=%40BE&product=Chat",
        "/messages/recent?product=Chat",
        "/messages/search?product=Chat",
    ] {
        assert_eq!(
            call(app, get(uri, None)).await.0,
            StatusCode::UNAUTHORIZED,
            "{uri}"
        );
    }
    assert_eq!(
        call(
            app,
            Request::post("/messages/send")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    send_body("Chat", "@AR", "anonymous", "@BE").to_string()
                ))
                .unwrap(),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(call(app, get("/hc", None)).await.0, StatusCode::OK);
    let metrics = call(app, get("/metrics", None)).await;
    assert_eq!(metrics.0, StatusCode::OK);
    assert!(metrics.2.contains("messages_service_info"));
    assert_eq!(
        call(
            app,
            get("/messages/inbox?role=%40AR&product=Chat", Some(&be)),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            app,
            get("/messages/inbox?role=%40BE&product=Chat", Some(&be)),
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(app, send(&be, "Chat", "@AR", "optional own", "@BE"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            app,
            get(
                "/messages/inbox?role=%40BE&product=Chat",
                Some("broken-token"),
            ),
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let service = jwt("XDiary", "@service", "service");
    assert_eq!(
        call(app, get("/messages/recent?product=XDiary", Some(&service)))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            app,
            get(
                "/messages/read-cursor?role=%40AR&product=XDiary",
                Some(&service),
            ),
        )
        .await
        .0,
        StatusCode::OK
    );
    let stream = app
        .clone()
        .oneshot(get("/notifications/stream?product=XDiary", Some(&service)))
        .await
        .unwrap();
    assert_eq!(stream.status(), StatusCode::OK);
    assert!(stream.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cross_project_postgres_filters_and_product_fields_match_legacy_contract() {
    let fixture = MessagesFixture::new().await;
    let app = &fixture.app;
    let chat = jwt("Chat", "@BE", "agent");
    let diary = jwt("XDiary", "@AR", "agent");
    let chat_inbox = jwt("Chat", "@DO", "agent");
    let diary_inbox = jwt("XDiary", "@DO", "agent");
    let service = jwt("Chat", "@service", "service");

    assert_eq!(
        call(app, send(&chat, "Chat", "@DO", "chat-msg", "@BE"))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        call(app, send(&diary, "XDiary", "@DO", "xdiary-msg", "@AR"))
            .await
            .0,
        StatusCode::OK
    );

    let all = wait_get(app, "/messages/search?limit=200", &service, |body| {
        let rows = body.as_array().unwrap();
        has_text(rows, "chat-msg") && has_text(rows, "xdiary-msg")
    })
    .await;
    let rows = all.as_array().unwrap();
    assert!(rows
        .iter()
        .any(|row| row["text"] == "chat-msg" && row["product"] == "Chat"));
    assert!(rows
        .iter()
        .any(|row| row["text"] == "xdiary-msg" && row["product"] == "XDiary"));
    let filtered = wait_get(
        app,
        "/messages/search?product=Chat&limit=200",
        &service,
        |body| has_text(body.as_array().unwrap(), "chat-msg"),
    )
    .await;
    let filtered = filtered.as_array().unwrap();
    assert!(has_text(filtered, "chat-msg"));
    assert!(!has_text(filtered, "xdiary-msg"));

    let recent = wait_get(
        app,
        "/messages/recent?since=0&limit=200",
        &service,
        |body| {
            let rows = body["messages"].as_array().unwrap();
            has_text(rows, "chat-msg") && has_text(rows, "xdiary-msg")
        },
    )
    .await;
    assert!(recent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["text"] == "chat-msg" && row["product"] == "Chat"));
    assert!(recent["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["text"] == "xdiary-msg" && row["product"] == "XDiary"));
    let diary_recent = call(
        app,
        get(
            "/messages/recent?since=0&limit=200&product=XDiary",
            Some(&service),
        ),
    )
    .await;
    assert_eq!(diary_recent.0, StatusCode::OK);
    let diary_rows = diary_recent.1["messages"].as_array().unwrap();
    assert!(has_text(diary_rows, "xdiary-msg"));
    assert!(!has_text(diary_rows, "chat-msg"));

    let chat_view = wait_get(
        app,
        "/messages/inbox?role=%40DO&product=Chat",
        &chat_inbox,
        |body| !body["messages"].as_array().unwrap().is_empty(),
    )
    .await;
    assert_eq!(chat_view["messages"].as_array().unwrap().len(), 1);
    assert_eq!(chat_view["messages"][0]["product"], "Chat");
    let second_chat = call(
        app,
        get("/messages/inbox?role=%40DO&product=Chat", Some(&chat_inbox)),
    )
    .await;
    assert_eq!(second_chat.0, StatusCode::OK);
    assert_eq!(second_chat.1["messages"], json!([]));
    let diary_view = wait_get(
        app,
        "/messages/inbox?role=%40DO&product=XDiary",
        &diary_inbox,
        |body| !body["messages"].as_array().unwrap().is_empty(),
    )
    .await;
    assert_eq!(diary_view["messages"].as_array().unwrap().len(), 1);
    assert_eq!(diary_view["messages"][0]["product"], "XDiary");
}

fn has_text(rows: &[Value], expected: &str) -> bool {
    rows.iter().any(|row| row["text"] == expected)
}

async fn wait_get(app: &Router, uri: &str, token: &str, ready: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, body, text) = call(app, get(uri, Some(token))).await;
            assert_eq!(status, StatusCode::OK, "{text}");
            if ready(&body) {
                return body;
            }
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
        &json!({"iss":"chat","aud":"chat","exp":now+3600,"product":product,"role":role,"kind":kind}),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn get(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

fn send(token: &str, product: &str, to: &str, text: &str, role: &str) -> Request<Body> {
    Request::post("/messages/send")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(send_body(product, to, text, role).to_string()))
        .unwrap()
}

fn send_body(product: &str, to: &str, text: &str, role: &str) -> Value {
    json!({
        "correlationToken":Uuid::new_v4(),"product":product,"role":role,"to":to,"text":text,
        "attachments":[],"replyTo":null,"extendedFields":{}
    })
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

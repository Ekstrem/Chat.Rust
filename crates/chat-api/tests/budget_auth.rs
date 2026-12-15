use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, HeaderMap, Request, StatusCode},
    response::IntoResponse,
    routing::get,
    Json, Router,
};
use chat_api::{build_budget_cqrs_host, BudgetCqrsOptions, BudgetCqrsSecurity};
use chat_application::{AccessVerdict, AccessVerdictClient};
use chat_storage::HttpAccessVerdictClient;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "budget-auth-local-test-material-only-32-bytes";
const MACHINE_TOKEN: &str = "local-fixture-service-token";

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn budget_cqrs_uses_jwt_and_http_verdicts_before_durable_write() {
    let url =
        std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES for auth acceptance");
    let command = PgPool::connect(&url).await.unwrap();
    let read = PgPool::connect(&url).await.unwrap();
    let peer = Arc::new(VerdictPeer::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let service = Router::new()
        .route("/access/{operation}", get(verdict))
        .with_state(peer.clone());
    let (stop, closed) = tokio::sync::oneshot::channel();
    let mock = tokio::spawn(async move {
        axum::serve(listener, service)
            .with_graceful_shutdown(async {
                let _ = closed.await;
            })
            .await
    });
    let adapter = HttpAccessVerdictClient::new(&base, MACHINE_TOKEN).unwrap();
    let security = BudgetCqrsSecurity::required(KEY, Arc::new(adapter)).unwrap();
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions::default(),
        security,
    )
    .await
    .unwrap();
    let app = host.router();
    let source = format!("JwtIT{}", Uuid::new_v4().simple());
    let other = format!("{source}Peer");
    let user = jwt(&source, "@BE", "agent");
    let service_token = jwt(&source, "@service", "service");
    let role_target = format!("@DO@{other}");

    let (hc, payload) = respond(&app, get_request("/hc", None)).await;
    assert_eq!(hc, StatusCode::OK);
    assert_eq!(payload, json!("ok"));
    let (no_bearer, payload) = respond(
        &app,
        Request::get("/messages/recent")
            .header("x-chat-product", &source)
            .header("x-chat-role", "@BE")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(no_bearer, StatusCode::UNAUTHORIZED);
    assert!(payload.is_null());
    assert_eq!(
        respond(&app, get_request("/notifications/stream", None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    let mismatch = respond(
        &app,
        send(&user, &source, "@LM", &role_target, Uuid::new_v4()),
    )
    .await;
    assert_eq!(mismatch.0, StatusCode::FORBIDDEN);
    let machine_write = respond(
        &app,
        send(
            &service_token,
            &source,
            "@service",
            &role_target,
            Uuid::new_v4(),
        ),
    )
    .await;
    assert_eq!(machine_write.0, StatusCode::FORBIDDEN);
    for (role, text, reason) in [
        (
            "@BE",
            "a\u{fffd}b",
            "text: невалидный UTF-8 (обнаружен U+FFFD)",
        ),
        (
            "@BE",
            "a\0b",
            "text: управляющие символы запрещены (кроме \\n, \\r, \\t)",
        ),
        (
            "@LM",
            "a\0\u{fffd}b",
            "text: невалидный UTF-8 (обнаружен U+FFFD)",
        ),
    ] {
        let token = Uuid::new_v4();
        let (status, error) = respond(
            &app,
            send_with_text(&user, &source, role, &role_target, token, text),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            error,
            json!({"success": false, "messageId": Uuid::nil(), "reasons": [reason]})
        );
        assert_eq!(durable_subject(&command, token).await, None);
    }
    let (status, error) = respond(
        &app,
        send_with_text(
            &user,
            &source,
            "@BE",
            &role_target,
            Uuid::nil(),
            "a\u{fffd}b",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        error["reasons"],
        json!(["correlationToken: обязателен и не может быть пустым"])
    );
    assert!(peer.calls.lock().unwrap().is_empty());

    let token = Uuid::new_v4();
    let denied = respond(&app, send(&user, &source, "@BE", &role_target, token)).await;
    assert_eq!(denied.0, StatusCode::FORBIDDEN);
    assert_eq!(
        denied.1,
        json!({"reasons": ["not granted"], "escalationRole": "@LM"})
    );
    assert_eq!(durable_subject(&command, token).await, None);

    // Grant then revoke without issuing a new JWT. SubjectName uses verified
    // claim spelling even though the body legitimately varies only its case.
    peer.allowed.store(true, Ordering::SeqCst);
    let metric_before = scrape(&app).await;
    assert!(!metric_before
        .lines()
        .any(|line| is_http_count(line, "messages/send", "POST", "200")));
    let (status, sent) = respond(&app, send(&user, &source, "@be", &role_target, token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent["success"], true);
    assert_eq!(
        durable_subject(&command, token).await.as_deref(),
        Some("@BE")
    );
    let target_read = format!("/messages/recent?limit=5&product={other}");
    assert_eq!(
        respond(&app, get_request(&target_read, Some(&user)))
            .await
            .0,
        StatusCode::OK
    );
    peer.allowed.store(false, Ordering::SeqCst);
    assert_eq!(
        respond(&app, get_request(&target_read, Some(&user)))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let calls = peer.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            (
                "can-write".to_owned(),
                source.clone(),
                "@BE".to_owned(),
                role_target.clone()
            ),
            (
                "can-write".to_owned(),
                source.clone(),
                "@BE".to_owned(),
                role_target.clone()
            ),
            (
                "can-read".to_owned(),
                source.clone(),
                "@BE".to_owned(),
                other.clone()
            ),
            (
                "can-read".to_owned(),
                source.clone(),
                "@BE".to_owned(),
                other.clone()
            ),
        ]
    );
    assert_eq!(
        respond(&app, get_request(&target_read, Some(&service_token)))
            .await
            .0,
        StatusCode::OK
    );
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (code, summary) = respond(&app, get_request("/messages/recent", Some(&user))).await;
            assert_eq!(code, StatusCode::OK);
            assert_eq!(summary["product"], source);
            if summary["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["messageId"] == sent["messageId"])
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("successful send must eventually project");
    let blank = "/messages/recent?product=%20%09";
    for (bearer, expected_product) in [(&user, json!(source)), (&service_token, Value::Null)] {
        let (code, summary) = respond(&app, get_request(blank, Some(bearer))).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(summary["product"], expected_product);
        assert!(summary["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["messageId"] == sent["messageId"]));
    }
    let cursor = format!("/messages/read-cursor?role=%40DO&product={other}");
    assert_eq!(
        respond(&app, get_request(&cursor, Some(&service_token)))
            .await
            .0,
        StatusCode::OK
    );
    let inbox = format!("/messages/inbox?role=%40DO&product={other}");
    assert_eq!(
        respond(&app, get_request(&inbox, Some(&service_token)))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let notifications = app
        .clone()
        .oneshot(get_request(
            &format!("/notifications/stream?product={other}"),
            Some(&user),
        ))
        .await
        .unwrap();
    assert_eq!(notifications.status(), StatusCode::FORBIDDEN);
    assert!(notifications
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .is_empty());

    for action in ["read", "attachments"] {
        let invalid_path = |bearer: Option<&str>| {
            let mut request = Request::post(format!("/messages/not-a-uuid/{action}"))
                .header(header::CONTENT_TYPE, "application/json");
            if let Some(bearer) = bearer {
                request = request.header(header::AUTHORIZATION, format!("Bearer {bearer}"));
            }
            request.body(Body::from("{}")).unwrap()
        };
        assert_eq!(
            respond(&app, invalid_path(None)).await,
            (StatusCode::UNAUTHORIZED, Value::Null)
        );
        assert_eq!(
            respond(&app, invalid_path(Some(&user))).await,
            (StatusCode::NOT_FOUND, Value::Null)
        );
    }

    stop.send(()).unwrap();
    mock.await.unwrap().unwrap();
    let unreachable_token = Uuid::new_v4();
    let unavailable = respond(
        &app,
        send(&user, &source, "@BE", &role_target, unreachable_token),
    )
    .await;
    assert_eq!(unavailable.0, StatusCode::FORBIDDEN);
    assert_eq!(durable_subject(&command, unreachable_token).await, None);

    let unknown = format!("/unmatched/{token}");
    assert_eq!(
        respond(&app, get_request(&unknown, None)).await.0,
        StatusCode::NOT_FOUND
    );
    let metrics = scrape(&app).await;
    assert!(metrics
        .lines()
        .any(|line| is_http_count(line, "messages/send", "POST", "200") && line.ends_with(" 1")));
    assert!(metrics
        .lines()
        .any(|line| is_http_count(line, "messages/recent", "GET", "401")));
    assert!(metrics.lines().any(|line| is_http_count(
        line,
        "messages/{id}/attachments",
        "POST",
        "404"
    )));
    for boundary in ["0.1", "0.5"] {
        assert!(metrics.lines().any(|line| line
            .starts_with("http_server_request_duration_seconds_bucket{")
            && line.contains("http_route=\"messages/send\"")
            && line.contains(&format!("le=\"{boundary}\""))));
    }
    for sensitive in [
        source.as_str(),
        token.to_string().as_str(),
        "not-a-uuid",
        "verified transport fixture",
        MACHINE_TOKEN,
    ] {
        assert!(
            !metrics.contains(sensitive),
            "unexpected request data in exposition"
        );
    }
}

struct AllowFixture;

#[async_trait::async_trait]
impl AccessVerdictClient for AllowFixture {
    async fn can_read(&self, _: &str, _: &str, _: &str) -> AccessVerdict {
        panic!("a projection probe either matches the verified recipient or is denied locally")
    }

    async fn can_write(&self, _: &str, _: &str, _: &str) -> AccessVerdict {
        AccessVerdict {
            allowed: true,
            reason: String::new(),
            escalation_role: None,
        }
    }
}

#[tokio::test]
#[ignore = "requires a dedicated, disposable PostgreSQL database in DTF_TEST_POSTGRES and serial execution"]
async fn projection_probe_reads_only_the_requested_recipient_row_without_consuming_inbox() {
    let url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let pool = PgPool::connect(&url).await.unwrap();
    let host = build_budget_cqrs_host(
        pool.clone(),
        pool.clone(),
        BudgetCqrsOptions::default(),
        BudgetCqrsSecurity::required(KEY, Arc::new(AllowFixture)).unwrap(),
    )
    .await
    .unwrap();
    let app = host.router();
    let suffix = Uuid::new_v4().simple().to_string();
    let source = format!("Source{suffix}");
    let recipient = format!("Peer{suffix}");
    let target = format!("@DO@{recipient}");
    let author = jwt(&source, "@BE", "agent");
    let reader = jwt(&recipient, "@DO", "agent");
    let wrong_role = jwt(&recipient, "@TE", "agent");
    let wrong_product = jwt(&source, "@DO", "agent");
    let service = jwt(&recipient, "@DO", "service");
    let lookup = |id: &str| {
        format!("/messages/projection-check?product={recipient}&role=%40DO&messageId={id}")
    };
    let cursor = format!("/messages/read-cursor?role=%40DO&product={recipient}");
    let inbox = format!("/messages/inbox?role=%40DO&product={recipient}");

    // Only the delayed message hits the trigger. A newer message can commit its
    // projection while the older message is durably stored but not visible.
    sqlx::raw_sql(
        r#"
        CREATE FUNCTION "ReadModel".delay_probe_fixture() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            PERFORM pg_advisory_xact_lock(17486603);
            RETURN NEW;
        END;
        $$;
        CREATE TRIGGER delay_probe_fixture BEFORE INSERT ON "ReadModel"."inbox"
            FOR EACH ROW WHEN (NEW."Text" = 'projection-check fixture delayed')
            EXECUTE FUNCTION "ReadModel".delay_probe_fixture();
    "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(17486603)")
        .execute(&mut *gate)
        .await
        .unwrap();
    let delayed_token = Uuid::new_v4();
    let (status, sent) = respond(
        &app,
        send_with_text(
            &author,
            &source,
            "@BE",
            &target,
            delayed_token,
            "projection-check fixture delayed",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let delayed = sent["messageId"].as_str().unwrap();
    let version: i64 = sqlx::query_scalar(
        r#"SELECT ("Payload"->>'version')::bigint
        FROM "ReadModel"."integration_events" WHERE "Payload"->>'correlationId' = $1"#,
    )
    .bind(delayed_token.to_string())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(version > 0);

    let absent = respond(&app, get_request(&lookup(delayed), Some(&reader))).await;
    assert_eq!(absent, (StatusCode::OK, json!({"present": false})));
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (status, sent) = respond(
        &app,
        send_with_text(
            &author,
            &source,
            "@BE",
            &target,
            Uuid::new_v4(),
            "projection-check fixture newer",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let newer = sent["messageId"].as_str().unwrap();
    let visible_newer = wait_for_probe(&app, &lookup(newer), &reader).await;
    assert!(visible_newer["version"].as_i64().unwrap() > version);
    assert_eq!(
        respond(&app, get_request(&lookup(delayed), Some(&reader))).await,
        absent
    );
    assert!(respond(&app, get_request(&cursor, Some(&reader))).await.1["lastReadAt"].is_null());

    gate.rollback().await.unwrap();
    assert_eq!(
        wait_for_probe(&app, &lookup(delayed), &reader).await,
        json!({"present": true, "version": version})
    );
    assert_eq!(
        respond(
            &app,
            get_request(&lookup(Uuid::new_v4().to_string().as_str()), Some(&reader))
        )
        .await,
        absent
    );
    assert_eq!(
        respond(&app, get_request(&lookup("bad-guid"), Some(&reader)))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        respond(&app, get_request(&lookup(delayed), None)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let spoof = Request::get(lookup(delayed))
        .header("x-chat-role", "@DO")
        .header("x-chat-product", &recipient)
        .body(Body::empty())
        .unwrap();
    assert_eq!(respond(&app, spoof).await.0, StatusCode::UNAUTHORIZED);
    for denied in [&wrong_role, &wrong_product, &service] {
        let denied_present = respond(&app, get_request(&lookup(delayed), Some(denied))).await;
        let denied_absent = respond(
            &app,
            get_request(&lookup(Uuid::new_v4().to_string().as_str()), Some(denied)),
        )
        .await;
        assert_eq!(denied_present.0, StatusCode::FORBIDDEN);
        assert_eq!(denied_present, denied_absent);
    }
    let bypass = build_budget_cqrs_host(
        pool.clone(),
        pool.clone(),
        BudgetCqrsOptions::default(),
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    assert_eq!(
        respond(
            &bypass.router(),
            get_request(&lookup(delayed), Some(&reader))
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );

    let snapshot = || async {
        let marks: Vec<Option<i64>> = sqlx::query_scalar(
            r#"SELECT "ReadAt" FROM "ReadModel"."inbox"
            WHERE "Product" = $1 AND "Role" = '@DO' ORDER BY "Id""#,
        )
        .bind(&recipient)
        .fetch_all(&pool)
        .await
        .unwrap();
        let marker = respond(&app, get_request(&cursor, Some(&reader))).await.1;
        (marks, marker)
    };
    let before = snapshot().await;
    assert_eq!(before.0, [None, None]);
    for _ in 0..3 {
        let response = app
            .clone()
            .oneshot(get_request(&lookup(delayed), Some(&reader)))
            .await
            .unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(snapshot().await, before);
    let consumed = respond(&app, get_request(&inbox, Some(&reader))).await;
    assert_eq!(consumed.0, StatusCode::OK);
    let messages = consumed.1["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert!(messages
        .iter()
        .any(|message| message["messageId"] == delayed));
    let after_inbox = snapshot().await;
    assert!(!after_inbox.1["lastReadAt"].is_null());
    assert_eq!(
        respond(&app, get_request(&lookup(delayed), Some(&reader)))
            .await
            .1,
        json!({"present": true, "version": version})
    );
    assert_eq!(snapshot().await, after_inbox);
    sqlx::raw_sql(
        r#"DROP TRIGGER delay_probe_fixture ON "ReadModel"."inbox";
        DROP FUNCTION "ReadModel".delay_probe_fixture();"#,
    )
    .execute(&pool)
    .await
    .unwrap();
}

async fn wait_for_probe(app: &Router, path: &str, bearer: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (status, view) = respond(app, get_request(path, Some(bearer))).await;
            assert_eq!(status, StatusCode::OK);
            if view["present"] == true {
                break view;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("projected row did not become visible")
}

fn is_http_count(line: &str, route: &str, method: &str, status: &str) -> bool {
    line.starts_with("http_server_request_duration_seconds_count{")
        && line.contains(&format!("http_route=\"{route}\""))
        && line.contains(&format!("http_request_method=\"{method}\""))
        && line.contains(&format!("http_response_status_code=\"{status}\""))
}

async fn scrape(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(get_request("/metrics", None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[derive(Default)]
struct VerdictPeer {
    allowed: AtomicBool,
    calls: Mutex<Vec<(String, String, String, String)>>,
}

async fn verdict(
    State(peer): State<Arc<VerdictPeer>>,
    Path(operation): Path<String>,
    Query(arguments): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        != Some("Bearer local-fixture-service-token")
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    peer.calls.lock().unwrap().push((
        operation,
        arguments["product"].clone(),
        arguments["role"].clone(),
        arguments["target"].clone(),
    ));
    let allowed = peer.allowed.load(Ordering::SeqCst);
    Json(json!({"allowed": allowed, "reason": if allowed {""} else {"not granted"}, "escalationRole": "@LM"})).into_response()
}

async fn durable_subject(pool: &PgPool, token: Uuid) -> Option<String> {
    sqlx::query_scalar(
        r#"SELECT "SubjectName" FROM "Commands"."DomainEvents" WHERE "CorrelationToken" = $1"#,
    )
    .bind(token)
    .fetch_optional(pool)
    .await
    .unwrap()
}

fn jwt(product: &str, role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(&Header::new(Algorithm::HS256), &json!({"iss": "chat", "aud": "chat", "exp": (now + 1800), "product": product, "role": role, "kind": kind}), &EncodingKey::from_secret(KEY.as_bytes())).unwrap()
}

fn get_request(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

fn send(jwt: &str, product: &str, role: &str, to: &str, token: Uuid) -> Request<Body> {
    send_with_text(jwt, product, role, to, token, "verified transport fixture")
}

fn send_with_text(
    jwt: &str,
    product: &str,
    role: &str,
    to: &str,
    token: Uuid,
    text: &str,
) -> Request<Body> {
    Request::post("/messages/send")
        .header(header::AUTHORIZATION, format!("Bearer {jwt}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"correlationToken": token, "product": product, "role": role, "to": to, "text": text}).to_string()))
        .unwrap()
}

async fn respond(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    tokio::time::timeout(Duration::from_secs(12), async {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, body)
    })
    .await
    .expect("HTTP acceptance request timed out")
}

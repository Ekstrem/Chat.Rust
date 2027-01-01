use std::time::{Duration, SystemTime, UNIX_EPOCH};

use access_control_api::{build_postgres_app, AccessAuth};
use access_control_internal_contracts::agent_access_id;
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

const KEY: &str = "access-control-http-fixture-key-32-bytes";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("access_http_test_{}", Uuid::new_v4().simple());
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

async fn app() -> (Router, PgPool) {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let app = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AccessAuth::required(KEY).unwrap(),
    )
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
            "iss": "chat", "aud": "chat", "exp": now + 600,
            "product": product, "role": role, "kind": kind,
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

async fn post(app: &Router, uri: &str, token: &str, body: Value) -> (StatusCode, Value, String) {
    respond(app, request("POST", uri, Some(token), Some(body))).await
}

async fn wait_denied(app: &Router, token: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) = get(
                app,
                "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary",
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if body["allowed"] == false {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_manager(app: &Router, token: &str) {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) =
                get(app, "/access/rights?product=Chat&role=%40BE", Some(token)).await;
            assert_eq!(status, StatusCode::OK);
            if body["managers"]
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item == "@AR"))
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_read_denied(app: &Router, token: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) = get(
                app,
                "/access/can-read?product=Chat&role=%40BE&target=XDiary",
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if body["allowed"] == false {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_read_allowed(app: &Router, token: &str) {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) = get(
                app,
                "/access/can-read?product=Chat&role=%40BE&target=XDiary",
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if body["allowed"] == true {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_write_allowed(app: &Router, token: &str) {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) = get(
                app,
                "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary",
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if body["allowed"] == true {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_delegation(app: &Router, token: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body, _) = get(
                app,
                "/access/delegations?product=Chat&role=%40BE",
                Some(token),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            if let Some(first) = body.as_array().and_then(|items| items.first()) {
                return first.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn auth_grant_revoke_retry_metrics_and_throttle_work_over_real_postgres() {
    let (app, pool) = app().await;
    assert_eq!(get(&app, "/hc", None).await.0, StatusCode::OK);
    assert_eq!(get(&app, "/health", None).await.0, StatusCode::OK);
    let metrics = get(&app, "/metrics", None).await;
    assert_eq!(metrics.0, StatusCode::OK);
    let identity = metrics
        .2
        .lines()
        .find(|line| line.starts_with("access_control_service_info{"))
        .expect("missing access-control identity gauge");
    assert!(identity.contains(r#"service="access-control""#));
    assert!(identity.contains(r#"service_name="access-control""#));
    assert!(identity.ends_with(" 1"));
    assert!(!metrics.2.contains("Authorization"));
    assert_eq!(
        get(&app, "/access/rights?product=Chat&role=%40BE", None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(
            &app,
            "/access/rights?product=Chat&role=%40BE",
            Some(&jwt("Chat", "@TE", "agent"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/access/rights?product=Chat&role=%40BE",
            Some(&jwt("Other", "@svc", "service"))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let manager = jwt("Chat", "@LM", "agent");
    let token = Uuid::new_v4();
    let grant = json!({
        "correlationToken": token, "subjectProduct": "Chat", "subjectRole": "@BE",
        "target": "@TE@XDiary", "expiresAt": 9_000_000_000_000i64,
        "throttle": {"maxPerHour": 10, "maxPerWindow": 2, "windowMs": 60000, "escalationRole": "@LM"}
    });
    let granted = post(&app, "/access/write/grant", &manager, grant.clone()).await;
    assert_eq!(granted.0, StatusCode::OK);
    assert_eq!(granted.1["success"], true);
    let id = granted.1["accessId"].as_str().unwrap().to_owned();
    assert_eq!(
        post(&app, "/access/write/grant", &manager, grant).await.1["accessId"],
        id
    );
    let count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Commands"."DomainEvents" WHERE "Id" = $1"#)
            .bind(Uuid::parse_str(&id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    assert_eq!(post(&app, "/access/write/grant", &jwt("Chat", "@BE", "agent"), json!({
        "correlationToken": Uuid::new_v4(), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "@TE@XDiary", "expiresAt": 9_000_000_000_000i64
    })).await.0, StatusCode::FORBIDDEN);

    let reader = jwt("Chat", "@BE", "agent");
    wait_write_allowed(&app, &reader).await;
    let rights = get(
        &app,
        "/access/rights?product=Chat&role=%40BE",
        Some(&reader),
    )
    .await;
    assert_eq!(rights.0, StatusCode::OK);
    assert_eq!(rights.1["writeTargets"][0]["throttle"]["maxPerWindow"], 2);
    let service_reader = jwt("Chat", "@BE", "service");
    let service_rights = get(
        &app,
        "/access/rights?product=Chat&role=%40BE",
        Some(&service_reader),
    )
    .await;
    assert_eq!(service_rights.0, StatusCode::OK);
    assert_eq!(service_rights.1["product"], "Chat");
    let throttled = get(&app, "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary&currentWindowCount=2&now=2000", Some(&reader)).await;
    assert_eq!(throttled.1["allowed"], false);
    assert_eq!(throttled.1["escalationRole"], "@LM");
    assert_eq!(post(&app, "/access/write/revoke", &manager, json!({
        "correlationToken": Uuid::new_v4(), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "@TE@XDiary"
    })).await.0, StatusCode::OK);
    assert_eq!(
        wait_denied(&app, &reader).await["reason"],
        "право записи отозвано"
    );
    assert_eq!(
        post(
            &app,
            "/access/read/grant",
            &manager,
            json!({
                "correlationToken": Uuid::new_v4(),
                "subjectProduct": "Chat",
                "subjectRole": "@BE",
                "target": "XDiary",
                "expiresAt": 9_000_000_000_000i64
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_read_allowed(&app, &reader).await;
    assert_eq!(
        post(
            &app,
            "/access/read/revoke",
            &manager,
            json!({
                "correlationToken": Uuid::new_v4(),
                "subjectProduct": "Chat",
                "subjectRole": "@BE",
                "target": "XDiary"
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        wait_read_denied(&app, &reader).await["reason"],
        "право чтения отозвано"
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn delegation_manager_and_ac2_statuses_match_baseline() {
    let (app, pool) = app().await;
    let actor = jwt("Chat", "@AR", "agent");
    let denied = post(
        &app,
        "/access/delegations",
        &actor,
        json!({
            "correlationToken": Uuid::new_v4(), "delegate": "@BE@Chat", "topicKind": 1,
            "topicId": "A-1", "topicProduct": "XDiary", "expiresAt": 9_000_000_000_000i64
        }),
    )
    .await;
    assert_eq!(denied.0, StatusCode::BAD_REQUEST);
    assert!(denied.2.contains("AC2"));
    let count: i64 =
        sqlx::query_scalar(r#"SELECT COUNT(*) FROM "Commands"."DomainEvents" WHERE "Id" = $1"#)
            .bind(agent_access_id("Chat", "@BE"))
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);

    let delegated = post(
        &app,
        "/access/delegations",
        &actor,
        json!({
            "correlationToken": Uuid::new_v4(), "delegate": "@BE@Chat", "topicKind": 1,
            "topicId": "A-1", "topicProduct": "Chat", "expiresAt": 9_000_000_000_000i64
        }),
    )
    .await;
    assert_eq!(delegated.0, StatusCode::OK);
    assert_eq!(delegated.1["success"], true);
    let reader = jwt("Chat", "@BE", "agent");
    let listed = wait_delegation(&app, &reader).await;
    assert_eq!(listed["topicKind"], 1);
    assert_eq!(listed["delegate"], "@BE@Chat");
    assert_eq!(get(&app, "/access/can-write?product=Chat&role=%40BE&target=%40AR%40Chat&topicKind=1&topicId=A-1&topicProduct=Chat&now=2000", Some(&reader)).await.1["allowed"], true);
    assert_eq!(
        post(
            &app,
            "/access/delegations/revoke",
            &actor,
            json!({
                "correlationToken": Uuid::new_v4(), "delegate": "@BE@Chat", "topicKind": 1,
                "topicId": "A-1", "topicProduct": "Chat"
            })
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(
            &app,
            "/access/delegations/revoke",
            &actor,
            json!({
                "correlationToken": Uuid::new_v4(), "delegate": "@BE@Chat", "topicKind": 1,
                "topicId": "A-1", "topicProduct": "Chat"
            })
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let managers_body = json!({"correlationToken": Uuid::new_v4(), "subjectProduct": "Chat", "subjectRole": "@BE", "managers": ["@AR"]});
    assert_eq!(
        post(
            &app,
            "/access/managers",
            &jwt("Chat", "@LM", "agent"),
            managers_body.clone()
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(
            &app,
            "/access/managers",
            &jwt("Chat", "@EX", "agent"),
            managers_body
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_manager(&app, &reader).await;
    assert_eq!(post(&app, "/access/write/grant", &actor, json!({
        "correlationToken": Uuid::new_v4(), "subjectProduct": "Chat", "subjectRole": "@BE", "target": "@TE@XDiary", "expiresAt": 9_000_000_000_000i64
    })).await.0, StatusCode::OK);
    assert_eq!(
        get(&app, "/access/audit?product=Chat&role=%40BE", Some(&reader))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

async fn seed_verdict_row(pool: &PgPool, targets: Value, delegations: Value) {
    // Seed the migrated MV directly: commands reject already-expired grants.
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agent_access"
        ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
        VALUES ($1,'Chat','@BE',$2,$2,$3,'[]',$4)"#,
    )
    .bind(agent_access_id("Chat", "@BE"))
    .bind(targets)
    .bind(delegations)
    .bind(chrono::Utc::now().timestamp_millis())
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn http_verdict_clock_bounds_grants_and_delegations() {
    let (app, pool) = app().await;
    let reader = jwt("Chat", "@BE", "agent");
    let now = chrono::Utc::now().timestamp_millis();
    let expired = now - 60_000;
    let future = now + 3_600_000;
    let targets = json!([
        {"target":"Expired", "grantedAt":expired - 60_000, "expiresAt":expired},
        {"target":"Live", "grantedAt":now, "expiresAt":future}
    ]);
    let delegations = json!([{
        "delegator":"@AR@XDiary", "topicKind":1, "topicId":"A-1",
        "topicProduct":"XDiary", "expiresAt":expired
    }]);
    seed_verdict_row(&pool, targets, delegations).await;

    for operation in ["can-read", "can-write"] {
        let base = format!("/access/{operation}?product=Chat&role=%40BE&target=");
        for requested in [None, Some(0), Some(expired - 1), Some(-1)] {
            let suffix = requested.map(|n| format!("&now={n}")).unwrap_or_default();
            for (target, reason) in [
                ("Expired", "право истекло"),
                (
                    "%40AR%40XDiary&topicKind=1&topicId=A-1&topicProduct=XDiary",
                    "делегация истекла",
                ),
            ] {
                let uri = format!("{base}{target}{suffix}");
                let (status, body, _) = get(&app, &uri, Some(&reader)).await;
                assert_eq!(status, StatusCode::OK, "{uri}");
                assert_eq!(body["allowed"], false, "{uri}");
                assert_eq!(body["reason"], reason, "{uri}");
            }
        }
        for (requested, allowed) in [(future - 1, true), (future, false)] {
            let uri = format!("{base}Live&now={requested}");
            let (status, body, _) = get(&app, &uri, Some(&reader)).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
            assert_eq!(body["allowed"], allowed, "{uri}");
            if !allowed {
                assert_eq!(body["reason"], "право истекло", "{uri}");
            }
        }
    }
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn future_now_cannot_bypass_throttle_via_product_or_delegation() {
    let (app, pool) = app().await;
    let reader = jwt("Chat", "@BE", "agent");
    let now = chrono::Utc::now().timestamp_millis();
    let future = now + 3_600_000;
    let targets = json!([
        {"target":"XDiary", "grantedAt":now, "expiresAt":future + 1},
        {"target":"@TE@XDiary", "grantedAt":now, "expiresAt":future,
         "throttle":{"maxPerHour":1,"maxPerWindow":1,"windowMs":1000,"escalationRole":"@LM"}}
    ]);
    let delegations = json!([{
        "delegator":"@TE@XDiary", "topicKind":1, "topicId":"A-1",
        "topicProduct":"XDiary", "expiresAt":future + 1
    }]);
    seed_verdict_row(&pool, targets, delegations).await;

    // At `future` the exact grant expires, leaving a product write or topic read.
    for (operation, topic) in [
        ("can-write", ""),
        ("can-read", "&topicKind=1&topicId=A-1&topicProduct=XDiary"),
    ] {
        let uri = format!(
            "/access/{operation}?product=Chat&role=%40BE&target=%40TE%40XDiary{topic}&now={future}"
        );
        let control = get(&app, &uri, Some(&reader)).await;
        assert_eq!(control.0, StatusCode::OK, "{uri}");
        assert_eq!(control.1["allowed"], true, "{uri}");
        let uri = format!("{uri}&currentHourCount=1");
        let (status, body, _) = get(&app, &uri, Some(&reader)).await;
        assert_eq!(status, StatusCode::OK, "{uri}");
        assert_eq!(body["allowed"], false, "{uri}");
        assert_eq!(body["reason"], "превышен лимит цели (throttle)", "{uri}");
        assert_eq!(body["escalationRole"], "@LM", "{uri}");
    }
    pool.close().await;
}

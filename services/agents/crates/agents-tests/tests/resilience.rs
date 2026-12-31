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

#[path = "startup/consistency.rs"]
mod startup;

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
    product_jwt("Chat", role, kind)
}

fn product_jwt(product: &str, role: &str, kind: &str) -> String {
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
    if status == StatusCode::SERVICE_UNAVAILABLE && uri.starts_with("/agents/session-bindings?") {
        assert!(
            bytes.is_empty(),
            "an unavailable snapshot must have no body"
        );
    }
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

async fn bindings(app: &Router, service: &str) -> (StatusCode, Value) {
    request(
        app,
        "GET",
        "/agents/session-bindings?product=Chat",
        Some(service),
        None,
    )
    .await
}

async fn committed_rows(pool: &PgPool) -> Value {
    sqlx::query_scalar(r#"SELECT jsonb_build_array(
        (SELECT jsonb_agg(e ORDER BY "Id", "Version") FROM "Commands"."DomainEvents" e),
        (SELECT jsonb_agg(j ORDER BY "Sequence") FROM "ReadModel"."registry_events" j),
        (SELECT jsonb_agg(r ORDER BY "Product", "Role") FROM "ReadModel"."agent_session_reservations" r),
        (SELECT jsonb_agg(a ORDER BY "Id") FROM "ReadModel"."agents" a))"#)
        .fetch_one(pool).await.unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn restart_restores_transferred_session_before_first_snapshot_without_new_events() {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    for (role, session) in [("@A", "s1"), ("@A", "s2"), ("@B", "s1")] {
        let body = register_body(Uuid::new_v4(), role, session);
        assert_eq!(
            post(&app, "/agents/register", None, body).await.0,
            StatusCode::OK
        );
        wait_session(&app, &service, role, Some(session)).await;
        if (role, session) == ("@A", "s1") {
            sqlx::query(r#"CREATE TABLE fixture_before AS TABLE "ReadModel"."agents""#)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
    let saved = committed_rows(&pool).await;
    assert_eq!(saved[0].as_array().unwrap().len(), 3);
    assert_eq!(saved[1].as_array().unwrap().len(), 3);
    let expected = bindings(&app, &service).await;
    assert_eq!(expected.0, StatusCode::OK);
    assert_eq!(expected.1.as_array().unwrap().len(), 2);
    assert_eq!(expected.1[0]["role"], "@A");
    assert_eq!(expected.1[0]["sessionId"], "s2");
    assert_eq!(expected.1[1]["role"], "@B");
    assert_eq!(expected.1[1]["sessionId"], "s1");
    drop(app);

    // Only the projection in this disposable database missed the two final commits.
    sqlx::raw_sql(r#"DELETE FROM "ReadModel"."agents" WHERE "Role" = '@B';
        UPDATE "ReadModel"."agents" a SET ("SessionId", "RegisteredAt", "Version") =
            (b."SessionId", b."RegisteredAt", b."Version") FROM fixture_before b WHERE a."Id" = b."Id";
        DROP TABLE fixture_before;"#).execute(&pool).await.unwrap();
    let restarted = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AgentsAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(bindings(&restarted, &service).await, expected);
    assert_eq!(committed_rows(&pool).await, saved);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn restart_refuses_reservation_drift_or_registry_gap_without_partial_repair() {
    for fault in [
        r#"UPDATE "ReadModel"."agent_session_reservations" SET "SessionId" = 'wrong'"#,
        r#"DELETE FROM "ReadModel"."registry_events""#,
    ] {
        let (_, pool, app) = fixture().await;
        let body = register_body(Uuid::new_v4(), "@A", "s1");
        assert_eq!(
            post(&app, "/agents/register", None, body).await.0,
            StatusCode::OK
        );
        wait_session(&app, &jwt("@service", "service"), "@A", Some("s1")).await;
        drop(app);
        assert_eq!(
            sqlx::query(fault)
                .execute(&pool)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        sqlx::query(r#"DELETE FROM "ReadModel"."agents" WHERE "Role" = '@A'"#)
            .execute(&pool)
            .await
            .unwrap();
        let before = committed_rows(&pool).await;
        assert!(build_postgres_app(
            pool.clone(),
            pool.clone(),
            AgentsAuth::required(KEY).unwrap()
        )
        .await
        .is_err());
        assert_eq!(committed_rows(&pool).await, before);
    }
}

async fn block_projection(pool: &PgPool) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
        .bind(i32::from_be_bytes(*b"AGNT"))
        .bind(agent_id("Chat", "@A"))
        .execute(&mut *lock)
        .await
        .unwrap();
    lock
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn bindings_fail_closed_while_rebind_or_deregister_projection_is_blocked() {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let initial = register_body(Uuid::new_v4(), "@A", "session-old");
    assert_eq!(
        post(&app, "/agents/register", None, initial).await.0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@A", Some("session-old")).await;
    for session in [Some("session-new"), None] {
        let lock = block_projection(&pool).await;
        let token = Uuid::new_v4();
        let (path, body) = match session {
            Some(id) => ("/agents/register", register_body(token, "@A", id)),
            None => (
                "/agents/deregister",
                json!({"correlationToken":token,"product":"Chat","role":"@A"}),
            ),
        };
        let response = tokio::time::timeout(Duration::from_secs(5), async {
            assert_eq!(post(&app, path, None, body).await.0, StatusCode::OK);
            bindings(&app, &service).await
        })
        .await
        .expect("snapshot must not wait indefinitely for projection");
        assert_eq!(response.0, StatusCode::SERVICE_UNAVAILABLE);
        assert!(!response.1.to_string().contains("session-old"));
        assert!(!response.1.to_string().contains("session-new"));
        lock.rollback().await.unwrap();
        wait_session(&app, &service, "@A", session).await;
        let (status, rows) = bindings(&app, &service).await;
        assert_eq!(status, StatusCode::OK);
        match session {
            Some(id) => assert_eq!(rows[0]["sessionId"], id),
            None => assert_eq!(rows, json!([])),
        }
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn partial_deregistration_blocks_only_its_product_even_after_old_token_retries() {
    let service = jwt("@service", "service");
    let other = product_jwt("XDiary", "@service", "service");
    let reject = "RAISE EXCEPTION 'fixture failure'";
    for (operation, table, action, first_status, notifications) in [
        ("INSERT", "registry_events", reject, StatusCode::OK, 1),
        (
            "DELETE",
            "agent_session_reservations",
            reject,
            StatusCode::INTERNAL_SERVER_ERROR,
            2,
        ),
        (
            "DELETE",
            "agent_session_reservations",
            "RETURN NULL",
            StatusCode::INTERNAL_SERVER_ERROR,
            2,
        ),
    ] {
        let (_, pool, app) = fixture().await;
        let register = register_body(Uuid::new_v4(), "@A", "old-session");
        let release = json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@A"});
        assert_eq!(
            post(&app, "/agents/register", None, register.clone())
                .await
                .0,
            StatusCode::OK
        );
        wait_session(&app, &service, "@A", Some("old-session")).await;
        let before = committed_rows(&pool).await;
        let lock = block_projection(&pool).await;
        sqlx::raw_sql(&format!(
            r#"
            CREATE FUNCTION refuse_release() RETURNS trigger LANGUAGE plpgsql AS $$
            BEGIN {action}; END; $$;
            CREATE TRIGGER refuse_release BEFORE {operation} ON "ReadModel"."{table}"
                FOR EACH ROW EXECUTE FUNCTION refuse_release();"#
        ))
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            post(&app, "/agents/deregister", None, release.clone())
                .await
                .0,
            first_status
        );
        let gap = committed_rows(&pool).await;
        assert_eq!(gap[0].as_array().unwrap().len(), 2);
        assert_eq!(gap[1].as_array().unwrap().len(), notifications);
        assert_eq!(gap[2], before[2]); // Both sources still agree on the former owner.
        assert_eq!(gap[3], before[3]);
        assert_eq!(
            bindings(&app, &service).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        sqlx::query(&format!(
            r#"DROP TRIGGER refuse_release ON "ReadModel"."{table}""#
        ))
        .execute(&pool)
        .await
        .unwrap();

        // Even a replay of the earlier *registration* cannot certify the old binding.
        for (path, body) in [
            ("/agents/deregister", release),
            ("/agents/register", register),
        ] {
            assert_eq!(post(&app, path, None, body).await.0, StatusCode::OK);
            assert_eq!(
                bindings(&app, &service).await.0,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        assert_eq!(
            request(
                &app,
                "GET",
                "/agents/session-bindings?product=XDiary",
                Some(&other),
                None
            )
            .await,
            (StatusCode::OK, json!([]))
        );
        let fresh = register_body(Uuid::new_v4(), "@B", "new-session");
        assert_eq!(
            post(&app, "/agents/register", None, fresh).await.0,
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(committed_rows(&pool).await, gap);
        lock.rollback().await.unwrap();
        if operation == "DELETE" {
            wait_session(&app, &service, "@A", None).await;
        }
        assert_eq!(
            bindings(&app, &service).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        drop(app);
        assert!(
            build_postgres_app(pool.clone(), pool, AgentsAuth::required(KEY).unwrap())
                .await
                .is_err()
        );
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cancelled_request_keeps_release_fenced_until_publication_finishes() {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let register = register_body(Uuid::new_v4(), "@A", "old-session");
    assert_eq!(
        post(&app, "/agents/register", None, register).await.0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@A", Some("old-session")).await;

    // Let the ES commit, but keep the publisher waiting before the INSERT.
    let mut lock = pool.begin().await.unwrap();
    sqlx::query(r#"LOCK TABLE "ReadModel"."registry_events" IN SHARE MODE"#)
        .execute(&mut *lock)
        .await
        .unwrap();
    let release = json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@A"});
    let client = app.clone();
    let body = release.clone();
    let caller = tokio::spawn(async move { post(&client, "/agents/deregister", None, body).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while scalar(&pool, r#"SELECT COUNT(*) FROM "Commands"."DomainEvents""#).await != 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    assert_eq!(
        bindings(&app, &service).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    lock.rollback().await.unwrap();

    wait_session(&app, &service, "@A", None).await;
    assert_eq!(bindings(&app, &service).await, (StatusCode::OK, json!([])));
    let saved = committed_rows(&pool).await;
    assert_eq!(saved[1].as_array().unwrap().len(), 2);
    assert!(saved[2].is_null());
    assert_eq!(
        post(&app, "/agents/deregister", None, release).await.0,
        StatusCode::OK
    );
    assert_eq!(committed_rows(&pool).await, saved);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn rejected_event_before_commit_preserves_the_owner_and_allows_retry() {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let register = register_body(Uuid::new_v4(), "@A", "old-session");
    assert_eq!(
        post(&app, "/agents/register", None, register).await.0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@A", Some("old-session")).await;
    let snapshot = bindings(&app, &service).await;
    assert_eq!(snapshot.0, StatusCode::OK);
    assert_eq!(snapshot.1[0]["sessionId"], "old-session");
    let saved = committed_rows(&pool).await;
    sqlx::query(r#"ALTER TABLE "Commands"."DomainEvents" ADD CONSTRAINT refuse_append CHECK (false) NOT VALID"#)
        .execute(&pool).await.unwrap();
    let release = json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@A"});
    assert_eq!(
        post(&app, "/agents/deregister", None, release.clone())
            .await
            .0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert_eq!(committed_rows(&pool).await, saved);
    assert_eq!(bindings(&app, &service).await, snapshot);
    sqlx::query(r#"ALTER TABLE "Commands"."DomainEvents" DROP CONSTRAINT refuse_append"#)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        post(&app, "/agents/deregister", None, release).await.0,
        StatusCode::OK
    );
    wait_session(&app, &service, "@A", None).await;
    assert_eq!(bindings(&app, &service).await, (StatusCode::OK, json!([])));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn commands_before_first_projection_keep_registry_and_reused_session_version() {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let lock = block_projection(&pool).await;
    for session in ["s1", "s2"] {
        let body = register_body(Uuid::new_v4(), "@A", session);
        assert_eq!(
            post(&app, "/agents/register", None, body).await.0,
            StatusCode::OK
        );
        assert_eq!(
            bindings(&app, &service).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    let body = json!({"correlationToken":Uuid::new_v4(),"product":"Chat","role":"@A"});
    assert_eq!(
        post(&app, "/agents/deregister", None, body).await.0,
        StatusCode::OK
    );
    let rows = committed_rows(&pool).await;
    assert_eq!(rows[0].as_array().unwrap().len(), 3);
    assert_eq!(rows[1].as_array().unwrap().len(), 3);
    assert!(rows[2].is_null() && rows[3].is_null());
    lock.rollback().await.unwrap();
    let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
    tokio::time::timeout(Duration::from_secs(5), async {
        while !store
            .read_store()
            .by_subject("Chat", "@A")
            .await
            .unwrap()
            .is_some_and(|row| row.state == "Unbound")
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    drop(app);
    let app = build_postgres_app(
        pool.clone(),
        pool.clone(),
        AgentsAuth::required(KEY).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(bindings(&app, &service).await, (StatusCode::OK, json!([])));

    let body = register_body(Uuid::new_v4(), "@A", "s1");
    assert_eq!(
        post(&app, "/agents/register", None, body).await.0,
        StatusCode::OK
    );
    let (status, before) = bindings(&app, &service).await;
    assert_eq!(status, StatusCode::OK);
    let lock = block_projection(&pool).await;
    for session in ["s2", "s1"] {
        let body = register_body(Uuid::new_v4(), "@A", session);
        assert_eq!(
            post(&app, "/agents/register", None, body).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(
        bindings(&app, &service).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    lock.rollback().await.unwrap();
    let (status, after) = bindings(&app, &service).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after[0]["sessionId"], "s1");
    assert_ne!(after[0]["registeredAt"], before[0]["registeredAt"]);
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
        bindings(&app, &jwt("@service", "service")).await.0,
        StatusCode::SERVICE_UNAVAILABLE,
        "rebuilding a matching projection cannot replace the missing notification"
    );
    assert_eq!(
        scalar(
            &pool,
            r#"SELECT COUNT(*) FROM "ReadModel"."registry_events""#
        )
        .await,
        0
    );
}

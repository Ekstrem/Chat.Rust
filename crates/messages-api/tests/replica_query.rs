//! Component acceptance of the split CQRS composition on physical PostgreSQL.

use std::time::Duration;

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::{
    build_cqrs_command_host, build_replica_query_host, BudgetCqrsOptions, BudgetCqrsSecurity,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::time::{sleep, timeout};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
#[ignore = "requires three disposable PostgreSQL nodes: use tools/with_cqrs_postgres.py"]
async fn query_reads_hot_standby_and_lags_when_wal_replay_is_paused() {
    assert_eq!(
        std::env::var("CHAT_CQRS_REPLICA_FIXTURE").as_deref(),
        Ok("true"),
        "use the fixture launcher; this test pauses WAL replay"
    );
    let command = pool("CHAT_POSTGRES_URL").await;
    let primary = pool("CHAT_READ_POSTGRES_URL").await;
    let standby = pool("CHAT_QUERY_POSTGRES_URL").await;
    let same = build_cqrs_command_host(
        command.clone(),
        command.clone(),
        BudgetCqrsSecurity::bypass(),
    )
    .await;
    assert!(
        matches!(same, Err(error) if error.to_string().contains("separate Command and Read databases"))
    );
    let writer = build_cqrs_command_host(
        command.clone(),
        primary.clone(),
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    let wrong = build_replica_query_host(
        primary.clone(),
        BudgetCqrsOptions::default(),
        BudgetCqrsSecurity::bypass(),
    )
    .await;
    assert!(matches!(wrong, Err(error) if error.to_string().contains("not a writable primary")));

    timeout(Duration::from_secs(10), async {
        loop {
            let ready: bool = sqlx::query_scalar(
                r#"SELECT to_regclass('"ReadModel"."integration_events"') IS NOT NULL"#,
            )
            .fetch_one(&standby)
            .await
            .unwrap();
            if ready {
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Read Store migration should replicate");
    let reader = build_replica_query_host(
        standby.clone(),
        BudgetCqrsOptions::default(),
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    let read = reader.router();
    assert_eq!(
        get(&writer.router(), "/messages/recent").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(get(&read, "/health").await.status(), StatusCode::OK);
    assert_eq!(
        get(&read, "/messages/inbox?role=%40DO&product=ReplicaIT")
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        read.clone()
            .oneshot(send(Uuid::new_v4()))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let async_stream: bool = sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_stat_replication WHERE state = 'streaming' AND sync_state = 'async')").fetch_one(&primary).await.unwrap();
    assert!(async_stream);
    for (pool, expected) in [
        (&command, (true, false)),
        (&primary, (false, true)),
        (&standby, (false, true)),
    ] {
        let actual: (bool, bool) = sqlx::query_as(r#"SELECT to_regclass('"Commands"."DomainEvents"') IS NOT NULL, to_regclass('"ReadModel"."messages"') IS NOT NULL"#).fetch_one(pool).await.unwrap();
        assert_eq!(actual, expected);
    }

    sqlx::query("SELECT pg_wal_replay_pause()")
        .execute(&standby)
        .await
        .unwrap();
    let token = Uuid::new_v4();
    let write = writer.router();
    let during_pause = timeout(Duration::from_secs(10), async {
        loop {
            let state: String = sqlx::query_scalar("SELECT pg_get_wal_replay_pause_state()")
                .fetch_one(&standby)
                .await?;
            if state == "paused" {
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
        let sent = write
            .clone()
            .oneshot(send(token))
            .await
            .expect("router is infallible");
        let status = sent.status();
        let reply = body(sent).await;
        let Some(id) = reply["messageId"]
            .as_str()
            .and_then(|value| Uuid::parse_str(value).ok())
        else {
            return Ok::<_, sqlx::Error>((status, None));
        };
        loop {
            let projected: bool = sqlx::query_scalar(
                r#"SELECT EXISTS (SELECT FROM "ReadModel"."messages" WHERE "Id" = $1)"#,
            )
            .bind(id)
            .fetch_one(&primary)
            .await?;
            if projected {
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
        let stale = recent(&read).await;
        Ok((status, Some((id, stale))))
    })
    .await;
    // Always release the paused standby before asserting the outcome of the timed block.
    sqlx::query("SELECT pg_wal_replay_resume()")
        .execute(&standby)
        .await
        .unwrap();
    let (status, observed) = during_pause
        .expect("command and projection did not wait for WAL replay")
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    let (id, stale) = observed.unwrap();
    assert_eq!(stale["messages"], json!([]));
    timeout(Duration::from_secs(10), async {
        loop {
            let page = recent(&read).await;
            if page["messages"][0]["messageId"] == id.to_string() {
                break;
            }
            sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("Query did not observe the WAL replay");
    let row: (Uuid, String) = sqlx::query_as(r#"SELECT "Id", pg_typeof("ChangedValueObjectsJson")::text FROM "Commands"."DomainEvents" WHERE "CorrelationToken" = $1"#)
        .bind(token).fetch_one(&command).await.unwrap();
    assert_eq!(row, (id, "jsonb".to_owned()));
}

async fn pool(var: &str) -> PgPool {
    PgPool::connect(&std::env::var(var).expect("run with own isolated PostgreSQL fixture"))
        .await
        .unwrap()
}

fn send(token: Uuid) -> Request<Body> {
    Request::post("/messages/send").header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"correlationToken": token, "product": "ReplicaIT", "role": "@BE", "to": "@DO", "text": "Visible after WAL replay"}).to_string()))
        .unwrap()
}

async fn get(app: &Router, path: &str) -> axum::response::Response {
    app.clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn recent(app: &Router) -> Value {
    let response = get(app, "/messages/recent?limit=5&product=ReplicaIT").await;
    assert_eq!(response.status(), StatusCode::OK);
    body(response).await
}

async fn body(response: axum::response::Response) -> Value {
    let data = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&data).unwrap()
}

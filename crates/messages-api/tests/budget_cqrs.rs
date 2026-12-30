use std::{sync::Arc, time::Duration};

use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::{build_budget_cqrs_host, BudgetCqrsOptions, BudgetCqrsSecurity};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::{
    sync::Barrier,
    task::JoinSet,
    time::{sleep, timeout},
};
use tower::ServiceExt;
use uuid::Uuid;

#[derive(Clone, Default)]
struct LogBuffer {
    bytes: Arc<std::sync::Mutex<Vec<u8>>>,
}
impl std::io::Write for LogBuffer {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.bytes.lock().unwrap().extend_from_slice(buffer);
        Ok(buffer.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for LogBuffer {
    type Writer = LogBuffer;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

const SEND_TIMEOUT: Duration = Duration::from_secs(8);
const EVENT_TYPE: &str = "chat.message-addressed.v1";

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn budget_cqrs_acknowledges_after_journal_before_projection_and_replays() {
    let (command, read, separate_databases) = budget_test_pools().await;
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions {
            notification_heartbeat: Duration::ZERO,
            ..BudgetCqrsOptions::default()
        },
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    if separate_databases {
        let command_tables = store_tables(&command).await;
        let read_tables = store_tables(&read).await;
        assert_eq!(command_tables, (true, false, false));
        assert_eq!(read_tables, (false, true, true));
    }
    let app = host.router();
    let product = format!("BcqrsIT{}", Uuid::new_v4().simple());

    for cursor in [Uuid::new_v4().to_string(), "malformed".to_owned()] {
        let response = subscribe(&app, &product, Some(&cursor)).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            format!("Last-Event-ID не найден в durable integration log: {cursor}").into_bytes()
        );
    }
    let mut live = subscribe(&app, &product, None).await;
    assert_eq!(live.status(), StatusCode::OK);
    assert_eq!(
        live.headers()[header::CONTENT_TYPE],
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(live.headers()[header::CACHE_CONTROL], "no-cache, no-store");

    // Hold realistic database barriers, not test-only production infrastructure.
    let mut journal_barrier = read.begin().await.unwrap();
    sqlx::query(r#"LOCK TABLE "ReadModel"."integration_events" IN SHARE MODE"#)
        .execute(&mut *journal_barrier)
        .await
        .unwrap();
    let mut projection_barrier = read.begin().await.unwrap();
    sqlx::query(r#"LOCK TABLE "ReadModel"."messages" IN SHARE MODE"#)
        .execute(&mut *projection_barrier)
        .await
        .unwrap();

    let token = Uuid::new_v4();
    let request = message(&product, token, "durable benchmark sample", "@DO@Peer");
    let sender = app.clone();
    let mut sending = tokio::spawn(async move { call(&sender, request).await });
    timeout(SEND_TIMEOUT, async {
        loop {
            let durable: bool = sqlx::query_scalar(r#"SELECT EXISTS(SELECT 1 FROM "Commands"."DomainEvents" WHERE "CorrelationToken" = $1)"#)
                .bind(token).fetch_one(&command).await.unwrap();
            if durable { break; }
            sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("domain event must commit while notification log is blocked");
    assert!(
        !sending.is_finished(),
        "no HTTP success before the journal append"
    );
    journal_barrier.commit().await.unwrap();
    let (status, sent) = timeout(SEND_TIMEOUT, &mut sending)
        .await
        .expect("Budget CQRS HTTP response must not wait for Read Store projection")
        .unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent["success"], true);
    assert_eq!(
        journal_count(&read, &product).await,
        1,
        "journal must be committed at HTTP 200"
    );

    assert_eq!(
        sse_scrape(&app).await,
        0,
        "a committed journal row is not a delivered event"
    );
    let first = frame(live.body_mut()).await;
    assert_eq!(sse_scrape(&app).await, 1);
    assert_eq!(first["messageId"], sent["messageId"]);
    assert_eq!(first["correlationId"], token.to_string());
    assert_eq!(first["from"], "@BE");
    assert_eq!(first["product"], product);
    assert_eq!(first["to"], "@DO@Peer");
    assert_eq!(first["occurredAt"], first["version"]);
    assert!(first.get("text").is_none());

    let (_, recent) = call(
        &app,
        Request::get(format!("/messages/recent?limit=5&product={product}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(recent["messages"], json!([]));
    projection_barrier.commit().await.unwrap();
    timeout(SEND_TIMEOUT, async {
        loop {
            let (_, recent) = call(
                &app,
                Request::get(format!("/messages/recent?limit=5&product={product}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            if recent["messages"][0]["messageId"] == sent["messageId"] {
                break;
            }
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("projection must be visible after barrier release");

    let (status, retried) = call(
        &app,
        message(&product, token, "durable benchmark sample", "@DO@Peer"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retried["messageId"], sent["messageId"]);
    assert_eq!(journal_count(&read, &product).await, 1);

    let decoy = format!("{product}Other");
    assert_eq!(
        call(
            &app,
            message(&decoy, Uuid::new_v4(), "another sender product", "@DO@Peer")
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, next) = call(
        &app,
        message(&product, Uuid::new_v4(), "second message", "@DO@Peer"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second = frame(live.body_mut()).await;
    assert_eq!(second["messageId"], next["messageId"]);
    drop(live);

    let first_cursor = first["eventId"].as_str().unwrap();
    let mut resumed = subscribe(&app, &product, Some(first_cursor)).await;
    assert_eq!(resumed.status(), StatusCode::OK);
    assert_eq!(frame(resumed.body_mut()).await, second);
    assert_eq!(
        sse_scrape(&app).await,
        3,
        "replayed frames count as delivered"
    );
    drop(resumed);

    // Reproduce a crash between domain commit and journal commit and repair it
    // from the existing Event Store. Repeating repair must not duplicate it.
    let missing_id = Uuid::parse_str(second["eventId"].as_str().unwrap()).unwrap();
    let expected_payload: String = sqlx::query_scalar(
        r#"SELECT "Payload"::text FROM "ReadModel"."integration_events" WHERE "Id" = $1"#,
    )
    .bind(missing_id)
    .fetch_one(&read)
    .await
    .unwrap();
    let deleted = sqlx::query(r#"DELETE FROM "ReadModel"."integration_events" WHERE "Id" = $1"#)
        .bind(missing_id)
        .execute(&read)
        .await
        .unwrap();
    assert_eq!(deleted.rows_affected(), 1);
    assert_eq!(journal_count(&read, &product).await, 1);
    host.repair_notification_log().await.unwrap();
    host.repair_notification_log().await.unwrap();
    assert_eq!(journal_count(&read, &product).await, 2);
    let restored_payload: String = sqlx::query_scalar(
        r#"SELECT "Payload"::text FROM "ReadModel"."integration_events" WHERE "Id" = $1"#,
    )
    .bind(missing_id)
    .fetch_one(&read)
    .await
    .unwrap();
    assert_eq!(restored_payload, expected_payload);
    let mut recovered = subscribe(&app, &product, Some(first_cursor)).await;
    assert_eq!(frame(recovered.body_mut()).await, second);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES and serial execution"]
async fn budget_cqrs_recovers_journal_gap_after_acknowledging_the_committed_token() {
    let (command, read, _) = budget_test_pools().await;
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions {
            notification_heartbeat: Duration::ZERO,
            ..Default::default()
        },
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    let app = host.router();
    let product = format!("JournalGapIT{}", Uuid::new_v4().simple());

    let mut live = subscribe(&app, &product, None).await;
    assert_eq!(live.status(), StatusCode::OK);
    let anchor = message(
        &product,
        Uuid::new_v4(),
        "before journal interruption",
        "@DO",
    );
    assert_eq!(call(&app, anchor).await.0, StatusCode::OK);
    let anchor_pointer = frame(live.body_mut()).await;

    // Force the actual PostgreSQL journal append to fail, not the domain write.
    // Existing journal rows and replay cursor are left intact.
    sqlx::query(r#"ALTER TABLE "ReadModel"."integration_events" ADD CONSTRAINT "mrd_fixture_reject_append" CHECK (false) NOT VALID"#)
        .execute(&read).await.unwrap();
    let token = Uuid::new_v4();
    let (status, body) = call(
        &app,
        message(&product, token, "committed before journal failure", "@DO"),
    )
    .await;
    let (retry_status, retry) = call(
        &app,
        message(&product, token, "committed before journal failure", "@DO"),
    )
    .await;
    let rows = committed_ids(&command, token).await;
    let incomplete_count = journal_count(&read, &product).await;
    sqlx::query(r#"ALTER TABLE "ReadModel"."integration_events" DROP CONSTRAINT "mrd_fixture_reject_append""#)
        .execute(&read).await.unwrap();

    assert_eq!(
        status,
        StatusCode::OK,
        "domain-commit recovery acknowledges the persisted token as .NET does"
    );
    assert_eq!(body["success"], true);
    assert_eq!(rows.len(), 1);
    assert_eq!(body["messageId"], rows[0].to_string());
    assert_eq!(retry_status, StatusCode::OK);
    assert_eq!(retry, body);
    assert_eq!(
        incomplete_count, 1,
        "only the anchor is journaled before recovery"
    );

    host.repair_notification_log().await.unwrap();
    host.repair_notification_log().await.unwrap();
    let mut replay = subscribe(&app, &product, anchor_pointer["eventId"].as_str()).await;
    assert_eq!(replay.status(), StatusCode::OK);
    let restored = frame(replay.body_mut()).await;
    assert_eq!(restored["messageId"], body["messageId"]);
    assert_eq!(restored["correlationId"], token.to_string());
    assert_eq!(frame(live.body_mut()).await, restored);
    assert_eq!(journal_count(&read, &product).await, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES and serial execution"]
async fn budget_cqrs_concurrent_retries_commit_one_event_and_one_pointer() {
    const REQUESTS: usize = 8;
    let (command, read, _) = budget_test_pools().await;
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions {
            notification_heartbeat: Duration::ZERO,
            ..Default::default()
        },
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    let app = host.router();
    let product = format!("ConcurrentIT{}", Uuid::new_v4().simple());
    let token = Uuid::new_v4();
    let mut live = subscribe(&app, &product, None).await;
    assert_eq!(live.status(), StatusCode::OK);

    let start = Arc::new(Barrier::new(REQUESTS));
    let mut tasks = JoinSet::new();
    for _ in 0..REQUESTS {
        let app = app.clone();
        let start = start.clone();
        let request = message(&product, token, "concurrent repeat of one command", "@DO");
        tasks.spawn(async move {
            start.wait().await;
            call(&app, request).await
        });
    }
    let mut responses = Vec::new();
    timeout(SEND_TIMEOUT, async {
        while let Some(response) = tasks.join_next().await {
            responses.push(response.unwrap());
        }
    })
    .await
    .expect("all concurrent replies must complete");
    assert_eq!(responses.len(), REQUESTS);
    let ids = committed_ids(&command, token).await;
    assert_eq!(ids.len(), 1);
    let id = ids[0].to_string();
    for (status, reply) in responses {
        assert_eq!(status, StatusCode::OK);
        assert_eq!(reply["success"], true);
        assert_eq!(reply["messageId"], id);
    }
    assert_eq!(journal_count(&read, &product).await, 1);
    let pointer = frame(live.body_mut()).await;
    assert_eq!(pointer["messageId"], id);
    assert_eq!(pointer["correlationId"], token.to_string());
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES and serial execution"]
async fn budget_cqrs_event_store_failure_preserves_correlation_without_acknowledging() {
    let (command, read, _) = budget_test_pools().await;
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions::default(),
        BudgetCqrsSecurity::bypass(),
    )
    .await
    .unwrap();
    let app = host.router();
    let product = format!("EventStoreFailureIT{}", Uuid::new_v4().simple());
    let token = Uuid::new_v4();
    let write = || {
        message(
            &product,
            token,
            "command commit rejected by PostgreSQL",
            "@DO",
        )
    };

    sqlx::query(r#"ALTER TABLE "Commands"."DomainEvents" ADD CONSTRAINT "mrd_fixture_reject_append" CHECK (false) NOT VALID"#)
        .execute(&command).await.unwrap();
    let log_buffer = LogBuffer::default();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(log_buffer.clone())
        .finish();
    let _log_guard = tracing::subscriber::set_default(subscriber);
    let response = timeout(SEND_TIMEOUT, app.clone().oneshot(write()))
        .await
        .unwrap()
        .unwrap();
    let before_domain = committed_ids(&command, token).await;
    let before_journal = journal_count(&read, &product).await;
    sqlx::query(
        r#"ALTER TABLE "Commands"."DomainEvents" DROP CONSTRAINT "mrd_fixture_reject_append""#,
    )
    .execute(&command)
    .await
    .unwrap();

    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(response.headers()["x-correlation-id"], token.to_string());
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"reasons": ["внутренняя ошибка сервиса"]})
    );
    assert!(before_domain.is_empty());
    assert_eq!(before_journal, 0);
    let log = String::from_utf8(log_buffer.bytes.lock().unwrap().clone()).unwrap();
    assert!(log.contains(&token.to_string()));
    assert!(log.contains("Messages command failed"));

    let (status, retry) = call(&app, write()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retry["success"], true);
    let ids = committed_ids(&command, token).await;
    assert_eq!(ids.len(), 1);
    assert_eq!(retry["messageId"], ids[0].to_string());
    assert_eq!(journal_count(&read, &product).await, 1);
}

async fn committed_ids(command: &PgPool, token: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar(
        r#"SELECT "Id" FROM "Commands"."DomainEvents" WHERE "CorrelationToken" = $1"#,
    )
    .bind(token)
    .fetch_all(command)
    .await
    .unwrap()
}

async fn budget_test_pools() -> (PgPool, PgPool, bool) {
    let command_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES to a disposable database for this suite");
    let read_url = match std::env::var("DTF_TEST_POSTGRES_READ") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(error) => panic!("invalid DTF_TEST_POSTGRES_READ: {error}"),
    };
    let (command, read) = tokio::try_join!(
        PgPool::connect(&command_url),
        PgPool::connect(read_url.as_deref().unwrap_or(&command_url)),
    )
    .unwrap();
    (command, read, read_url.is_some())
}

async fn store_tables(pool: &PgPool) -> (bool, bool, bool) {
    sqlx::query_as(
        r#"SELECT to_regclass('"Commands"."DomainEvents"') IS NOT NULL,
        to_regclass('"ReadModel"."messages"') IS NOT NULL,
        to_regclass('"ReadModel"."integration_events"') IS NOT NULL"#,
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn journal_count(pool: &PgPool, product: &str) -> i64 {
    sqlx::query_scalar(
        r#"SELECT COUNT(*) FROM "ReadModel"."integration_events" WHERE "Payload"->>'product' = $1"#,
    )
    .bind(product)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn message(product: &str, token: Uuid, text: &str, to: &str) -> Request<Body> {
    Request::post("/messages/send").header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({"correlationToken": token, "product": product, "role": "@BE", "to": to, "text": text}).to_string()))
        .unwrap()
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let result = app.clone().oneshot(request).await.unwrap();
    let status = result.status();
    let bytes = result.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn sse_scrape(app: &Router) -> u64 {
    let response = app
        .clone()
        .oneshot(Request::get("/metrics").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8; version=0.0.4"
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(text.contains("# TYPE messages_service_info gauge"));
    assert!(text.contains("# TYPE messages_sse_events_sent_total counter"));
    let gauge = text
        .lines()
        .find(|line| line.starts_with("messages_service_info{"))
        .unwrap();
    assert!(gauge.contains(r#"otel_scope_name="Chat.Service""#));
    assert!(gauge.contains(r#"service="messages""#));
    assert!(gauge.contains(r#"service_name="messages""#));
    assert!(gauge.ends_with(" 1"));
    let counter = text
        .lines()
        .find(|line| line.starts_with("messages_sse_events_sent_total{"))
        .unwrap();
    assert!(counter.contains(r#"event_type="chat.message-addressed.v1""#));
    assert!(counter.contains(r#"otel_scope_name="Chat.Sse""#));
    counter.split_whitespace().last().unwrap().parse().unwrap()
}

async fn subscribe(app: &Router, product: &str, cursor: Option<&str>) -> axum::response::Response {
    let mut request = Request::get(format!("/notifications/stream?product={product}"));
    if let Some(cursor) = cursor {
        request = request.header("last-event-id", cursor);
    }
    app.clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn frame(body: &mut Body) -> Value {
    let packet = timeout(SEND_TIMEOUT, body.frame())
        .await
        .expect("notification timeout")
        .expect("stream closed")
        .unwrap()
        .into_data()
        .unwrap();
    let text = std::str::from_utf8(&packet).unwrap();
    let id = text
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap();
    assert!(text
        .lines()
        .any(|line| line == format!("event: {EVENT_TYPE}")));
    let data = text
        .lines()
        .find_map(|line| line.strip_prefix("data: "))
        .unwrap();
    let payload: Value = serde_json::from_str(data).unwrap();
    assert_eq!(payload["eventId"], id);
    assert_eq!(payload["eventType"], EVENT_TYPE);
    payload
}

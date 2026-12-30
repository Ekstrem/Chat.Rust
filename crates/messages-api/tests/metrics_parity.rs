use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, Request, StatusCode},
    routing::get,
    Json, Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use messages_api::{build_budget_cqrs_host, BudgetCqrsOptions, BudgetCqrsSecurity};
use messages_storage::HttpAccessVerdictClient;
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "messages-metrics-parity-local-key-32-bytes";
const MACHINE_TOKEN: &str = "messages-metrics-parity-machine-token";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn postgres_scrape_contains_only_real_portable_metric_families() {
    let (url, database) = create_database().await;
    let command = PgPoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .unwrap();
    let read = PgPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(10))
        .connect(&url)
        .await
        .unwrap();

    let peer = Arc::new(VerdictPeer::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/", listener.local_addr().unwrap());
    let peer_routes = Router::new()
        .route("/access/{operation}", get(verdict))
        .with_state(peer.clone());
    let (stop_peer, stopped_peer) = tokio::sync::oneshot::channel();
    let peer_task = tokio::spawn(async move {
        axum::serve(listener, peer_routes)
            .with_graceful_shutdown(async {
                let _ = stopped_peer.await;
            })
            .await
    });

    let access = HttpAccessVerdictClient::new(&base, MACHINE_TOKEN).unwrap();
    let host = build_budget_cqrs_host(
        command.clone(),
        read.clone(),
        BudgetCqrsOptions {
            notification_heartbeat: Duration::ZERO,
            ..BudgetCqrsOptions::default()
        },
        BudgetCqrsSecurity::required(KEY, Arc::new(access)).unwrap(),
    )
    .await
    .unwrap();
    let app = host.router();
    let product = format!("Metrics{}", Uuid::new_v4().simple());
    let other_product = format!("{product}Peer");
    let token = jwt(&product);

    assert_eq!(
        call(&app, request("GET", "/hc", None, None)).await.0,
        StatusCode::OK
    );
    let send = request(
        "POST",
        "/messages/send",
        Some(&token),
        Some(json!({
            "correlationToken": Uuid::new_v4(),
            "product": product,
            "role": "@BE",
            "to": "@DO",
            "text": "real PostgreSQL eventbus metrics",
            "attachments": [],
            "replyTo": null,
            "extendedFields": {}
        })),
    );
    let (status, sent) = call(&app, send).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    assert_eq!(
        serde_json::from_str::<Value>(&sent).unwrap()["success"],
        true
    );

    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let uri = format!("/messages/recent?limit=5&product={product}");
            let (status, body) = call(&app, request("GET", &uri, Some(&token), None)).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let body: Value = serde_json::from_str(&body).unwrap();
            if body["messages"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("projection must complete before the final scrape");

    // A different product forces the real AccessControl can-read operation.
    let cross_product = format!("/messages/recent?limit=1&product={other_product}");
    let (status, body) = call(&app, request("GET", &cross_product, Some(&token), None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let body = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let body = scrape(&app).await;
            let projected = sample(
                &body,
                "eventbus_consumed_total",
                &[
                    ("event_type", "SendMessage"),
                    ("consumer", "messages.projection"),
                ],
            ) == Some(1.0)
                && sample(
                    &body,
                    "eventbus_consumer_lag",
                    &[("consumer", "messages.projection")],
                ) == Some(0.0)
                && sample(
                    &body,
                    "eventbus_handler_duration_seconds_count",
                    &[
                        ("event_type", "SendMessage"),
                        ("consumer", "messages.projection"),
                    ],
                ) == Some(1.0);
            if projected {
                break body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("projection metrics must reach their terminal state");

    assert_eq!(
        sample(&body, "messages_service_info", &[("service", "messages")]),
        Some(1.0)
    );
    assert_eq!(
        sample(
            &body,
            "messages_sse_events_sent_total",
            &[("event_type", "chat.message-addressed.v1")]
        ),
        Some(0.0)
    );
    assert_process_metrics(&body);
    assert_pool_metrics(&body);
    assert_http_metrics(&body);
    assert_eventbus_metrics(&body);
    assert_outbound_metrics(&body);
    for excluded in ["target_info", "process_runtime_dotnet_", "kestrel_"] {
        assert!(
            !body.contains(excluded),
            "excluded metric fragment `{excluded}` in scrape:\n{body}"
        );
    }
    let calls = peer.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|operation| operation == "can-write"));
    assert!(calls.iter().any(|operation| operation == "can-read"));

    drop(app);
    drop(host);
    command.close().await;
    read.close().await;
    stop_peer.send(()).unwrap();
    peer_task.await.unwrap().unwrap();
    drop_database(&database).await;
}

#[derive(Default)]
struct VerdictPeer {
    calls: Mutex<Vec<String>>,
}

async fn verdict(
    State(peer): State<Arc<VerdictPeer>>,
    Path(operation): Path<String>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        != Some("Bearer messages-metrics-parity-machine-token")
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    peer.calls.lock().unwrap().push(operation);
    Ok(Json(
        json!({"allowed": true, "reason": "metrics parity", "escalationRole": "@LM"}),
    ))
}

fn jwt(product: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss": "chat",
            "aud": "chat",
            "exp": now + 1800,
            "product": product,
            "role": "@BE",
            "kind": "agent"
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
    if let Some(body) = body {
        builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    }
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = tokio::time::timeout(Duration::from_secs(15), app.clone().oneshot(request))
        .await
        .expect("HTTP request timed out")
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn scrape(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(request("GET", "/metrics", None, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/plain; charset=utf-8; version=0.0.4"
    );
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

fn assert_process_metrics(body: &str) {
    let cpu = sample(body, "messages_process_cpu_time_seconds_total", &[])
        .expect("process CPU must be sampled from the OS");
    assert!(cpu.is_finite() && cpu >= 0.0, "invalid process CPU: {cpu}");
    let memory = sample(body, "messages_process_memory_working_set_bytes", &[])
        .expect("process working set must be sampled from the OS");
    assert!(memory > 0.0, "process working set must be nonzero");
}

fn assert_pool_metrics(body: &str) {
    for (pool, maximum) in [("command", 4.0), ("read", 3.0)] {
        let labels = [("pool", pool)];
        assert_eq!(
            sample(body, "db_client_connections_max", &labels),
            Some(maximum)
        );
        let usage = sample(body, "db_client_connections_usage", &labels)
            .expect("real PgPool usage must be exported");
        assert!(
            usage > 0.0 && usage <= maximum,
            "invalid {pool} pool usage {usage}/{maximum}"
        );
    }
}

fn assert_http_metrics(body: &str) {
    assert_eq!(
        sample(
            body,
            "http_server_request_duration_seconds_count",
            &[
                ("http_route", "messages/send"),
                ("http_request_method", "POST"),
                ("http_response_status_code", "200"),
            ],
        ),
        Some(1.0)
    );
}

fn assert_eventbus_metrics(body: &str) {
    assert_eq!(
        sample(
            body,
            "eventbus_published_total",
            &[("event_type", "SendMessage")],
        ),
        Some(1.0)
    );
    for consumer in [
        "messages.event-store",
        "messages.integration-log",
        "messages.projection",
    ] {
        assert_eq!(
            sample(
                body,
                "eventbus_consumed_total",
                &[("event_type", "SendMessage"), ("consumer", consumer)],
            ),
            Some(1.0),
            "missing consumed count for {consumer}"
        );
        assert_eq!(
            sample(
                body,
                "eventbus_handler_duration_seconds_count",
                &[("event_type", "SendMessage"), ("consumer", consumer)],
            ),
            Some(1.0),
            "missing handler duration for {consumer}"
        );
        assert_eq!(
            sample(body, "eventbus_consumer_lag", &[("consumer", consumer)],),
            Some(0.0)
        );
    }
}

fn assert_outbound_metrics(body: &str) {
    for operation in ["can_read", "can_write"] {
        assert_eq!(
            sample(
                body,
                "http_client_request_duration_seconds_count",
                &[("operation", operation)],
            ),
            Some(1.0)
        );
        assert_eq!(
            sample(
                body,
                "http_client_active_requests",
                &[("operation", operation)],
            ),
            Some(0.0)
        );
    }
}

fn sample(body: &str, name: &str, labels: &[(&str, &str)]) -> Option<f64> {
    body.lines().find_map(|line| {
        let (metric, value) = line.rsplit_once(' ')?;
        let matches_name = metric == name
            || metric
                .strip_prefix(name)
                .is_some_and(|suffix| suffix.starts_with('{') && suffix.ends_with('}'));
        if !matches_name
            || !labels
                .iter()
                .all(|(key, expected)| metric.contains(&format!("{key}=\"{expected}\"")))
        {
            return None;
        }
        value.parse().ok()
    })
}

async fn create_database() -> (String, String) {
    let admin_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit metrics PostgreSQL run");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("metrics_parity_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{database}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url
        .rsplit_once('/')
        .expect("DTF_TEST_POSTGRES must contain a database path");
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    (format!("{base}/{database}?{query}"), database)
}

async fn drop_database(database: &str) {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").unwrap();
    let admin = PgPool::connect(&admin_url).await.unwrap();
    sqlx::query(&format!("DROP DATABASE \"{database}\" WITH (FORCE)"))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
}

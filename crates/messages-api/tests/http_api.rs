use std::{
    io,
    sync::{Arc, Mutex},
};

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::{build_postgres_app, build_single_app};
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

#[tokio::test]
async fn send_inbox_and_read_cursor_use_the_camel_case_http_contract() {
    let app = build_single_app(true).await;

    let (health_status, health) = json_call(&app, get("/health")).await;
    assert_eq!(health_status, StatusCode::OK);
    assert_eq!(health["status"], "ok");

    let cursor_uri = "/messages/read-cursor?role=%40DO&product=Chat";
    let (initial_status, initial_cursor) = json_call(&app, get(cursor_uri)).await;
    assert_eq!(initial_status, StatusCode::OK);
    assert_eq!(initial_cursor["lastReadAt"], Value::Null);

    let (send_status, sent) = json_call(&app, post("/messages/send", send_body("hello"))).await;
    assert_eq!(send_status, StatusCode::OK);
    assert_eq!(sent["success"], true);
    let message_id = sent["messageId"].as_str().expect("camelCase messageId");
    assert_ne!(Uuid::parse_str(message_id).unwrap(), Uuid::nil());

    let (before_inbox_status, before_inbox) = json_call(&app, get(cursor_uri)).await;
    assert_eq!(before_inbox_status, StatusCode::OK);
    assert_eq!(before_inbox["lastReadAt"], Value::Null);

    let (inbox_status, inbox) =
        json_call(&app, get("/messages/inbox?role=%40DO&product=Chat")).await;
    assert_eq!(inbox_status, StatusCode::OK);
    assert_eq!(inbox["role"], "@DO");
    assert_eq!(inbox["product"], "Chat");
    assert_eq!(inbox["messages"].as_array().unwrap().len(), 1);
    assert_eq!(inbox["messages"][0]["messageId"], message_id);
    assert_eq!(inbox["messages"][0]["text"], "hello");
    let read_up_to = inbox["readUpTo"].as_i64().unwrap();
    assert!(read_up_to > 0);

    let (cursor_status, cursor) = json_call(&app, get(cursor_uri)).await;
    assert_eq!(cursor_status, StatusCode::OK);
    assert_eq!(cursor["lastReadAt"], read_up_to);
    assert_eq!(cursor["role"], "@DO");
    assert_eq!(cursor["product"], "Chat");

    // ReadCursor itself does not move the cursor, while Inbox does.
    let (_, cursor_again) = json_call(&app, get(cursor_uri)).await;
    assert_eq!(cursor_again, cursor);
    let (status, second_inbox) =
        json_call(&app, get("/messages/inbox?role=%40DO&product=Chat")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(second_inbox["messages"].as_array().unwrap().is_empty());
    assert_eq!(second_inbox["since"], read_up_to);
    assert_eq!(second_inbox["readUpTo"], read_up_to);
    assert_eq!(second_inbox["storeVersion"], inbox["storeVersion"]);
}

#[tokio::test]
async fn attachment_read_and_feed_routes_wait_for_the_single_projection() {
    let app = build_single_app(true).await;
    let (_, sent) = json_call(&app, post("/messages/send", send_body("projected"))).await;
    let message_id = sent["messageId"].as_str().unwrap();
    let attachment_id = Uuid::new_v4();

    let (attachment_status, attachment) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/attachments"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "attachmentId": attachment_id,
                "role": "@BE"
            }),
        ),
    )
    .await;
    assert_eq!(attachment_status, StatusCode::OK);
    assert_eq!(attachment["success"], true);

    let (read_status, read) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": "@DO"
            }),
        ),
    )
    .await;
    assert_eq!(read_status, StatusCode::OK);
    assert_eq!(read["success"], true);

    let (search_status, found) = json_call(
        &app,
        get("/messages/search?text=project&to=%40DO%40Chat&product=Chat&limit=100"),
    )
    .await;
    assert_eq!(search_status, StatusCode::OK);
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 1);
    let timestamp = found[0]["timestamp"].as_i64().unwrap();
    let receipt_moment = found[0]["readReceipts"][0]["moment"].as_i64().unwrap();
    assert_eq!(
        found[0],
        json!({
            "id": message_id,
            "product": "Chat",
            "role": "@BE",
            "timestamp": timestamp,
            "to": [{"product": "Chat", "role": "@DO"}],
            "text": "projected",
            "attachments": [attachment_id],
            "replyTo": null,
            "extendedFields": {},
            "readReceipts": [{"product": "Chat", "role": "@DO", "moment": receipt_moment}]
        })
    );

    let (recent_status, recent) =
        json_call(&app, get("/messages/recent?since=0&limit=200&product=Chat")).await;
    assert_eq!(recent_status, StatusCode::OK);
    assert_eq!(recent["messages"].as_array().unwrap().len(), 1);
    assert_eq!(recent["messages"][0]["messageId"], message_id);

    let (timestamp_status, timestamp) = json_call(&app, get("/messages/last-timestamp")).await;
    assert_eq!(timestamp_status, StatusCode::OK);
    assert!(timestamp.as_i64().unwrap() > 0);
}

#[tokio::test]
async fn malformed_and_missing_inputs_return_400() {
    let app = build_single_app(true).await;

    let mut missing_token = send_body("missing token");
    missing_token
        .as_object_mut()
        .unwrap()
        .remove("correlationToken");
    let (status, body) = json_call(&app, post("/messages/send", missing_token)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["success"], false);
    assert!(body["reasons"][0]
        .as_str()
        .unwrap()
        .contains("correlationToken"));

    let (status, _) = json_call(
        &app,
        post(
            "/messages/send",
            json!({
                "correlationToken": Uuid::nil(),
                "product": "Chat",
                "role": "@BE",
                "to": "@DO",
                "text": "nil token"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, body) = json_call(&app, post("/messages/send", send_body("   "))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["success"], false);
    assert!(!body["reasons"].as_array().unwrap().is_empty());

    let (status, body) = json_call(&app, get("/messages/inbox")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["reasons"][0].as_str().unwrap().contains("role"));

    let (status, body) = json_call(&app, get("/messages/inbox?role=%40DO")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["reasons"][0].as_str().unwrap().contains("product"));

    let (status, _) = json_call(&app, get("/messages/read-cursor?role=%20%20&product=Chat")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let malformed = Request::builder()
        .method(Method::POST)
        .uri("/messages/send")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{\"product\":"))
        .unwrap();
    let (status, _) = json_call(&app, malformed).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, scan) = json_call(&app, get("/messages/scan-secrets")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(scan["scannedCount"], 0);
    assert_eq!(scan["findings"], json!([]));
    assert_eq!(scan["incomplete"], false);
}

#[tokio::test]
async fn missing_message_commands_return_404_with_operation_result() {
    let app = build_single_app(true).await;
    let message_id = Uuid::new_v4();

    let (read_status, read) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": "@DO"
            }),
        ),
    )
    .await;
    assert_eq!(read_status, StatusCode::NOT_FOUND);
    assert_eq!(read["success"], false);

    let (attachment_status, attachment) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/attachments"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "attachmentId": Uuid::new_v4(),
                "role": "@BE"
            }),
        ),
    )
    .await;
    assert_eq!(attachment_status, StatusCode::NOT_FOUND);
    assert_eq!(attachment["success"], false);
}

#[tokio::test]
async fn required_header_identity_enforces_self_checks() {
    let app = build_single_app(false).await;

    let (health_status, _) = json_call(&app, get("/health")).await;
    assert_eq!(health_status, StatusCode::OK);

    let (anonymous_status, _) =
        json_call(&app, get("/messages/inbox?role=%40BE&product=Chat")).await;
    assert_eq!(anonymous_status, StatusCode::UNAUTHORIZED);

    let foreign = identified(post("/messages/send", send_body("foreign")), "Chat", "@AR");
    let (foreign_status, _) = json_call(&app, foreign).await;
    assert_eq!(foreign_status, StatusCode::FORBIDDEN);

    let own = identified(post("/messages/send", send_body("own")), "Chat", "@BE");
    let (own_status, _) = json_call(&app, own).await;
    assert_eq!(own_status, StatusCode::OK);

    let foreign_product = identified(get("/messages/recent?product=Other"), "Chat", "@BE");
    let (foreign_product_status, _) = json_call(&app, foreign_product).await;
    assert_eq!(foreign_product_status, StatusCode::FORBIDDEN);

    let own_inbox = identified(
        get("/messages/inbox?role=%40DO&product=Chat"),
        "Chat",
        "@DO",
    );
    let (inbox_status, inbox) = json_call(&app, own_inbox).await;
    assert_eq!(inbox_status, StatusCode::OK);
    assert_eq!(inbox["messages"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn send_rejects_malformed_utf8_and_disallowed_control_characters() {
    let app = build_single_app(true).await;
    let mut bytes = serde_json::to_vec(&send_body("bad-byte-placeholder")).unwrap();
    let start = bytes
        .windows(b"bad-byte-placeholder".len())
        .position(|window| window == b"bad-byte-placeholder")
        .unwrap();
    bytes[start] = 0xff;
    let invalid_utf8 = Request::post("/messages/send")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(bytes))
        .unwrap();
    let (status, _) = json_call(&app, invalid_utf8).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    for text in [
        "contains a \0 NUL",
        "contains \u{0085}",
        "contains \u{fffd}",
    ] {
        let (status, body) = json_call(&app, post("/messages/send", send_body(text))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{text:?}");
        assert!(body["reasons"][0].as_str().unwrap().starts_with("text:"));
    }

    let (status, recent) = json_call(&app, get("/messages/recent")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recent["messages"], json!([]));
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_backend_serves_the_same_http_contract() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit PostgreSQL API test");
    let command_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect(&url)
        .await
        .unwrap();
    let read_pool = sqlx::PgPool::connect(&url).await.unwrap();
    let encoding: String = sqlx::query_scalar("SHOW server_encoding")
        .fetch_one(&read_pool)
        .await
        .unwrap();
    assert_eq!(encoding, "UTF8");
    let app = build_postgres_app(command_pool.clone(), read_pool, true)
        .await
        .unwrap();
    let timing = TimingCapture::default();
    let writer = timing.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_env_filter("chat_perf=debug")
        .with_writer(move || writer.clone())
        .finish();
    let _trace = tracing::subscriber::set_default(subscriber);
    let product = format!("pg-{}", Uuid::new_v4().simple());
    let inbox_uri = format!("/messages/inbox?role=%40DO&product={product}");
    let (status, empty_inbox) = json_call(&app, get(&inbox_uri)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty_inbox["storeVersion"], 0);
    assert_eq!(empty_inbox["since"], Value::Null);
    assert_eq!(empty_inbox["messages"], json!([]));

    // Invalid UTF-8 must be rejected before any PostgreSQL write. The second
    // vector is the UTF-8 byte representation of a lone UTF-16 surrogate.
    for invalid in [vec![0xff], vec![0xed, 0xa0, 0x80]] {
        let mut malformed_payload = send_body("bad-byte-placeholder");
        malformed_payload["product"] = json!(product);
        let mut bytes = serde_json::to_vec(&malformed_payload).unwrap();
        let start = bytes
            .windows(b"bad-byte-placeholder".len())
            .position(|window| window == b"bad-byte-placeholder")
            .unwrap();
        for (offset, byte) in invalid.iter().enumerate() {
            bytes[start + offset] = *byte;
        }
        let malformed = Request::post("/messages/send")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(bytes))
            .unwrap();
        let (status, _) = json_call(&app, malformed).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (status, rejected_recent) =
        json_call(&app, get(&format!("/messages/recent?product={product}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rejected_recent["messages"], json!([]));

    let prefix = format!("postgres-api-{}", Uuid::new_v4().simple());
    let text = format!("{prefix}: Привет, мир\t😀\r\nвторая строка");
    let mut payload = send_body(&text);
    payload["product"] = json!(product);
    let token = payload["correlationToken"].as_str().unwrap().to_owned();

    let (send_status, sent) = json_call(&app, post("/messages/send", payload)).await;
    assert_eq!(send_status, StatusCode::OK);
    assert_eq!(sent["success"], true);
    timing.assert_command_stages(&token, &prefix);
    let message_id = sent["messageId"].as_str().unwrap();

    // A GET must still complete when the only Event Store connection is busy.
    let busy_command_connection = command_pool.acquire().await.unwrap();
    let (recent_status, recent) =
        json_call(&app, get(&format!("/messages/recent?product={product}"))).await;
    assert_eq!(recent_status, StatusCode::OK);
    drop(busy_command_connection);
    assert_eq!(recent["messages"].as_array().unwrap().len(), 1);
    let recent_message = &recent["messages"][0];
    assert_eq!(recent_message["messageId"], message_id);
    assert_eq!(recent_message["from"], "@BE");
    assert_eq!(
        recent_message["text"].as_str().unwrap().as_bytes(),
        text.as_bytes()
    );

    let (inbox_status, inbox) = json_call(&app, get(&inbox_uri)).await;
    assert_eq!(inbox_status, StatusCode::OK);
    assert_eq!(inbox["messages"].as_array().unwrap().len(), 1);
    assert_eq!(inbox["messages"][0]["messageId"], message_id);
    assert_eq!(
        inbox["messages"][0]["text"].as_str().unwrap().as_bytes(),
        text.as_bytes()
    );

    let mut decoy = send_body(&format!("{prefix}: другому получателю"));
    decoy["product"] = json!(product);
    decoy["to"] = json!("@TE");
    let (status, decoy) = json_call(&app, post("/messages/send", decoy)).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(decoy["messageId"], message_id);

    let (status, no_unread) = json_call(&app, get(&inbox_uri)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(no_unread["messages"], json!([]));
    assert_eq!(no_unread["storeVersion"], inbox["storeVersion"]);
    assert_eq!(no_unread["readUpTo"], inbox["readUpTo"]);
    assert!(no_unread["storeVersion"].as_i64().unwrap() > 0);

    let search_uri = format!("/messages/search?text={prefix}&product={product}");
    let (status, all_matches) = json_call(&app, get(&search_uri)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(all_matches.as_array().unwrap().len(), 2);
    let (status, limited) = json_call(&app, get(&format!("{search_uri}&limit=1"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(limited.as_array().unwrap().len(), 1);
    assert!(all_matches.as_array().unwrap().contains(&limited[0]));

    let (search_status, found) =
        json_call(&app, get(&format!("{search_uri}&to=%40DO&limit=1"))).await;
    assert_eq!(search_status, StatusCode::OK);
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["id"], message_id);
    assert_eq!(
        found[0]["text"].as_str().unwrap().as_bytes(),
        text.as_bytes()
    );
}

#[derive(Clone, Default)]
struct TimingCapture(Arc<Mutex<Vec<u8>>>);

impl io::Write for TimingCapture {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl TimingCapture {
    fn assert_command_stages(&self, correlation_id: &str, body_marker: &str) {
        let captured = self.0.lock().unwrap();
        let output = std::str::from_utf8(captured.as_slice()).unwrap();
        let events: Vec<_> = output
            .lines()
            .filter(|line| line.contains(correlation_id))
            .collect();
        assert_eq!(events.len(), 3, "{output}");
        for (line, stage) in events
            .iter()
            .zip(["event_store", "read_projection", "http_command"])
        {
            assert!(line.contains(&format!("stage=\"{stage}\"")), "{line}");
            assert!(line.contains("success=true"), "{line}");
        }
        assert!(events[0].contains("duration_ms="));
        assert!(events[1].contains("duration_ms="));
        assert!(events[2].contains("application_ms="));
        assert!(events[2].contains("shared_projection_wait_ms="));
        assert!(!output.contains(body_marker));
    }
}

fn send_body(text: &str) -> Value {
    json!({
        "correlationToken": Uuid::new_v4(),
        "product": "Chat",
        "role": "@BE",
        "to": "@DO",
        "text": text,
        "attachments": [],
        "replyTo": null,
        "extendedFields": {}
    })
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

fn post(uri: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap()
}

fn identified(request: Request<Body>, product: &str, role: &str) -> Request<Body> {
    let (mut parts, body) = request.into_parts();
    parts
        .headers
        .insert("x-chat-product", product.parse().unwrap());
    parts.headers.insert("x-chat-role", role.parse().unwrap());
    Request::from_parts(parts, body)
}

async fn json_call(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("HTTP body collection")
        .to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("JSON response body")
    };
    (status, body)
}

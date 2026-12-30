use std::time::Duration;

use axum::{
    body::Body,
    http::{header, Method, Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::{build_postgres_app, build_single_app};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

fn unique(prefix: &str) -> String {
    format!("{prefix}{}", Uuid::new_v4().simple())
}

fn encode_query(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

async fn postgres_app() -> (Router, PgPool) {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit API projection parity run");
    let command_pool = PgPool::connect(&url).await.unwrap();
    let read_pool = PgPool::connect(&url).await.unwrap();
    let app = build_postgres_app(command_pool.clone(), read_pool, true)
        .await
        .unwrap();
    (app, command_pool)
}

async fn send_message(
    app: &Router,
    product: &str,
    role: &str,
    to: &str,
    text: &str,
    reply_to: Option<Uuid>,
) -> Uuid {
    let (status, sent) = json_call(
        app,
        post(
            "/messages/send",
            json!({
                "correlationToken": Uuid::new_v4(),
                "product": product,
                "role": role,
                "to": to,
                "text": text,
                "replyTo": reply_to,
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sent["success"], true);
    Uuid::parse_str(sent["messageId"].as_str().expect("messageId")).unwrap()
}

async fn inbox(app: &Router, role: &str, product: &str) -> Value {
    let uri = format!(
        "/messages/inbox?role={}&product={}",
        encode_query(role),
        encode_query(product)
    );
    let (status, body) = json_call(app, get(&uri)).await;
    assert_eq!(status, StatusCode::OK);
    body
}

async fn search_text(app: &Router, text: &str) -> Vec<Value> {
    let uri = format!("/messages/search?text={}&limit=100", encode_query(text));
    let (status, body) = json_call(app, get(&uri)).await;
    assert_eq!(status, StatusCode::OK);
    body.as_array().expect("search result array").clone()
}

async fn single_search_text(app: &Router, text: &str) -> Value {
    let rows = search_text(app, text).await;
    assert_eq!(rows.len(), 1, "search marker {text:?}");
    rows.into_iter().next().unwrap()
}

fn inbox_ids(view: &Value) -> Vec<Uuid> {
    view["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| Uuid::parse_str(row["messageId"].as_str().unwrap()).unwrap())
        .collect()
}

#[tokio::test]
async fn search_timestamp_exact_returns_matching_id_and_next_timestamp_is_empty() {
    let app = build_single_app(true).await;
    let marker = unique("timestamp-");
    let message_id = send_message(&app, "Chat", "@BE", "@DO", &marker, None).await;
    let found = single_search_text(&app, &marker).await;
    assert_eq!(found["id"], json!(message_id));
    let timestamp = found["timestamp"].as_i64().unwrap();

    let encoded = encode_query(&marker);
    let (exact_status, exact) = json_call(
        &app,
        get(&format!(
            "/messages/search?text={encoded}&timestamp={timestamp}"
        )),
    )
    .await;
    assert_eq!(exact_status, StatusCode::OK);
    let exact = exact.as_array().unwrap();
    assert_eq!(exact.len(), 1);
    assert_eq!(exact[0]["id"], json!(message_id));

    let (other_status, other) = json_call(
        &app,
        get(&format!(
            "/messages/search?text={encoded}&timestamp={}",
            timestamp + 1
        )),
    )
    .await;
    assert_eq!(other_status, StatusCode::OK);
    assert!(other.as_array().unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_cross_product_dialog_round_trips_both_inboxes_and_reply_chain() {
    let (app, _pool) = postgres_app().await;
    let chat = unique("Chat");
    let xdiary = unique("XDiary");
    let r1 = unique("@R1");
    let r2 = unique("@R2");
    let suffix = Uuid::new_v4().simple().to_string();
    let a_text = format!("A→B {suffix}");
    let b_text = format!("B→A {suffix}");
    let c_text = format!("A→B follow-up {suffix}");

    let a = send_message(&app, &chat, &r1, &format!("{r2}@{xdiary}"), &a_text, None).await;
    tokio::time::sleep(Duration::from_millis(2)).await;
    let b = send_message(
        &app,
        &xdiary,
        &r2,
        &format!("{r1}@{chat}"),
        &b_text,
        Some(a),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(2)).await;
    let c = send_message(
        &app,
        &chat,
        &r1,
        &format!("{r2}@{xdiary}"),
        &c_text,
        Some(b),
    )
    .await;

    // Single's command barrier makes the following one-shot inbox reads see
    // the complete projection without consuming a partial page while polling.
    let inbox_a = inbox(&app, &r1, &chat).await;
    let inbox_b = inbox(&app, &r2, &xdiary).await;
    assert_eq!(inbox_ids(&inbox_a), [b]);
    assert_eq!(inbox_ids(&inbox_b), [a, c]);
    assert_eq!(single_search_text(&app, &b_text).await["replyTo"], json!(a));
    assert_eq!(single_search_text(&app, &c_text).await["replyTo"], json!(b));
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_same_tag_cross_product_reply_remains_visible_in_each_inbox() {
    let (app, _pool) = postgres_app().await;
    let chat = unique("Chat");
    let xdiary = unique("XDiary");
    let role = unique("@BE");
    let suffix = Uuid::new_v4().simple().to_string();
    let first_text = format!("same-tag first {suffix}");
    let second_text = format!("same-tag second {suffix}");
    let first = send_message(&app, &chat, &role, &role, &first_text, None).await;
    tokio::time::sleep(Duration::from_millis(2)).await;
    let second = send_message(&app, &xdiary, &role, &role, &second_text, Some(first)).await;

    let chat_inbox = inbox(&app, &role, &chat).await;
    let xdiary_inbox = inbox(&app, &role, &xdiary).await;
    assert_eq!(inbox_ids(&chat_inbox), [first]);
    assert_eq!(inbox_ids(&xdiary_inbox), [second]);
    assert_eq!(
        single_search_text(&app, &second_text).await["replyTo"],
        json!(first)
    );
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_s1_send_inbox_read_records_receipt_and_empties_next_inbox() {
    let (app, _pool) = postgres_app().await;
    let chat = unique("Chat");
    let xdiary = unique("XDiary");
    let reader = unique("@LM");
    let marker = unique("S1 read receipt ");
    let message_id = send_message(
        &app,
        &chat,
        "@BE",
        &format!("{reader}@{xdiary}"),
        &marker,
        None,
    )
    .await;

    let first_inbox = inbox(&app, &reader, &xdiary).await;
    assert_eq!(inbox_ids(&first_inbox), [message_id]);
    let (read_status, read) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": format!("{reader}@{xdiary}"),
            }),
        ),
    )
    .await;
    assert_eq!(read_status, StatusCode::OK);
    assert_eq!(read["success"], true);

    let view = single_search_text(&app, &marker).await;
    let receipts = view["readReceipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0]["role"], json!(reader));
    assert!(receipts[0]["moment"].as_i64().unwrap() > 0);
    let second_inbox = inbox(&app, &reader, &xdiary).await;
    assert!(second_inbox["messages"].as_array().unwrap().is_empty());
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_full_lifecycle_replays_three_events_and_projects_all_state() {
    let (app, pool) = postgres_app().await;
    let product = unique("Chat");
    let marker = unique("lifecycle-");
    let attachment_id = Uuid::new_v4();
    let message_id = send_message(&app, &product, "@BE", "@DO", &marker, None).await;

    let sent = single_search_text(&app, &marker).await;
    assert_eq!(sent["product"], json!(product));
    assert_eq!(sent["to"].as_array().unwrap().len(), 1);
    assert_eq!(sent["to"][0]["role"], "@DO");
    let search_by_to_uri = format!(
        "/messages/search?to={}&text={}&limit=10",
        encode_query("@DO"),
        encode_query(&marker)
    );
    let (search_by_to_status, _) = json_call(&app, get(&search_by_to_uri)).await;
    assert_eq!(search_by_to_status, StatusCode::OK);

    let (empty_attachment_status, _) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/attachments"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "role": "@BE",
                "attachmentId": Uuid::nil(),
            }),
        ),
    )
    .await;
    assert_eq!(empty_attachment_status, StatusCode::BAD_REQUEST);
    let (add_status, add) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/attachments"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "role": "@BE",
                "attachmentId": attachment_id,
            }),
        ),
    )
    .await;
    assert_eq!(add_status, StatusCode::OK);
    assert_eq!(add["success"], true);
    let with_attachment = single_search_text(&app, &marker).await;
    assert!(with_attachment["attachments"]
        .as_array()
        .unwrap()
        .contains(&json!(attachment_id)));

    let (empty_addressee_status, _) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": " ",
            }),
        ),
    )
    .await;
    assert_eq!(empty_addressee_status, StatusCode::BAD_REQUEST);
    let (read_status, read) = json_call(
        &app,
        post(
            &format!("/messages/{message_id}/read"),
            json!({
                "correlationToken": Uuid::new_v4(),
                "addressee": "@DO",
            }),
        ),
    )
    .await;
    assert_eq!(read_status, StatusCode::OK);
    assert_eq!(read["success"], true);

    let completed = single_search_text(&app, &marker).await;
    assert!(completed["attachments"]
        .as_array()
        .unwrap()
        .contains(&json!(attachment_id)));
    let receipts = completed["readReceipts"].as_array().unwrap();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0]["role"], "@DO");

    let event_count: i64 =
        sqlx::query_scalar(r#"SELECT count(*) FROM "Commands"."DomainEvents" WHERE "Id" = $1"#)
            .bind(message_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(event_count, 3);
    let projected_product: String =
        sqlx::query_scalar(r#"SELECT "Product" FROM "ReadModel"."inbox" WHERE "MessageId" = $1"#)
            .bind(message_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(projected_product, product);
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

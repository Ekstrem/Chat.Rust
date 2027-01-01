use std::{
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use access_control_api::{
    build_app, build_services,
    grpc::{
        chat_access_v1::{
            access_verdicts_client::AccessVerdictsClient, VerdictReply, VerdictRequest,
        },
        serve_grpc,
    },
    AccessAuth,
};
use access_control_internal_contracts::agent_access_id;
use axum::{
    body::Body,
    http::{header, Request as HttpRequest, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use tonic::{metadata::MetadataValue, transport::Channel, Code, Request};
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "access-control-grpc-fixture-key-32-bytes";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("access_grpc_test_{}", Uuid::new_v4().simple());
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
        &json!({
            "iss": "chat", "aud": "chat", "exp": now + 600,
            "product": product, "role": role, "kind": kind,
        }),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn bearer(token: &str) -> MetadataValue<tonic::metadata::Ascii> {
    MetadataValue::from_str(&format!("Bearer {token}")).unwrap()
}

async fn client(port: u16) -> AccessVerdictsClient<Channel> {
    let endpoint = format!("http://127.0.0.1:{port}");
    for _ in 0..100 {
        if let Ok(client) = AccessVerdictsClient::connect(endpoint.clone()).await {
            return client;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("gRPC server did not start")
}

fn verdict(product: &str, role: &str, target: &str) -> VerdictRequest {
    VerdictRequest {
        product: product.to_owned(),
        role: role.to_owned(),
        target: target.to_owned(),
        ..Default::default()
    }
}

async fn wait_grpc_allowed(
    client: &mut AccessVerdictsClient<Channel>,
    token: &str,
) -> VerdictReply {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let mut request = Request::new(verdict("Chat", "@BE", "@TE@XDiary"));
            request
                .metadata_mut()
                .insert("authorization", bearer(token));
            let reply = client.can_write(request).await.unwrap().into_inner();
            if reply.allowed == Some(true) {
                return reply;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn http_grant(app: &Router, token: &str) {
    let response = app.clone().oneshot(
        HttpRequest::post("/access/write/grant")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({
                "correlationToken": Uuid::new_v4(), "subjectProduct": "Chat", "subjectRole": "@BE",
                "target": "@TE@XDiary", "expiresAt": 9_000_000_000_000i64
            }).to_string()))
            .unwrap(),
    ).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["success"], true);
}

async fn http_verdict(app: &Router, token: &str) -> Value {
    let response = app
        .clone()
        .oneshot(
            HttpRequest::get("/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn grpc_http_parity_and_caller_errors_use_real_tonic_transport() {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let app = build_app(services.clone(), AccessAuth::required(KEY).unwrap()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server: JoinHandle<Result<(), tonic::transport::Error>> = tokio::spawn(serve_grpc(
        listener,
        services,
        AccessAuth::required(KEY).unwrap(),
    ));
    let mut client = client(port).await;
    let service = jwt("Chat", "@service", "service");
    let agent = jwt("Chat", "@BE", "agent");
    http_grant(&app, &jwt("Chat", "@LM", "agent")).await;

    let grpc = wait_grpc_allowed(&mut client, &service).await;
    assert_eq!(grpc.allowed, Some(true));
    let http = http_verdict(&app, &service).await;
    assert_eq!(http["allowed"], true);
    assert_eq!(http["reason"].as_str(), grpc.reason.as_deref());

    let mut invalid = Request::new(VerdictRequest {
        topic_kind: Some(0),
        ..verdict("Chat", "@BE", "@TE@XDiary")
    });
    invalid
        .metadata_mut()
        .insert("authorization", bearer(&service));
    assert_eq!(
        client.can_write(invalid).await.unwrap_err().code(),
        Code::InvalidArgument
    );
    let mut unknown = Request::new(VerdictRequest {
        topic_kind: Some(99),
        ..verdict("Chat", "@BE", "@TE@XDiary")
    });
    unknown
        .metadata_mut()
        .insert("authorization", bearer(&service));
    assert_eq!(
        client.can_write(unknown).await.unwrap_err().code(),
        Code::InvalidArgument
    );

    let missing = Request::new(verdict("Chat", "@BE", "@TE@XDiary"));
    assert_eq!(
        client.can_write(missing).await.unwrap_err().code(),
        Code::Unauthenticated
    );
    let mut agent_request = Request::new(verdict("Chat", "@BE", "@TE@XDiary"));
    agent_request
        .metadata_mut()
        .insert("authorization", bearer(&agent));
    assert_eq!(
        client.can_write(agent_request).await.unwrap_err().code(),
        Code::Unauthenticated
    );

    server.abort();
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn grpc_verdict_clock_bounds_grants() {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let expired = now - 60_000;
    let future = now + 3_600_000;
    let targets = json!([
        {"target":"Expired", "grantedAt":expired - 60_000, "expiresAt":expired},
        {"target":"Live", "grantedAt":now, "expiresAt":future}
    ]);
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agent_access"
        ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
        VALUES ($1,'Chat','@BE',$2,$2,'[]','[]',$3)"#,
    )
    .bind(agent_access_id("Chat", "@BE"))
    .bind(targets)
    .bind(now)
    .execute(&pool)
    .await
    .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(serve_grpc(
        listener,
        services,
        AccessAuth::required(KEY).unwrap(),
    ));
    let mut client = client(port).await;
    let service = jwt("Chat", "@service", "service");
    for write in [false, true] {
        // Proto3 scalar `now` has no presence: omitted and explicit zero encode alike.
        for (target, requested, allowed) in [
            ("Expired", None, false),
            ("Expired", Some(0), false),
            ("Expired", Some(expired - 1), false),
            ("Expired", Some(-1), false),
            ("Live", None, true),
            ("Live", Some(future - 1), true),
            ("Live", Some(future), false),
        ] {
            let mut input = verdict("Chat", "@BE", target);
            if let Some(now) = requested {
                input.now = now;
            }
            let mut request = Request::new(input);
            request
                .metadata_mut()
                .insert("authorization", bearer(&service));
            let reply = if write {
                client.can_write(request).await
            } else {
                client.can_read(request).await
            }
            .unwrap()
            .into_inner();
            let case = format!("write={write} target={target} now={requested:?}");
            assert_eq!(reply.allowed, Some(allowed), "{case}");
            if !allowed {
                assert_eq!(reply.reason.as_deref(), Some("право истекло"), "{case}");
            }
        }
    }
    server.abort();
    pool.close().await;
}

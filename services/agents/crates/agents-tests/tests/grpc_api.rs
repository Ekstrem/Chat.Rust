use std::{
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use agents_api::{
    build_app, build_services,
    grpc::{
        chat_agents_v1::{
            agents_query_service_client::AgentsQueryServiceClient, CurrentSessionRequest,
        },
        serve_grpc,
    },
    AgentsAuth,
};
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

const KEY: &str = "agents-grpc-fixture-key-32-bytes-long";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("agents_grpc_test_{}", Uuid::new_v4().simple());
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
            "iss":"chat", "aud":"chat", "exp":now+600,
            "product":product, "role":role, "kind":kind,
        }),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn bearer(token: &str) -> MetadataValue<tonic::metadata::Ascii> {
    MetadataValue::from_str(&format!("Bearer {token}")).unwrap()
}

async fn client(port: u16) -> AgentsQueryServiceClient<Channel> {
    let endpoint = format!("http://127.0.0.1:{port}");
    for _ in 0..100 {
        if let Ok(client) = AgentsQueryServiceClient::connect(endpoint.clone()).await {
            return client;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("Agents gRPC server did not start")
}

fn grpc_request(role: &str, token: Option<&str>) -> Request<CurrentSessionRequest> {
    let mut request = Request::new(CurrentSessionRequest {
        product: "Chat".into(),
        role: role.into(),
    });
    if let Some(token) = token {
        request
            .metadata_mut()
            .insert("authorization", bearer(token));
    }
    request
}

async fn http_register(app: &Router) {
    let response = app.clone().oneshot(HttpRequest::post("/agents/register")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({
            "correlationToken":Uuid::new_v4(), "product":"Chat", "role":"@GP", "sessionId":"session-gp"
        }).to_string())).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

async fn wait_http_current(app: &Router, service: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let response = app
                .clone()
                .oneshot(
                    HttpRequest::get("/agents/current-session?product=Chat&role=%40GP")
                        .header(header::AUTHORIZATION, format!("Bearer {service}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if response.status() == StatusCode::OK {
                let bytes = response.into_body().collect().await.unwrap().to_bytes();
                return serde_json::from_slice(&bytes).unwrap();
            }
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn grpc_http_parity_statuses_and_disabled_endpoint_use_real_tonic_transport() {
    let url = database_url().await;
    let pool = PgPool::connect(&url).await.unwrap();
    let services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let app = build_app(services.clone(), AgentsAuth::required(KEY).unwrap()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server: JoinHandle<Result<(), tonic::transport::Error>> = tokio::spawn(serve_grpc(
        listener,
        services,
        AgentsAuth::required(KEY).unwrap(),
    ));
    let mut client = client(port).await;
    let service = jwt("Chat", "@service", "service");
    let agent = jwt("Chat", "@GP", "agent");
    http_register(&app).await;
    let expected = wait_http_current(&app, &service).await;

    let reply = client
        .current_session(grpc_request("@GP", Some(&service)))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(reply.product, expected["product"]);
    assert_eq!(reply.role, expected["role"]);
    assert_eq!(reply.session_id, expected["sessionId"]);
    assert_eq!(
        reply.registered_at,
        expected["registeredAt"].as_i64().unwrap()
    );
    let other_product_service = jwt("XDiary", "@other", "service");
    assert!(client
        .current_session(grpc_request("@GP", Some(&other_product_service)))
        .await
        .is_ok());

    assert_eq!(
        client
            .current_session(grpc_request("@missing", Some(&service)))
            .await
            .unwrap_err()
            .code(),
        Code::NotFound
    );
    assert_eq!(
        client
            .current_session(grpc_request("@GP", None))
            .await
            .unwrap_err()
            .code(),
        Code::Unauthenticated
    );
    assert_eq!(
        client
            .current_session(grpc_request("@GP", Some("invalid-token")))
            .await
            .unwrap_err()
            .code(),
        Code::Unauthenticated
    );
    for role in ["@GP", "@missing"] {
        assert_eq!(
            client
                .current_session(grpc_request(role, Some(&agent)))
                .await
                .unwrap_err()
                .code(),
            Code::PermissionDenied
        );
    }

    let disabled = app
        .clone()
        .oneshot(
            HttpRequest::post("/chat.agents.v1.AgentsQueryService/CurrentSession")
                .header(header::AUTHORIZATION, format!("Bearer {service}"))
                .header(header::CONTENT_TYPE, "application/grpc")
                .body(Body::from(vec![0, 0, 0, 0, 0]))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled.status(), StatusCode::NOT_FOUND);
    assert!(!disabled.headers().contains_key("grpc-status"));
    server.abort();
}

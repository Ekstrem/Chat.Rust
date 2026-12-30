use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use http_body_util::BodyExt;
use messages_api::build_single_app;
use serde_json::{json, Value};
use tower::ServiceExt;

#[tokio::test]
async fn health_routes_keep_their_distinct_json_contracts_without_credentials() {
    let app = build_single_app(false).await;

    for (path, expected) in [("/hc", json!("ok")), ("/health", json!({ "status": "ok" }))] {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/json",
            "{path}"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let actual: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(actual, expected, "{path}");
    }
}

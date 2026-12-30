use async_trait::async_trait;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
};
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

use super::*;

struct FailingEventStore;

#[async_trait]
impl AsyncDomainEventHandler<Chat> for FailingEventStore {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(&self, _: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        Err(EventHandlerError::Failure(
            "injected durable failure".to_owned(),
        ))
    }
}

#[tokio::test]
async fn send_when_durable_append_fails_returns_500_with_command_correlation_id() {
    let store = Arc::new(InMemoryChatStore::new());
    let bus = Arc::new(InMemoryEventBus::<Chat>::new());
    bus.subscribe(Arc::new(FailingEventStore)).await.unwrap();
    bus.subscribe(Arc::new(MessageEventHandler::new(store.clone())))
        .await
        .unwrap();
    let provider = Arc::new(AggregateProvider::new(store.clone(), bus.clone()));
    let queries = Arc::new(ChatQueries::new(store.clone()));
    let app = controllers::router(AppState {
        commands: Arc::new(ChatCommands::new(provider, store.clone())),
        queries: queries.clone(),
        single_projection_barrier: Some(bus),
        notifications: None,
        auth: identity::AuthPolicy::LegacyHeaders {
            allow_anonymous: true,
        },
        access_verdict: None,
    });
    let token = Uuid::new_v4();
    let request = Request::post("/messages/send")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            json!({
                "correlationToken": token,
                "product": "Chat",
                "role": "@BE",
                "to": "@DO",
                "text": "do not project"
            })
            .to_string(),
        ))
        .unwrap();

    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        response.headers()["x-correlation-id"].to_str().unwrap(),
        token.to_string()
    );
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let error = serde_json::from_slice::<Value>(&body).unwrap();
    assert_eq!(error, json!({"reasons": ["внутренняя ошибка сервиса"]}));
    assert_eq!(store.event_count(), 0);
    assert!(queries
        .recent(0, 200, Some("Chat"))
        .await
        .unwrap()
        .messages
        .is_empty());
}

#[tokio::test]
async fn single_app_serves_liveness_health_and_deep_health() {
    let app = build_single_app(true).await;
    for path in ["/hc", "/health", "/health/deep"] {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
    }
    let response = app
        .oneshot(Request::get("/health/deep").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    // The in-memory profile has no infrastructure: deep health is ready with nothing to report.
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({ "status": "ok", "checks": {} })
    );
}

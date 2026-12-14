mod messages;

use axum::{
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use crate::AppState;

pub(crate) fn router(state: AppState) -> Router {
    let mut router = Router::new()
        .route("/messages/send", post(messages::send))
        .route("/messages/{id}/attachments", post(messages::add_attachment))
        .route("/messages/{id}/read", post(messages::read_message))
        .route("/messages/inbox", get(messages::inbox))
        .route("/messages/read-cursor", get(messages::read_cursor))
        .route("/messages/recent", get(messages::recent))
        .route("/messages/search", get(messages::search))
        .route("/messages/last-timestamp", get(messages::last_timestamp))
        .route("/hc", get(health_check))
        .route("/health", get(health));
    if state.notifications.is_some() {
        router = router.route("/notifications/stream", get(crate::notifications::stream));
    }
    router.with_state(state)
}

async fn health_check() -> Json<&'static str> {
    Json("ok")
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "ok" }))
}

#[derive(Debug)]
pub(crate) struct ApiError {
    status: StatusCode,
    reasons: Vec<String>,
    correlation_id: Option<Uuid>,
}

impl ApiError {
    pub(crate) fn bad_request(reason: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, reason)
    }

    pub(crate) fn unauthorized(reason: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, reason)
    }

    pub(crate) fn forbidden(reason: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, reason)
    }

    pub(crate) fn internal(error: impl std::fmt::Display) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string())
    }

    pub(crate) fn command_internal(error: impl std::fmt::Display, correlation_id: Uuid) -> Self {
        tracing::error!(%correlation_id, %error, "Messages command failed");
        Self {
            correlation_id: Some(correlation_id),
            ..Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "внутренняя ошибка сервиса",
            )
        }
    }

    fn new(status: StatusCode, reason: impl Into<String>) -> Self {
        Self {
            status,
            reasons: vec![reason.into()],
            correlation_id: None,
        }
    }
}

#[derive(Serialize)]
struct ErrorResponse {
    reasons: Vec<String>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = (
            self.status,
            Json(ErrorResponse {
                reasons: self.reasons,
            }),
        )
            .into_response();
        if let Some(id) = self.correlation_id {
            response.headers_mut().insert(
                "x-correlation-id",
                HeaderValue::from_str(&id.to_string()).expect("UUID is a valid header value"),
            );
        }
        response
    }
}

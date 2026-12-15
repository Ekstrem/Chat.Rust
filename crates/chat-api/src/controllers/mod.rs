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

use crate::{identity::AuthPolicy, AppState, QueryState};

pub(crate) fn router(state: AppState) -> Router {
    let reads = query_routes(QueryState {
        queries: state.queries.clone(),
        notifications: state.notifications.clone(),
        auth: state.auth.clone(),
        access_verdict: state.access_verdict.clone(),
    });
    command_routes(state).merge(reads).merge(health_routes())
}

pub(crate) fn command_routes(state: AppState) -> Router {
    Router::new()
        .route("/messages/send", post(messages::send))
        .route("/messages/{id}/attachments", post(messages::add_attachment))
        .route("/messages/{id}/read", post(messages::read_message))
        // Despite using GET, legacy inbox advances last_read; never mount it on a standby.
        .route("/messages/inbox", get(messages::inbox))
        .with_state(state)
}

pub(crate) fn query_routes(state: QueryState) -> Router {
    let mut router = Router::new()
        .route("/messages/read-cursor", get(messages::read_cursor))
        .route("/messages/recent", get(messages::recent))
        .route("/messages/search", get(messages::search))
        .route("/messages/last-timestamp", get(messages::last_timestamp));
    if matches!(&state.auth, AuthPolicy::Budget(_)) {
        router = router.route(
            "/messages/projection-check",
            get(messages::projection_check),
        );
    }
    if state.notifications.is_some() {
        router = router
            .route("/notifications/stream", get(crate::notifications::stream))
            .route("/metrics", get(crate::metrics::scrape));
    }
    router.with_state(state)
}

pub(crate) fn health_routes() -> Router {
    liveness_route().route("/health", get(health))
}

pub(crate) fn liveness_route() -> Router {
    Router::new().route("/hc", get(health_check))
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
    /// A write-verdict denial exposes the optional escalation role, even if null.
    escalation_role: Option<Option<String>>,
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

    pub(crate) fn bearer_unauthorized() -> Self {
        Self {
            reasons: Vec::new(),
            ..Self::new(StatusCode::UNAUTHORIZED, "")
        }
    }

    pub(crate) fn write_denied(verdict: chat_application::AccessVerdict) -> Self {
        Self {
            escalation_role: Some(verdict.escalation_role),
            ..Self::forbidden(verdict.reason)
        }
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
            escalation_role: None,
        }
    }
}

#[derive(Serialize)]
struct ErrorResponse {
    reasons: Vec<String>,
    #[serde(rename = "escalationRole", skip_serializing_if = "Option::is_none")]
    escalation_role: Option<Option<String>>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if self.reasons.is_empty() {
            return self.status.into_response();
        }
        let mut response = (
            self.status,
            Json(ErrorResponse {
                reasons: self.reasons,
                escalation_role: self.escalation_role,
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

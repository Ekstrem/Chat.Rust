use std::sync::Arc;

use agents_application::{
    AgentCommand, AgentServices, DeregisterCommand, RegisterCommand, RemoveCommand,
};
use agents_storage::PostgresAgentsStore;
use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Query, State,
    },
    http::{HeaderMap, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use dtf_seedworks::RepositoryError;

use crate::{
    AgentCommandRequest, AgentsAuth, AgentsMetrics, ProductQuery, ProductRoleQuery, RegisterRequest,
};

#[derive(Clone)]
struct AppState {
    services: AgentServices,
    auth: AgentsAuth,
}

pub async fn build_postgres_app(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AgentsAuth,
) -> Result<Router, RepositoryError> {
    let services = build_services(command_pool, read_pool).await?;
    build_app(services, auth)
}

pub async fn build_services(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
) -> Result<AgentServices, RepositoryError> {
    AgentServices::build(Arc::new(PostgresAgentsStore::new(command_pool, read_pool))).await
}

pub fn build_app(services: AgentServices, auth: AgentsAuth) -> Result<Router, RepositoryError> {
    let metrics =
        AgentsMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let state = AppState { services, auth };
    let api = Router::new()
        .route("/agents/register", post(register))
        .route("/agents/deregister", post(deregister))
        .route("/agents/remove", post(remove))
        .route("/agents/resolve", get(resolve))
        .route("/agents/current-session", get(current_session))
        .route("/agents", get(list))
        .route("/agents/session-bindings", get(session_bindings))
        .route("/hc", get(|| async { "ok" }))
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .with_state(state);
    let scrape = Router::new()
        .route("/metrics", get(AgentsMetrics::scrape))
        .with_state(metrics.clone());
    Ok(api.merge(scrape).layer(middleware::from_fn_with_state(
        metrics,
        AgentsMetrics::observe_http,
    )))
}

async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<RegisterRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let subject_name = open_subject(&state, &headers);
    execute(
        &state,
        AgentCommand::Register(RegisterCommand {
            correlation_token: request.correlation_token,
            product: request.product,
            role: request.role,
            session_id: request.session_id,
            subject_name,
            version: 0,
        }),
    )
    .await
}

async fn deregister(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AgentCommandRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let subject_name = open_subject(&state, &headers);
    execute(
        &state,
        AgentCommand::Deregister(DeregisterCommand {
            correlation_token: request.correlation_token,
            product: request.product,
            role: request.role,
            subject_name,
            version: 0,
        }),
    )
    .await
}

async fn remove(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AgentCommandRequest>, JsonRejection>,
) -> Response {
    let Some(identity) = state.auth.identify(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !identity.bypass && !identity.is_owner() {
        return forbidden();
    }
    let Json(request) = match payload {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    execute(
        &state,
        AgentCommand::Remove(RemoveCommand {
            correlation_token: request.correlation_token,
            product: request.product,
            role: request.role,
            subject_name: identity.actor(),
            version: 0,
        }),
    )
    .await
}

async fn resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProductRoleQuery>, QueryRejection>,
) -> Response {
    let Some(identity) = state.auth.identify(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !(identity.bypass || identity.is_service || identity.is_lm() || identity.is_owner()) {
        return forbidden();
    }
    let Query(query) = match query {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    if query.product.trim().is_empty() || query.role.trim().is_empty() {
        return bad_request_text("product and role are required");
    }
    match state
        .services
        .queries
        .resolve(&query.product, &query.role)
        .await
    {
        Ok(Some(view)) => Json(view).into_response(),
        Ok(None) => not_found(),
        Err(error) => internal(error),
    }
}

async fn current_session(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProductRoleQuery>, QueryRejection>,
) -> Response {
    let Some(identity) = state.auth.identify(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if !(identity.bypass || identity.is_service) {
        return forbidden();
    }
    let Query(query) = match query {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    if query.product.trim().is_empty() || query.role.trim().is_empty() {
        return bad_request_text("product and role are required");
    }
    match state
        .services
        .queries
        .current_session(&query.product, &query.role)
        .await
    {
        Ok(Some(view)) => Json(view).into_response(),
        Ok(None) => not_found(),
        Err(error) => internal(error),
    }
}

async fn list(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProductQuery>, QueryRejection>,
) -> Response {
    let Some(identity) = state.auth.identify(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Query(query) = match query {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let privileged = identity.bypass || identity.is_service || identity.is_lm();
    if !privileged && query.product.as_deref() != Some(identity.product.as_str()) {
        return forbidden();
    }
    match state.services.queries.list(query.product.as_deref()).await {
        Ok(views) => Json(views).into_response(),
        Err(error) => internal(error),
    }
}

async fn session_bindings(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProductQuery>, QueryRejection>,
) -> Response {
    let Some(identity) = state.auth.identify(&headers) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if identity.bypass || !identity.is_service {
        return forbidden();
    }
    let Query(query) = match query {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let Some(product) = query.product.filter(|product| !product.trim().is_empty()) else {
        return bad_request_text("product is required");
    };
    if product != identity.product {
        return forbidden();
    }
    match state.services.queries.session_bindings(&product).await {
        Ok(views) => Json(views).into_response(),
        Err(error) => internal(error),
    }
}

fn open_subject(state: &AppState, headers: &HeaderMap) -> String {
    state
        .auth
        .identify(headers)
        .map(|identity| identity.actor())
        .unwrap_or_default()
}

async fn execute(state: &AppState, command: AgentCommand) -> Response {
    match state.services.commands.execute(command).await {
        Ok(result) if result.success => (StatusCode::OK, Json(result)).into_response(),
        Ok(result) => (StatusCode::BAD_REQUEST, Json(result)).into_response(),
        Err(error) => internal(error),
    }
}

fn forbidden() -> Response {
    problem_details(StatusCode::FORBIDDEN, "Forbidden", "15.5.4")
}
fn not_found() -> Response {
    problem_details(StatusCode::NOT_FOUND, "Not Found", "15.5.5")
}
fn problem_details(status: StatusCode, title: &str, section: &str) -> Response {
    let trace = format!(
        "00-{}-{}-00",
        uuid::Uuid::new_v4().simple(),
        &uuid::Uuid::new_v4().simple().to_string()[..16]
    );
    let mut response = Json(serde_json::json!({
        "type": format!("https://tools.ietf.org/html/rfc9110#section-{section}"),
        "title": title, "status": status.as_u16(), "traceId": trace,
    }))
    .into_response();
    *response.status_mut() = status;
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/problem+json"),
    );
    response
}
fn bad_request_text(message: &str) -> Response {
    (StatusCode::BAD_REQUEST, message.to_owned()).into_response()
}
fn internal(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "Agents request failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

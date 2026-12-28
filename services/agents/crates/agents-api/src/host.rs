use std::{sync::Arc, time::Duration};

use agents_application::{
    AgentCommand, AgentRegistrationOutcome, AgentServices, DeregisterCommand, RegisterCommand,
    RemoveCommand,
};
use agents_domain::AgentsContractMode;
use agents_storage::{PostgresAgentsStore, RegistryStoredEvent};
use axum::{
    body::Body,
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use dtf_seedworks::RepositoryError;

use crate::{
    AgentCommandRequest, AgentsAuth, AgentsMetrics, ProductQuery, ProductRoleQuery,
    RegisterRequest, RegisterResponse, SessionAccess,
};

#[derive(Clone)]
struct AppState {
    services: AgentServices,
    auth: AgentsAuth,
    session_access: Option<SessionAccess>,
}

pub async fn build_postgres_app(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AgentsAuth,
) -> Result<Router, RepositoryError> {
    let mode = AgentsContractMode::from_env()
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;
    build_postgres_app_with_mode(command_pool, read_pool, auth, mode).await
}

pub async fn build_postgres_app_with_mode(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AgentsAuth,
    mode: AgentsContractMode,
) -> Result<Router, RepositoryError> {
    let services = build_services_with_mode(command_pool, read_pool, mode).await?;
    build_app(services, auth)
}

pub async fn build_services(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
) -> Result<AgentServices, RepositoryError> {
    AgentServices::build(Arc::new(PostgresAgentsStore::new(command_pool, read_pool))).await
}

pub async fn build_services_with_mode(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    mode: AgentsContractMode,
) -> Result<AgentServices, RepositoryError> {
    AgentServices::build_with_mode(
        Arc::new(PostgresAgentsStore::new(command_pool, read_pool)),
        mode,
    )
    .await
}

pub fn build_app(services: AgentServices, auth: AgentsAuth) -> Result<Router, RepositoryError> {
    build_app_with_session_access(services, auth, None)
}

pub fn build_app_with_session_access(
    services: AgentServices,
    auth: AgentsAuth,
    session_access: Option<SessionAccess>,
) -> Result<Router, RepositoryError> {
    let metrics =
        AgentsMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let state = AppState {
        services,
        auth,
        session_access,
    };
    let api = Router::new()
        .route("/agents/register", post(register))
        .route("/agents/deregister", post(deregister))
        .route("/agents/remove", post(remove))
        .route("/agents/resolve", get(resolve))
        .route("/agents/current-session", get(current_session))
        .route("/agents", get(list))
        .route("/agents/session-bindings", get(session_bindings))
        .route("/notifications/stream", get(notifications))
        .route(
            "/chat.agents.v1.AgentsQueryService/CurrentSession",
            post(disabled_grpc),
        )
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

async fn disabled_grpc(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if state.auth.identify(&headers).is_none() {
        StatusCode::UNAUTHORIZED.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

async fn notifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<ProductQuery>, QueryRejection>,
) -> Response {
    let Query(query) = match query {
        Ok(value) => value,
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let Some(product) = query.product.filter(|product| !product.trim().is_empty()) else {
        return bad_request_text("product: обязателен");
    };
    let can_use = state.auth.identify(&headers).is_some_and(|identity| {
        identity.bypass || identity.is_service || identity.is_lm() || identity.product == product
    });
    if !can_use {
        return StatusCode::FORBIDDEN.into_response();
    }

    // Baseline subscribes before replay, so replay/live duplicates are possible.
    let mut receiver = state.services.registry_hub.subscribe();
    let cursor = match last_event_id(&headers) {
        Ok(cursor) => cursor,
        Err(response) => return response,
    };
    let replay = if let Some(cursor) = cursor {
        match state.services.registry.get(cursor).await {
            Ok(Some(cursor)) => match state
                .services
                .registry
                .replay_after(Some(cursor.sequence), &product)
                .await
            {
                Ok(entries) => entries,
                Err(error) => return internal(error),
            },
            Ok(None) => return resync_required(),
            Err(error) => return internal(error),
        }
    } else {
        Vec::new()
    };
    let heartbeat = heartbeat_interval();
    let stream = async_stream::stream! {
        for entry in replay {
            match registry_frame(&entry) {
                Ok(frame) => yield Ok::<String, std::io::Error>(frame),
                Err(error) => {
                    tracing::error!(%error, "Agents SSE serialization failed");
                    return;
                }
            }
        }
        loop {
            let sleep = tokio::time::sleep(heartbeat);
            tokio::select! {
                _ = sleep => yield Ok(": heartbeat\n\n".to_owned()),
                received = receiver.recv() => match received {
                    Ok(entry) if entry.event.product == product => match registry_frame(&entry) {
                        Ok(frame) => yield Ok(frame),
                        Err(error) => {
                            tracing::error!(%error, "Agents SSE serialization failed");
                            return;
                        }
                    },
                    Ok(_) => {},
                    Err(_) => return,
                }
            }
        }
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache, no-store")
        .header(header::PRAGMA, "no-cache")
        .body(Body::from_stream(stream))
        .unwrap_or_else(internal)
}

fn last_event_id(headers: &HeaderMap) -> Result<Option<uuid::Uuid>, Response> {
    let mut values = headers.get_all("last-event-id").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(resync_required());
    }
    let value = value.to_str().map_err(|_| resync_required())?.trim();
    if value.is_empty() {
        return Ok(None);
    }
    uuid::Uuid::parse_str(value)
        .map(Some)
        .map_err(|_| resync_required())
}

fn resync_required() -> Response {
    (StatusCode::CONFLICT, "Last-Event-ID: resync required").into_response()
}

fn heartbeat_interval() -> Duration {
    std::env::var("Sse__HeartbeatMs")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| *value > 0)
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_millis(15_000))
}

fn registry_frame(entry: &RegistryStoredEvent) -> Result<String, serde_json::Error> {
    let payload = serde_json::to_string(&entry.event)?;
    Ok(format!(
        "id: {}\nevent: {}\ndata: {}\n\n",
        entry.event.event_id, entry.event.event_type, payload
    ))
}

async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<RegisterRequest>, JsonRejection>,
) -> Response {
    let Json(request) = match payload {
        Ok(value) => value,
        Err(error) => return no_store(bad_request_text(&error.body_text())),
    };
    let subject_name = open_subject(&state, &headers);
    let command = RegisterCommand {
        correlation_token: request.correlation_token,
        product: request.product,
        role: request.role,
        session_id: request.session_id,
        subject_name,
        version: 0,
    };
    let response = if let Some(session_name) = request.session_name {
        execute_credential(&state, command, &session_name).await
    } else {
        execute(&state, AgentCommand::Register(command)).await
    };
    no_store(response)
}

async fn execute_credential(
    state: &AppState,
    request: RegisterCommand,
    session_name: &str,
) -> Response {
    let Some(access) = state.session_access.as_ref() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(RegisterResponse::session_access_unavailable()),
        )
            .into_response();
    };
    let binding = match access.resolve(
        session_name,
        &request.product,
        &request.role,
        &request.session_id,
    ) {
        Ok(binding) => binding,
        Err(_) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(RegisterResponse::invalid_mapping()),
            )
                .into_response();
        }
    };
    let request = RegisterCommand {
        product: binding.product,
        role: binding.role,
        ..request
    };
    match state.services.commands.register_with_receipt(request).await {
        Ok(AgentRegistrationOutcome::Registered(receipt)) => match access.issue(&receipt) {
            Ok(issued) => (
                StatusCode::OK,
                Json(RegisterResponse::issued(receipt, issued)),
            )
                .into_response(),
            Err(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(RegisterResponse::issuer_unavailable(receipt)),
            )
                .into_response(),
        },
        Ok(AgentRegistrationOutcome::Rejected(result)) => (
            StatusCode::BAD_REQUEST,
            Json(RegisterResponse::rejected(result)),
        )
            .into_response(),
        Ok(AgentRegistrationOutcome::CorrelationConflict(agent_id)) => (
            StatusCode::CONFLICT,
            Json(RegisterResponse::correlation_conflict(agent_id)),
        )
            .into_response(),
        Ok(AgentRegistrationOutcome::Superseded(agent_id)) => (
            StatusCode::CONFLICT,
            Json(RegisterResponse::superseded(agent_id)),
        )
            .into_response(),
        Err(error) => internal(error),
    }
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
    if identity.bypass {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !identity.is_service {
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
fn no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}
fn internal(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "Agents request failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

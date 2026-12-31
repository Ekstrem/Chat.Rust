use std::{sync::Arc, time::Duration};

use agents_application::{
    AgentCommand, AgentServices, DeregisterCommand, RegisterCommand, RemoveCommand,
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
    deep_health::DeepHealth, AgentCommandRequest, AgentsAuth, AgentsMetrics, ProductQuery,
    ProductRoleQuery, RegisterRequest,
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
    let (app, _) = build_postgres_host_with_mode(command_pool, read_pool, auth, mode).await?;
    Ok(app)
}

/// Build the HTTP router and share its initialized services with the optional gRPC server.
pub async fn build_postgres_host_with_mode(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AgentsAuth,
    mode: AgentsContractMode,
) -> Result<(Router, AgentServices), RepositoryError> {
    // Deep health keeps its own handles; the store takes the pools themselves.
    let deep = DeepHealth::default()
        .postgres("postgres_command", command_pool.clone())
        .postgres("postgres_read", read_pool.clone())
        .router();
    let services = build_services_with_mode(command_pool, read_pool, mode).await?;
    let app = build_app(services.clone(), auth)?.merge(deep);
    Ok((app, services))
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
        Err(error) => return bad_request_text(&error.body_text()),
    };
    let actor = state.auth.identify(&headers);
    let subject_name = open_subject(actor, &request.product, &request.role);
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
    let actor = state.auth.identify(&headers);
    let subject_name = open_subject(actor, &request.product, &request.role);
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
        Err(_) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

fn open_subject(identity: Option<crate::AgentsIdentity>, product: &str, role: &str) -> String {
    let Some(identity) = identity else {
        return String::new();
    };
    // v1 rebind and release copy SubjectName into the registry. Only a role
    // acting for itself can be written unqualified in the target product.
    let same_target = identity.product == product && identity.role == role;
    if same_target && !identity.bypass && !identity.is_service {
        identity.role
    } else {
        identity.actor()
    }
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

#[cfg(test)]
mod tests {
    use super::open_subject;
    use crate::AgentsIdentity;

    #[test]
    fn open_subject_only_shortens_the_exact_role_in_its_own_product() {
        let mut id = AgentsIdentity {
            role: "@BE".into(),
            product: "Chat".into(),
            is_service: false,
            bypass: false,
        };
        let subject = |product, role| open_subject(Some(id.clone()), product, role);
        assert_eq!(subject("Chat", "@BE"), "@BE");
        assert_eq!(subject("Chat", "@DO"), "@BE@Chat");
        assert_eq!(subject("Chat", "@be"), "@BE@Chat");
        assert_eq!(subject("Other", "@BE"), "@BE@Chat");
        assert_eq!(id.actor(), "@BE@Chat");
        id.is_service = true;
        assert_eq!(open_subject(Some(id.clone()), "Chat", "@BE"), "@BE@Chat");
        id.is_service = false;
        id.bypass = true;
        assert_eq!(open_subject(Some(id), "Chat", "@BE"), "@LM@Chat");
        assert_eq!(open_subject(None, "Chat", "@BE"), "");
    }
}

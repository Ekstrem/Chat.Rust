use std::sync::Arc;

use access_control_application::{
    AccessCommand, AccessControlServices, AccessGrantCommand, AccessRevokeCommand,
    DelegateTopicCommand, RevokeDelegationCommand, SetManagersCommand, VerdictInput,
};
use access_control_domain::{AccessControl, Throttle};
use access_control_domain_services::AggregateProvider;
use access_control_storage::PostgresAccessControlStore;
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
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{EventBusConsumer, RepositoryError};

use crate::{
    deep_health::DeepHealth, AccessAuth, AccessGrantRequest, AccessIdentity, AccessMetrics,
    DelegateRequest, ProductRoleQuery, RevokeDelegationRequest, SetManagersRequest,
    ThrottleRequest, VerdictRequest,
};

#[derive(Clone)]
struct AppState {
    services: AccessControlServices,
    auth: AccessAuth,
}

pub async fn build_postgres_app(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AccessAuth,
) -> Result<Router, RepositoryError> {
    // Deep health keeps its own handles; the store takes the pools themselves.
    let deep = DeepHealth::default()
        .postgres("postgres_command", command_pool.clone())
        .postgres("postgres_read", read_pool.clone())
        .router();
    let services = build_services(command_pool, read_pool).await?;
    build_app(services, auth).map(|router| router.merge(deep))
}

pub async fn build_services(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
) -> Result<AccessControlServices, RepositoryError> {
    let store = PostgresAccessControlStore::new(command_pool, read_pool);
    store.migrate().await?;
    let bus = Arc::new(InMemoryEventBus::<AccessControl>::new());
    bus.subscribe(Arc::new(store.durable_handler()))
        .await
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;
    bus.subscribe(Arc::new(store.projection_handler()))
        .await
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let provider = Arc::new(AggregateProvider::new(store.repository(), bus));
    let services = AccessControlServices::new(
        provider,
        store.repository(),
        Arc::new(store.read_store().clone()),
    );
    Ok(services)
}

pub fn build_app(
    services: AccessControlServices,
    auth: AccessAuth,
) -> Result<Router, RepositoryError> {
    let metrics =
        AccessMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let state = AppState { services, auth };
    let api = Router::new()
        .route("/access/write/grant", post(grant_write))
        .route("/access/write/revoke", post(revoke_write))
        .route("/access/read/grant", post(grant_read))
        .route("/access/read/revoke", post(revoke_read))
        .route("/access/delegations", post(delegate))
        .route("/access/delegations/revoke", post(revoke_delegation))
        .route("/access/managers", post(set_managers))
        .route("/access/rights", get(rights))
        .route("/access/delegations", get(delegations))
        .route("/access/can-write", get(can_write))
        .route("/access/can-read", get(can_read))
        .route("/hc", get(|| async { "ok" }))
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .with_state(state);
    let scrape = Router::new()
        .route("/metrics", get(AccessMetrics::scrape))
        .with_state(metrics.clone());
    Ok(api.merge(scrape).layer(middleware::from_fn_with_state(
        metrics,
        AccessMetrics::observe_http,
    )))
}

async fn grant_write(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
) -> Response {
    grant(state, headers, payload, true).await
}

async fn grant_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
) -> Response {
    grant(state, headers, payload, false).await
}

async fn revoke_write(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
) -> Response {
    revoke(state, headers, payload, true).await
}

async fn revoke_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
) -> Response {
    revoke(state, headers, payload, false).await
}

async fn grant(
    state: AppState,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
    write: bool,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    if !can_manage(
        &state,
        &identity,
        &request.subject_product,
        &request.subject_role,
    )
    .await
    {
        return forbidden();
    }
    let command = AccessGrantCommand {
        correlation_token: request.correlation_token,
        subject_product: request.subject_product,
        subject_role: request.subject_role,
        target: request.target,
        expires_at: request.expires_at,
        throttle: request.throttle.map(map_throttle),
        subject_name: identity.actor(),
        version: 0,
    };
    execute(
        &state,
        if write {
            AccessCommand::GrantWrite(command)
        } else {
            AccessCommand::GrantRead(command)
        },
    )
    .await
}

async fn revoke(
    state: AppState,
    headers: HeaderMap,
    payload: Result<Json<AccessGrantRequest>, JsonRejection>,
    write: bool,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    if !can_manage(
        &state,
        &identity,
        &request.subject_product,
        &request.subject_role,
    )
    .await
    {
        return forbidden();
    }
    let command = AccessRevokeCommand {
        correlation_token: request.correlation_token,
        subject_product: request.subject_product,
        subject_role: request.subject_role,
        target: request.target,
        subject_name: identity.actor(),
        version: 0,
    };
    execute(
        &state,
        if write {
            AccessCommand::RevokeWrite(command)
        } else {
            AccessCommand::RevokeRead(command)
        },
    )
    .await
}

async fn delegate(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<DelegateRequest>, JsonRejection>,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    execute(
        &state,
        AccessCommand::DelegateTopic(DelegateTopicCommand {
            correlation_token: request.correlation_token,
            delegate: request.delegate,
            topic_kind: request.topic_kind,
            topic_id: request.topic_id,
            topic_product: request.topic_product,
            expires_at: request.expires_at,
            subject_name: identity.actor(),
            version: 0,
        }),
    )
    .await
}

async fn revoke_delegation(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<RevokeDelegationRequest>, JsonRejection>,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    execute(
        &state,
        AccessCommand::RevokeDelegation(RevokeDelegationCommand {
            correlation_token: request.correlation_token,
            delegate: request.delegate,
            topic_kind: request.topic_kind,
            topic_id: request.topic_id,
            topic_product: request.topic_product,
            expires_at: 0,
            subject_name: identity.actor(),
            version: 0,
        }),
    )
    .await
}

async fn set_managers(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<SetManagersRequest>, JsonRejection>,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    if !identity.bypass && !identity.is_owner() {
        return forbidden();
    }
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    execute(
        &state,
        AccessCommand::SetManagers(SetManagersCommand {
            correlation_token: request.correlation_token,
            subject_product: request.subject_product,
            subject_role: request.subject_role,
            managers: request.managers,
            subject_name: identity.actor(),
            version: 0,
        }),
    )
    .await
}

async fn rights(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<ProductRoleQuery>, QueryRejection>,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    if !can_view(&state, &identity, &params.product, &params.role).await {
        return forbidden();
    }
    match state
        .services
        .queries
        .rights(&params.product, &params.role)
        .await
    {
        Ok(Some(view)) => Json(view).into_response(),
        Ok(None) => not_found(),
        Err(error) => internal(error),
    }
}

async fn delegations(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<ProductRoleQuery>, QueryRejection>,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    if !can_view(&state, &identity, &params.product, &params.role).await {
        return forbidden();
    }
    match state
        .services
        .queries
        .delegations(&params.product, &params.role)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => internal(error),
    }
}

async fn can_write(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
) -> Response {
    verdict(state, headers, params, true).await
}

async fn can_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
) -> Response {
    verdict(state, headers, params, false).await
}

async fn verdict(
    state: AppState,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
    write: bool,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    if !can_view(&state, &identity, &params.product, &params.role).await {
        return forbidden();
    }
    let input = VerdictInput {
        write,
        product: &params.product,
        role: &params.role,
        target: &params.target,
        topic_kind: params.topic_kind,
        topic_id: params.topic_id.as_deref(),
        topic_product: params.topic_product.as_deref(),
        current_hour_count: params.current_hour_count,
        current_window_count: params.current_window_count,
        now: params.now,
    };
    let result = if write {
        state.services.queries.can_write(input).await
    } else {
        state.services.queries.can_read(input).await
    };
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => internal(error),
    }
}

fn identify(state: &AppState, headers: &HeaderMap) -> Result<AccessIdentity, Response> {
    state
        .auth
        .identify(headers)
        .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())
}

async fn can_view(state: &AppState, identity: &AccessIdentity, product: &str, role: &str) -> bool {
    identity.bypass
        || identity.is_service
        || identity.is_same_agent(product, role)
        || can_manage(state, identity, product, role).await
}

async fn can_manage(
    state: &AppState,
    identity: &AccessIdentity,
    product: &str,
    role: &str,
) -> bool {
    if identity.bypass || identity.is_owner() {
        return true;
    }
    if identity.is_lm() && identity.product == product {
        return true;
    }
    let Ok(rights) = state.services.queries.rights(product, role).await else {
        return false;
    };
    let Some(rights) = rights else {
        return false;
    };
    rights
        .managers
        .iter()
        .any(|manager| manager == &identity.actor())
        || (!identity.is_lm()
            && rights
                .managers
                .iter()
                .any(|manager| manager == &identity.role))
}

async fn execute(state: &AppState, command: AccessCommand) -> Response {
    match state.services.commands.execute(command).await {
        Ok(result) if result.success => (StatusCode::OK, Json(result)).into_response(),
        Ok(result) => (StatusCode::BAD_REQUEST, Json(result)).into_response(),
        Err(error) => internal(error),
    }
}

fn map_throttle(request: ThrottleRequest) -> Throttle {
    Throttle::create_instance(
        request.max_per_hour,
        request.max_per_window,
        request.window_ms,
        request.escalation_role,
    )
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
        "title": title,
        "status": status.as_u16(),
        "traceId": trace,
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
    tracing::error!(%error, "AccessControl request failed");
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

use std::sync::Arc;

use access_control_application::{
    AccessCommand, AccessControlQueries, AccessControlServices, AccessGrantCommand,
    AccessRevokeCommand, DelegateTopicCommand, RecipientCanWriteInput, RecipientCanWriteQuery,
    RevokeDelegationCommand, SetManagersCommand, VerdictInput,
};
use access_control_domain::{AccessControl, Throttle};
use access_control_domain_services::AggregateProvider;
use access_control_internal_contracts::VerdictView;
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
    AccessAuth, AccessGrantRequest, AccessIdentity, AccessMetrics, DelegateRequest,
    ProductRoleQuery, RevokeDelegationRequest, SetManagersRequest, ThrottleRequest, VerdictRequest,
};

#[derive(Clone)]
struct AppState {
    services: AccessControlServices,
    auth: AccessAuth,
}

pub const RECIPIENT_CONSISTENCY_HEADER: &str = "x-chat-recipient-consistency";
pub const RECIPIENT_CONSISTENCY_VALUE: &str = "projected";

#[derive(Clone)]
struct VerdictState {
    queries: AccessControlQueries,
    recipient: RecipientCanWriteQuery,
    auth: AccessAuth,
}

pub async fn build_postgres_app(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    auth: AccessAuth,
) -> Result<Router, RepositoryError> {
    let services = build_services(command_pool, read_pool).await?;
    build_app(services, auth)
}

pub async fn build_services(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
) -> Result<AccessControlServices, RepositoryError> {
    let store = Arc::new(PostgresAccessControlStore::new(command_pool, read_pool));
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
        store,
    );
    Ok(services)
}

pub fn build_app(
    services: AccessControlServices,
    auth: AccessAuth,
) -> Result<Router, RepositoryError> {
    let metrics =
        AccessMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let verdicts = build_verdict_app(
        services.queries.clone(),
        services.recipient.clone(),
        auth.clone(),
    );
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
        .route("/hc", get(|| async { "ok" }))
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .with_state(state);
    let scrape = Router::new()
        .route("/metrics", get(AccessMetrics::scrape))
        .with_state(metrics.clone());
    Ok(api
        .merge(verdicts)
        .merge(scrape)
        .layer(middleware::from_fn_with_state(
            metrics,
            AccessMetrics::observe_http,
        )))
}

pub fn build_verdict_app(
    queries: AccessControlQueries,
    recipient: RecipientCanWriteQuery,
    auth: AccessAuth,
) -> Router {
    Router::new()
        .route("/access/can-write", get(can_write))
        .route("/access/can-read", get(can_read))
        .with_state(VerdictState {
            queries,
            recipient,
            auth,
        })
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
    let identity = match identify(&state.auth, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    if !can_manage(
        &state.services.queries,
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
    let identity = match identify(&state.auth, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Json(request) = match payload {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid JSON request"),
    };
    if !can_manage(
        &state.services.queries,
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
    let identity = match identify(&state.auth, &headers) {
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
    let identity = match identify(&state.auth, &headers) {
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
    let identity = match identify(&state.auth, &headers) {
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
    let identity = match identify(&state.auth, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    if !can_view(
        &state.services.queries,
        &identity,
        &params.product,
        &params.role,
    )
    .await
    {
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
    let identity = match identify(&state.auth, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    if !can_view(
        &state.services.queries,
        &identity,
        &params.product,
        &params.role,
    )
    .await
    {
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
    State(state): State<VerdictState>,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
) -> Response {
    verdict(state, headers, params, true).await
}

async fn can_read(
    State(state): State<VerdictState>,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
) -> Response {
    verdict(state, headers, params, false).await
}

async fn verdict(
    state: VerdictState,
    headers: HeaderMap,
    params: Result<Query<VerdictRequest>, QueryRejection>,
    write: bool,
) -> Response {
    let identity = match identify(&state.auth, &headers) {
        Ok(value) => value,
        Err(response) => return response,
    };
    let Query(params) = match params {
        Ok(value) => value,
        Err(_) => return bad_request_text("invalid query"),
    };
    let consistency = params.consistency.as_deref().unwrap_or_default();
    if !consistency.is_empty() && !(write && consistency == "recipient-preflight") {
        return bad_request_text("invalid consistency");
    }
    if !consistency.is_empty() && params.has_recipient_preflight_extras() {
        return bad_request_text("invalid recipient-preflight query");
    }
    if !can_view(&state.queries, &identity, &params.product, &params.role).await {
        return forbidden();
    }
    if consistency == "recipient-preflight" {
        return match state
            .recipient
            .can_write(RecipientCanWriteInput {
                product: &params.product,
                role: &params.role,
                target: &params.target,
            })
            .await
        {
            Ok(view) => projected_verdict(view),
            Err(error) => unavailable(error),
        };
    }
    let input = VerdictInput {
        write,
        product: &params.product,
        role: &params.role,
        target: &params.target,
        topic_kind: params.topic_kind,
        topic_id: params.topic_id.as_deref(),
        topic_product: params.topic_product.as_deref(),
        current_hour_count: params.current_hour_count.unwrap_or_default(),
        current_window_count: params.current_window_count.unwrap_or_default(),
        now: params.now.unwrap_or_default(),
    };
    let result = if write {
        state.queries.can_write(input).await
    } else {
        state.queries.can_read(input).await
    };
    match result {
        Ok(view) => Json(view).into_response(),
        Err(error) => internal(error),
    }
}

fn identify(auth: &AccessAuth, headers: &HeaderMap) -> Result<AccessIdentity, Response> {
    auth.identify(headers)
        .ok_or_else(|| StatusCode::UNAUTHORIZED.into_response())
}

async fn can_view(
    queries: &AccessControlQueries,
    identity: &AccessIdentity,
    product: &str,
    role: &str,
) -> bool {
    identity.bypass
        || identity.is_service
        || identity.is_same_agent(product, role)
        || can_manage(queries, identity, product, role).await
}

async fn can_manage(
    queries: &AccessControlQueries,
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
    let Ok(rights) = queries.rights(product, role).await else {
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

fn projected_verdict(view: VerdictView) -> Response {
    let mut response = Json(view).into_response();
    response.headers_mut().insert(
        RECIPIENT_CONSISTENCY_HEADER,
        axum::http::HeaderValue::from_static(RECIPIENT_CONSISTENCY_VALUE),
    );
    response
}

fn unavailable(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "AccessControl recipient-preflight failed");
    problem_details(
        StatusCode::SERVICE_UNAVAILABLE,
        "Service Unavailable",
        "15.6.6",
    )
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

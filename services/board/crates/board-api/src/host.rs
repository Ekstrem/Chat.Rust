use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use board_contracts::{BoardCursorCodec, BoardOptions};
use board_indexer::{poll_once, BoardIndexer};
use board_storage::{BoardError, BoardStore};
use serde::Deserialize;

use crate::{
    deep_health::DeepHealth,
    jwt::{Identity, JwtVerifier},
};

#[derive(Clone)]
struct AppState {
    store: BoardStore,
    options: BoardOptions,
    codec: BoardCursorCodec,
    jwt: JwtVerifier,
}

pub fn build_app(
    store: BoardStore,
    options: BoardOptions,
    signing_key: &str,
) -> Result<Router, String> {
    let state = AppState {
        store,
        options: options.clone(),
        codec: BoardCursorCodec::new(signing_key).map_err(|error| error.to_string())?,
        jwt: JwtVerifier::new(signing_key)?,
    };
    // Deep health probes the read store and every configured Git source exactly as the poller reads it.
    let mut deep = DeepHealth::default().postgres("postgres", state.store.pool().clone());
    for (product, project) in &options.projects {
        deep = deep.git(
            format!("git_{product}"),
            project.repository_path.clone(),
            project.branch.clone(),
        );
    }
    Ok(Router::new()
        .route("/api/boards/{product}/cards", get(cards))
        .route("/api/boards/{product}/my-actions", get(my_actions))
        .route("/api/boards/{product}/cards/{card_id}", get(card))
        .route("/hc", get(|| async { "Healthy" }))
        .route(
            "/health",
            get(|| async { Json(serde_json::json!({"status":"ok"})) }),
        )
        .with_state(state)
        .merge(deep.router()))
}

#[derive(Debug, Deserialize)]
struct CardsQuery {
    status: Option<String>,
    #[serde(default = "default_limit")]
    limit: i32,
    cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ActionsQuery {
    #[serde(default = "default_limit")]
    limit: i32,
    cursor: Option<String>,
}

fn default_limit() -> i32 {
    50
}

async fn cards(
    State(state): State<AppState>,
    Path(product): Path<String>,
    Query(query): Query<CardsQuery>,
    headers: HeaderMap,
) -> Response {
    list(
        state,
        product,
        query.status,
        query.limit,
        query.cursor,
        false,
        headers,
    )
    .await
}

async fn my_actions(
    State(state): State<AppState>,
    Path(product): Path<String>,
    Query(query): Query<ActionsQuery>,
    headers: HeaderMap,
) -> Response {
    list(
        state,
        product,
        None,
        query.limit,
        query.cursor,
        true,
        headers,
    )
    .await
}

async fn list(
    state: AppState,
    product: String,
    status: Option<String>,
    limit: i32,
    cursor: Option<String>,
    my_actions: bool,
    headers: HeaderMap,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    let Some(role) = authorized_role(&state, &product, &identity) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let subject = format!("{product}|{role}|{}", identity.kind.unwrap_or_default());
    match state
        .store
        .list(
            &product,
            &subject,
            &role,
            status.as_deref(),
            limit,
            cursor.as_deref(),
            my_actions,
            &state.codec,
            state.options.max_age_seconds,
        )
        .await
    {
        Ok(result) => Json(result).into_response(),
        Err(error) => board_error(error),
    }
}

async fn card(
    State(state): State<AppState>,
    Path((product, card_id)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let identity = match identify(&state, &headers) {
        Ok(identity) => identity,
        Err(response) => return response,
    };
    if authorized_role(&state, &product, &identity).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state
        .store
        .card(&product, &card_id, state.options.max_age_seconds)
        .await
    {
        Ok(Some(result)) => Json(result).into_response(),
        Ok(None) => not_found(),
        Err(error) => board_error(error),
    }
}

fn identify(state: &AppState, headers: &HeaderMap) -> Result<Identity, Response> {
    let authorization = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok());
    state.jwt.identify(authorization).map_err(|_| {
        let mut response = StatusCode::UNAUTHORIZED.into_response();
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Bearer"),
        );
        response
    })
}

fn authorized_role(state: &AppState, product: &str, identity: &Identity) -> Option<String> {
    let role = identity
        .role
        .as_ref()
        .filter(|role| !role.trim().is_empty())?;
    if !state.options.projects.contains_key(product) || identity.product.as_deref() != Some(product)
    {
        return None;
    }
    Some(role.clone())
}

fn board_error(error: BoardError) -> Response {
    match error {
        BoardError::NotBuilt => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"error":"snapshot not built"})),
        )
            .into_response(),
        BoardError::CursorConflict => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({"error":"snapshot changed; reread list"})),
        )
            .into_response(),
        BoardError::BadRequest(message) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error":message})),
        )
            .into_response(),
        other => {
            tracing::warn!(error = %other, "Board query failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn not_found() -> Response {
    let mut response = (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({
            "type": "https://tools.ietf.org/html/rfc9110#section-15.5.5",
            "title": "Not Found", "status": 404,
        })),
    )
        .into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/problem+json"),
    );
    response
}

pub fn spawn_poller(store: BoardStore, options: BoardOptions) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let indexer = BoardIndexer::default();
        let seconds = options.poll_seconds.max(1) as u64;
        loop {
            for (product, result) in poll_once(&indexer, &store, &options).await {
                if let Err(error) = result {
                    tracing::warn!(product, error = %error, "Board snapshot build failed");
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(seconds)).await;
        }
    })
}

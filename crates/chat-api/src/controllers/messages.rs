use std::collections::BTreeMap;

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chat_application::{
    AddAttachmentCommand, ChatOperationResult, ReadMessageCommand, SearchQuery, SendMessageCommand,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{controllers::ApiError, identity::identity, AppState};

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct SendMessageRequest {
    correlation_token: Uuid,
    product: String,
    role: String,
    to: String,
    text: String,
    attachments: Option<Vec<Uuid>>,
    reply_to: Option<Uuid>,
    extended_fields: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct AddAttachmentRequest {
    correlation_token: Uuid,
    attachment_id: Uuid,
    role: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct ReadMessageRequest {
    correlation_token: Uuid,
    addressee: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InboxParams {
    role: Option<String>,
    product: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct RecentParams {
    since: i64,
    limit: Option<i32>,
    product: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchParams {
    text: Option<String>,
    to: Option<String>,
    from: Option<String>,
    product: Option<String>,
    limit: Option<i32>,
    timestamp: Option<i64>,
}

pub(super) async fn send(
    State(state): State<AppState>,
    headers: HeaderMap,
    payload: Result<Json<SendMessageRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Json(request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    identity.require_self(&request.product, &request.role)?;

    let result = state
        .commands
        .send_message(SendMessageCommand {
            correlation_token: request.correlation_token,
            product: request.product,
            role: request.role,
            to: request.to,
            text: request.text,
            attachments: request.attachments,
            reply_to: request.reply_to,
            extended_fields: request.extended_fields,
        })
        .await;
    state.bus.wait_for_idle().await;

    result
        .map(command_response)
        .map_err(|error| ApiError::command_internal(error, request.correlation_token))
}

pub(super) async fn add_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<Uuid>,
    payload: Result<Json<AddAttachmentRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Json(request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    identity.require_self("", &request.role)?;

    let result = state
        .commands
        .add_attachment(AddAttachmentCommand {
            correlation_token: request.correlation_token,
            message_id,
            attachment_id: request.attachment_id,
            role: request.role,
        })
        .await;
    state.bus.wait_for_idle().await;

    result
        .map(command_response)
        .map_err(|error| ApiError::command_internal(error, request.correlation_token))
}

pub(super) async fn read_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<Uuid>,
    payload: Result<Json<ReadMessageRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Json(request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    let (role, product) = reader_identity(&request.addressee);
    identity.require_self(product.unwrap_or(""), role)?;

    let result = state
        .commands
        .read_message(ReadMessageCommand {
            correlation_token: request.correlation_token,
            message_id,
            addressee: request.addressee,
        })
        .await;
    state.bus.wait_for_idle().await;

    result
        .map(command_response)
        .map_err(|error| ApiError::command_internal(error, request.correlation_token))
}

pub(super) async fn inbox(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<InboxParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    let role = required(params.role, "role")?;
    let product = required(params.product, "product")?;
    identity.require_self(&product, &role)?;

    let view = state
        .queries
        .read_inbox(&role, Some(&product))
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(view)).into_response())
}

pub(super) async fn read_cursor(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<InboxParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    let role = required(params.role, "role")?;
    let product = required(params.product, "product")?;
    identity.require_self(&product, &role)?;

    let view = state
        .queries
        .read_cursor(&role, &product)
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(view)).into_response())
}

pub(super) async fn recent(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<RecentParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    identity.require_product(params.product.as_deref())?;
    let product = identity.effective_product(params.product);
    let view = state
        .queries
        .recent(
            params.since,
            params.limit.unwrap_or(200),
            product.as_deref(),
        )
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(view)).into_response())
}

pub(super) async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<SearchParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    identity.require_product(params.product.as_deref())?;
    let query = SearchQuery {
        text: params.text,
        to: params.to,
        from: params.from,
        product: identity.effective_product(params.product),
        limit: params.limit.unwrap_or(100),
        timestamp: params.timestamp,
    };
    let view = state
        .queries
        .search(&query)
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(view)).into_response())
}

pub(super) async fn last_timestamp(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    identity(&state, &headers)?;
    let timestamp = state
        .queries
        .last_timestamp()
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(timestamp)).into_response())
}

fn command_response(result: ChatOperationResult) -> Response {
    let status = if result.success {
        StatusCode::OK
    } else if result.is_not_found {
        StatusCode::NOT_FOUND
    } else {
        StatusCode::BAD_REQUEST
    };
    (status, Json(result)).into_response()
}

fn empty_correlation_token_response() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ChatOperationResult::fail([
            "correlationToken: обязателен и не может быть пустым".to_owned(),
        ])),
    )
        .into_response()
}

fn required(value: Option<String>, name: &str) -> Result<String, ApiError> {
    match value {
        Some(value) if !value.trim().is_empty() => Ok(value),
        _ => Err(ApiError::bad_request(format!(
            "{name}: обязателен и не может быть пустым"
        ))),
    }
}

fn reader_identity(addressee: &str) -> (&str, Option<&str>) {
    match addressee.rfind('@') {
        Some(separator) if separator > 0 => {
            (&addressee[..separator], Some(&addressee[separator + 1..]))
        }
        _ => (addressee, None),
    }
}

fn json_error(error: JsonRejection) -> ApiError {
    ApiError::bad_request(format!("json: {error}"))
}

fn query_error(error: QueryRejection) -> ApiError {
    ApiError::bad_request(format!("query: {error}"))
}

use std::{collections::BTreeMap, future::Future, time::Instant};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use messages_application::{
    prepare_recipients, require_write_verdicts, AddAttachmentCommand, ApplicationError,
    ChatOperationResult, ReadMessageCommand, SearchQuery, SendMessageCommand,
};
use messages_domain::MessageText;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    controllers::ApiError,
    identity::{identity, AuthPolicy, ChatIdentity},
    AppState, QueryState,
};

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
    let identity = identity(&state.auth, &headers)?;
    let Json(mut request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    let budget = matches!(&state.auth, AuthPolicy::Budget(_));
    if budget {
        // Match .NET's transport boundary: the authentication middleware and
        // correlation-token check come first, but malformed text must not
        // result in any AccessControl request or Event Store lookup.
        if let Some(reason) = invalid_text_encoding_reason(&request.text) {
            return Ok(command_response(ChatOperationResult::fail([
                reason.to_owned()
            ])));
        }
    }
    identity.require_self(&request.product, &request.role)?;
    if budget {
        let recipients = prepare_recipients(&request.to, &request.product).map_err(|error| {
            ApiError::bad_request(format!("to: неверный формат адресата: {error}"))
        })?;
        if let Some(access) = &state.access_verdict {
            require_write_verdicts(
                access.as_ref(),
                identity.product(),
                identity.role(),
                &recipients,
            )
            .await
            .map_err(ApiError::write_denied)?;
            request.role = identity.role().to_owned();
        }
        request.to = recipients.address;
    }

    finish_command(
        &state,
        "SendMessage",
        request.correlation_token,
        state.commands.send_message(SendMessageCommand {
            correlation_token: request.correlation_token,
            product: request.product,
            role: request.role,
            to: request.to,
            text: request.text,
            attachments: request.attachments,
            reply_to: request.reply_to,
            extended_fields: request.extended_fields,
        }),
    )
    .await
}

pub(super) async fn add_attachment(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    payload: Result<Json<AddAttachmentRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let message_id = match path {
        Ok(Path(id)) => id,
        Err(error) => return invalid_message_path(&state, &headers, error),
    };
    let identity = identity(&state.auth, &headers)?;
    let Json(request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    identity.require_self("", &request.role)?;
    let role = if state.access_verdict.is_some() {
        identity.role().to_owned()
    } else {
        request.role
    };

    finish_command(
        &state,
        "AddAttachment",
        request.correlation_token,
        state.commands.add_attachment(AddAttachmentCommand {
            correlation_token: request.correlation_token,
            message_id,
            attachment_id: request.attachment_id,
            role,
        }),
    )
    .await
}

pub(super) async fn read_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    payload: Result<Json<ReadMessageRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let message_id = match path {
        Ok(Path(id)) => id,
        Err(error) => return invalid_message_path(&state, &headers, error),
    };
    let identity = identity(&state.auth, &headers)?;
    let Json(request) = payload.map_err(json_error)?;
    if request.correlation_token.is_nil() {
        return Ok(empty_correlation_token_response());
    }
    let (role, product) = reader_identity(&request.addressee);
    identity.require_self(product.unwrap_or(""), role)?;
    let verified = state.access_verdict.is_some();
    let addressee = if verified {
        if product.is_some_and(|value| value.trim().is_empty()) {
            return Err(ApiError::bad_request(
                "addressee: product не может быть пустым",
            ));
        }
        format!("{}@{}", identity.role(), identity.product())
    } else {
        request.addressee
    };

    finish_command(
        &state,
        "ReadMessage",
        request.correlation_token,
        state.commands.read_message_as(
            ReadMessageCommand {
                correlation_token: request.correlation_token,
                message_id,
                addressee,
            },
            verified.then(|| identity.role()),
        ),
    )
    .await
}

pub(super) async fn inbox(
    State(state): State<AppState>,
    headers: HeaderMap,
    params: Result<Query<InboxParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state.auth, &headers)?;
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
    State(state): State<QueryState>,
    headers: HeaderMap,
    params: Result<Query<InboxParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state.auth, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    let role = required(params.role, "role")?;
    let product = required(params.product, "product")?;
    if !identity.is_service() {
        identity.require_self(&product, &role)?;
    }

    let view = state
        .queries
        .read_cursor(&role, &product)
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(view)).into_response())
}

pub(super) async fn recent(
    State(state): State<QueryState>,
    headers: HeaderMap,
    params: Result<Query<RecentParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state.auth, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    // ASP.NET query binding converts whitespace-only strings to null. Apply
    // this before authorization/defaulting so that service/LM reads stay
    // unscoped, while an agent still defaults to its verified product.
    let product = match &state.auth {
        AuthPolicy::Budget(_) => params.product.filter(|value| !value.trim().is_empty()),
        AuthPolicy::LegacyHeaders { .. } => params.product,
    };
    require_product(&state, &identity, product.as_deref()).await?;
    let product = identity.effective_product(product);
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
    State(state): State<QueryState>,
    headers: HeaderMap,
    params: Result<Query<SearchParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state.auth, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    require_product(&state, &identity, params.product.as_deref()).await?;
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
    State(state): State<QueryState>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    identity(&state.auth, &headers)?;
    let timestamp = state
        .queries
        .last_timestamp()
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(timestamp)).into_response())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ScanSecretsParams {
    product: Option<String>,
    since: Option<i64>,
    role: Option<String>,
    limit: Option<i32>,
}

pub(super) async fn scan_secrets(
    State(state): State<QueryState>,
    headers: HeaderMap,
    params: Result<Query<ScanSecretsParams>, QueryRejection>,
) -> Result<Response, ApiError> {
    let identity = identity(&state.auth, &headers)?;
    let Query(params) = params.map_err(query_error)?;
    require_product(&state, &identity, params.product.as_deref()).await?;
    let report = state
        .queries
        .scan_secrets(
            identity.effective_product(params.product),
            params.since,
            params.role,
            params.limit.unwrap_or(1000),
        )
        .await
        .map_err(ApiError::internal)?;
    Ok((StatusCode::OK, Json(report)).into_response())
}

fn invalid_message_path(
    state: &AppState,
    headers: &HeaderMap,
    error: PathRejection,
) -> Result<Response, ApiError> {
    if matches!(&state.auth, AuthPolicy::LegacyHeaders { .. }) {
        return Ok(error.into_response());
    }
    // .NET applies authentication even before rejecting a constrained GUID route.
    identity(&state.auth, headers)?;
    Ok(StatusCode::NOT_FOUND.into_response())
}

async fn require_product(
    state: &QueryState,
    identity: &ChatIdentity,
    product: Option<&str>,
) -> Result<(), ApiError> {
    if identity.require_product(product).is_ok() {
        return Ok(());
    }
    let (Some(access), Some(product)) = (&state.access_verdict, product) else {
        return identity.require_product(product);
    };
    let verdict = access
        .can_read(identity.product(), identity.role(), product)
        .await;
    if verdict.allowed {
        Ok(())
    } else {
        Err(ApiError::forbidden(verdict.reason))
    }
}

async fn finish_command(
    state: &AppState,
    operation: &'static str,
    correlation_id: Uuid,
    completion: impl Future<Output = Result<ChatOperationResult, ApplicationError>>,
) -> Result<Response, ApiError> {
    let started = tracing::enabled!(target: "chat_perf", tracing::Level::DEBUG).then(Instant::now);
    let result = completion.await;
    let completed = started.map(|clock| clock.elapsed());
    // Preserve the Single HTTP read-after-write contract. This is a shared
    // barrier, not the duration of this command's own projection.
    if let Some(bus) = &state.single_projection_barrier {
        bus.wait_for_idle().await;
    }
    if let Some((started, completed)) = started.zip(completed) {
        tracing::debug!(
            target: "chat_perf",
            stage = "http_command",
            operation,
            %correlation_id,
            application_ms = completed.as_secs_f64() * 1_000.0,
            shared_projection_wait_ms = if state.single_projection_barrier.is_some() {
                started.elapsed().saturating_sub(completed).as_secs_f64() * 1_000.0
            } else {
                0.0
            },
            success = result.as_ref().is_ok_and(|value| value.success),
            "Messages benchmark timing"
        );
    }
    result
        .map(|result| {
            let mut response = command_response(result);
            response.headers_mut().insert(
                "x-correlation-id",
                correlation_id
                    .to_string()
                    .parse()
                    .expect("UUID is a valid header value"),
            );
            response
        })
        .map_err(|error| ApiError::command_internal(error, correlation_id))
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

fn invalid_text_encoding_reason(text: &str) -> Option<&'static str> {
    if text.contains('\u{fffd}') {
        Some("text: невалидный UTF-8 (обнаружен U+FFFD)")
    } else if MessageText::contains_disallowed_controls(text) {
        Some(MessageText::DISALLOWED_CONTROL_REASON)
    } else {
        // Malformed UTF-8 bytes and unpaired JSON surrogates have already
        // been rejected by Axum's JSON extractor; Rust strings are UTF-8.
        None
    }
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

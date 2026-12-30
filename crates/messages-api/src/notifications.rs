//! Budget CQRS notification stream over the durable, sender-product scoped log.

use std::{
    convert::Infallible,
    future::Future,
    num::NonZeroUsize,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Duration,
};

use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
};
use dtf_seedworks::RepositoryError;
use messages_storage::IntegrationEventLog;
use serde::Deserialize;
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore};
use tokio_stream::Stream;
use uuid::Uuid;

use crate::{controllers::ApiError, identity::identity, metrics::MessagesMetrics, QueryState};

const DEFAULT_HEARTBEAT: Duration = Duration::from_secs(15);
const DEFAULT_MAX_STREAMS: usize = 128;
const BATCH_SIZE: u32 = 64;
const BUFFER_SIZE: usize = 8;
const IDLE_POLL: Duration = Duration::from_millis(250);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct NotificationService {
    log: IntegrationEventLog,
    metrics: MessagesMetrics,
    heartbeat: Duration,
    slots: Arc<Semaphore>,
    shutdown: watch::Sender<bool>,
}

impl NotificationService {
    pub(crate) fn new(log: IntegrationEventLog, metrics: MessagesMetrics) -> Self {
        let (shutdown, _) = watch::channel(false);
        Self {
            log,
            metrics,
            heartbeat: DEFAULT_HEARTBEAT,
            slots: Arc::new(Semaphore::new(DEFAULT_MAX_STREAMS)),
            shutdown,
        }
    }

    pub(crate) fn metrics(&self) -> &MessagesMetrics {
        &self.metrics
    }

    /// Defaults to 15 seconds of idle time. Zero disables the SSE heartbeat.
    pub(crate) fn with_heartbeat(mut self, heartbeat: Duration) -> Self {
        self.heartbeat = heartbeat;
        self
    }

    /// Configure before sharing the service across the application.
    pub(crate) fn with_max_streams(mut self, max_streams: NonZeroUsize) -> Self {
        self.slots = Arc::new(Semaphore::new(
            max_streams.get().min(Semaphore::MAX_PERMITS),
        ));
        self
    }

    /// Stop accepting streams and interrupt active readers, including blocked sends.
    pub(crate) fn shutdown(&self) {
        self.shutdown.send_replace(true);
    }

    async fn open(
        &self,
        product: String,
        cursor: Option<ResumeCursor>,
    ) -> Result<Response, StreamError> {
        let slot = self
            .slots
            .clone()
            .try_acquire_owned()
            .map_err(|_| StreamError::Unavailable)?;
        let mut shutdown = self.shutdown.subscribe();
        let sequence = tokio::select! {
            biased;
            _ = wait_for_shutdown(&mut shutdown) => return Err(StreamError::Unavailable),
            result = self.starting_sequence(cursor) => result?,
        };
        let log = self.log.clone();
        let shutdown_signal = self.shutdown.clone();
        let (sender, receiver) = mpsc::channel(BUFFER_SIZE);
        let (done_sender, done) = oneshot::channel();
        tokio::spawn(async move {
            let mut shutdown = shutdown_signal.subscribe();
            tokio::select! {
                biased;
                _ = wait_for_shutdown(&mut shutdown) => {},
                _ = sender.closed() => {},
                () = pump(&log, &product, sequence, &sender) => {},
            }
            // End the body even if the bounded queue still contains frames.
            let _ = done_sender.send(());
        });
        let sse = Sse::new(ClientStream {
            receiver,
            done,
            slot: Some(slot),
            metrics: self.metrics.clone(),
        });
        let mut response = if self.heartbeat.is_zero() {
            sse.into_response()
        } else {
            sse.keep_alive(KeepAlive::new().interval(self.heartbeat).text("heartbeat"))
                .into_response()
        };
        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-store"),
        );
        headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
        headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
        Ok(response)
    }

    async fn starting_sequence(&self, cursor: Option<ResumeCursor>) -> Result<i64, StreamError> {
        if let Some(cursor) = cursor {
            self.log
                .sequence_at(cursor.id)
                .await?
                .ok_or(StreamError::UnknownCursor(cursor.raw))
        } else {
            Ok(self.log.latest_sequence().await?)
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct SubscriptionQuery {
    product: Option<String>,
}

pub(crate) async fn stream(
    State(state): State<QueryState>,
    headers: HeaderMap,
    query: Result<Query<SubscriptionQuery>, QueryRejection>,
) -> Response {
    match open_stream(state, headers, query).await {
        Ok(response) => response,
        Err(error) => error.into_response(),
    }
}

async fn open_stream(
    state: QueryState,
    headers: HeaderMap,
    query: Result<Query<SubscriptionQuery>, QueryRejection>,
) -> Result<Response, StreamError> {
    let identity = identity(&state.auth, &headers).map_err(StreamError::Identity)?;
    let Query(query) =
        query.map_err(|_| StreamError::BadRequest("product: невалидный параметр"))?;
    let product = query
        .product
        .filter(|value| !value.trim().is_empty())
        .ok_or(StreamError::BadRequest("product: обязателен"))?;
    if identity.require_product(Some(&product)).is_err() {
        return Err(StreamError::Forbidden);
    }
    let service = state.notifications.as_ref().ok_or(StreamError::Disabled)?;
    service.open(product, last_event_id(&headers)?).await
}

struct ResumeCursor {
    id: Uuid,
    raw: String,
}

fn last_event_id(headers: &HeaderMap) -> Result<Option<ResumeCursor>, StreamError> {
    const INVALID: StreamError = StreamError::BadRequest("Last-Event-ID: невалидный идентификатор");
    let mut values = headers.get_all("last-event-id").iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(INVALID);
    }
    let raw = value.to_str().map_err(|_| INVALID)?;
    let value = raw.trim();
    if value.is_empty() {
        // Same as the .NET endpoint: a blank cursor starts at the high water.
        return Ok(None);
    }
    let id = Uuid::parse_str(value).map_err(|_| StreamError::UnknownCursor(raw.to_owned()))?;
    Ok(Some(ResumeCursor {
        id,
        raw: raw.to_owned(),
    }))
}

async fn wait_for_shutdown(shutdown: &mut watch::Receiver<bool>) {
    let _ = shutdown.wait_for(|requested| *requested).await;
}

async fn pump(
    log: &IntegrationEventLog,
    product: &str,
    mut sequence: i64,
    sender: &mpsc::Sender<Event>,
) {
    loop {
        // One replay/tail path, so there is no handover gap or replay/live duplication.
        let rows = match log.read_after(product, sequence, BATCH_SIZE).await {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(%error, "Closing Notifications SSE after an integration-log read failure");
                return;
            }
        };
        let full = rows.len() == BATCH_SIZE as usize;
        for row in rows {
            if row.sequence <= sequence || row.payload.event_type.contains(['\n', '\r', '\0']) {
                tracing::warn!(
                    sequence = row.sequence,
                    "Closing Notifications SSE after an invalid log row"
                );
                return;
            }
            let event = match Event::default()
                .id(row.payload.event_id.to_string())
                .event(&row.payload.event_type)
                .json_data(&row.payload)
            {
                Ok(event) => event,
                Err(error) => {
                    tracing::warn!(%error, "Closing Notifications SSE after a payload encoding failure");
                    return;
                }
            };
            match tokio::time::timeout(SEND_TIMEOUT, sender.send(event)).await {
                Ok(Ok(())) => sequence = row.sequence,
                Ok(Err(_)) => return,
                Err(_) => {
                    tracing::debug!(
                        "Closing Notifications SSE after a slow consumer filled the buffer"
                    );
                    return;
                }
            }
        }
        if !full {
            tokio::time::sleep(IDLE_POLL).await;
        }
    }
}

struct ClientStream {
    receiver: mpsc::Receiver<Event>,
    done: oneshot::Receiver<()>,
    slot: Option<OwnedSemaphorePermit>,
    metrics: MessagesMetrics,
}

impl Stream for ClientStream {
    type Item = Result<Event, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.slot.is_none() {
            return Poll::Ready(None);
        }
        if Pin::new(&mut self.done).poll(cx).is_ready() {
            self.receiver.close();
            self.slot = None;
            return Poll::Ready(None);
        }
        match self.receiver.poll_recv(cx) {
            Poll::Ready(Some(event)) => {
                // Count outgoing frames, including replay, not journal rows or heartbeats.
                self.metrics.event_sent();
                Poll::Ready(Some(Ok(event)))
            }
            Poll::Ready(None) => {
                self.slot = None;
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

enum StreamError {
    Identity(ApiError),
    BadRequest(&'static str),
    UnknownCursor(String),
    Forbidden,
    Unavailable,
    Disabled,
    Storage(RepositoryError),
}

impl From<RepositoryError> for StreamError {
    fn from(error: RepositoryError) -> Self {
        Self::Storage(error)
    }
}

impl IntoResponse for StreamError {
    fn into_response(self) -> Response {
        match self {
            Self::Identity(error) => error.into_response(),
            Self::BadRequest(reason) => (StatusCode::BAD_REQUEST, reason).into_response(),
            Self::UnknownCursor(cursor) => (
                StatusCode::BAD_REQUEST,
                format!("Last-Event-ID не найден в durable integration log: {cursor}"),
            )
                .into_response(),
            Self::Forbidden => StatusCode::FORBIDDEN.into_response(),
            Self::Unavailable => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            Self::Disabled => StatusCode::NOT_FOUND.into_response(),
            Self::Storage(error) => {
                let correlation_id = Uuid::new_v4();
                tracing::error!(%correlation_id, %error, "Opening Notifications SSE failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [("x-correlation-id", correlation_id.to_string())],
                )
                    .into_response()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::poll_fn;

    use super::*;

    #[test]
    fn last_event_id_accepts_uuid_and_rejects_malformed_or_ambiguous_values() {
        let mut headers = HeaderMap::new();
        assert!(matches!(last_event_id(&headers), Ok(None)));
        headers.insert("last-event-id", HeaderValue::from_static(""));
        assert!(matches!(last_event_id(&headers), Ok(None)));
        headers.insert("last-event-id", HeaderValue::from_static("not-a-uuid"));
        assert!(matches!(
            last_event_id(&headers),
            Err(StreamError::UnknownCursor(raw)) if raw == "not-a-uuid"
        ));

        let id = Uuid::new_v4();
        let value: HeaderValue = id.to_string().parse().unwrap();
        headers.insert("last-event-id", value.clone());
        assert!(matches!(last_event_id(&headers), Ok(Some(cursor)) if cursor.id == id));
        headers.append("last-event-id", value);
        assert!(matches!(
            last_event_id(&headers),
            Err(StreamError::BadRequest(_))
        ));
    }

    #[tokio::test]
    async fn terminal_signal_closes_the_body_without_draining_a_full_buffer() {
        let (sender, receiver) = mpsc::channel(1);
        sender.try_send(Event::default().data("buffered")).unwrap();
        let (done_sender, done) = oneshot::channel();
        let slots = Arc::new(Semaphore::new(1));
        let mut body = ClientStream {
            receiver,
            done,
            slot: Some(slots.clone().try_acquire_owned().unwrap()),
            metrics: MessagesMetrics::new().unwrap(),
        };
        assert_eq!(slots.available_permits(), 0);
        done_sender.send(()).unwrap();
        assert!(poll_fn(|cx| Pin::new(&mut body).poll_next(cx))
            .await
            .is_none());
        assert!(sender.is_closed());
        assert_eq!(slots.available_permits(), 1);
    }
}

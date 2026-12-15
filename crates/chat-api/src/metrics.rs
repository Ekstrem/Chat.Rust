//! Stable application metrics shared with the .NET Messages scrape contract.
//! Runtime, process and driver-specific .NET metrics are not synthesized.

use axum::{
    extract::State,
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use chat_storage::AddressedIntegrationEvent;
use prometheus::{IntCounter, IntGauge, Opts, Registry, TextEncoder};

use crate::QueryState;

#[derive(Clone)]
pub(crate) struct MessagesMetrics {
    registry: Registry,
    sse_events_sent: IntCounter,
}

impl MessagesMetrics {
    pub(crate) fn new() -> Result<Self, prometheus::Error> {
        let registry = Registry::new();
        let info = IntGauge::with_opts(
            Opts::new(
                "chat_service_info",
                "Идентификатор сервиса для Grafana (label service)",
            )
            .const_label("otel_scope_name", "Chat.Service")
            .const_label("service", "chat-messages")
            .const_label("service_name", "chat-messages"),
        )?;
        info.set(1);
        registry.register(Box::new(info))?;

        let sse_events_sent = IntCounter::with_opts(
            Opts::new(
                "chat_sse_events_sent_total",
                "Отправленные SSE-события по типу (event_type)",
            )
            .const_label("otel_scope_name", "Chat.Sse")
            .const_label("event_type", AddressedIntegrationEvent::TYPE),
        )?;
        registry.register(Box::new(sse_events_sent.clone()))?;
        Ok(Self {
            registry,
            sse_events_sent,
        })
    }

    pub(crate) fn event_sent(&self) {
        self.sse_events_sent.inc();
    }

    fn encode(&self) -> Result<String, prometheus::Error> {
        TextEncoder::new().encode_to_string(&self.registry.gather())
    }
}

pub(crate) async fn scrape(State(state): State<QueryState>) -> Response {
    let Some(notifications) = state.notifications else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match notifications.metrics().encode() {
        Ok(body) => (
            [(
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8; version=0.0.4"),
            )],
            body,
        )
            .into_response(),
        Err(error) => {
            tracing::error!(%error, "Messages metrics export failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

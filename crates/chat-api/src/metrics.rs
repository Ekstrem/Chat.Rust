//! Stable application metrics shared with the .NET Messages scrape contract.
//! Runtime, process and driver-specific .NET metrics are not synthesized.

use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use chat_storage::AddressedIntegrationEvent;
use prometheus::{HistogramOpts, HistogramVec, IntCounter, IntGauge, Opts, Registry, TextEncoder};

use crate::QueryState;

#[derive(Clone)]
pub(crate) struct MessagesMetrics {
    registry: Registry,
    sse_events_sent: IntCounter,
    http_duration: HistogramVec,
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
        // Existing Grafana panels select the OTel metric and use le=0.1/0.5.
        let http_duration = HistogramVec::new(
            HistogramOpts::new(
                "http_server_request_duration_seconds",
                "Duration of matched HTTP requests until response headers in seconds",
            )
            .buckets(vec![
                0.005, 0.01, 0.025, 0.05, 0.075, 0.1, 0.25, 0.5, 0.75, 1.0, 2.5, 5.0, 7.5, 10.0,
            ]),
            &[
                "http_route",
                "http_request_method",
                "http_response_status_code",
            ],
        )?;
        registry.register(Box::new(http_duration.clone()))?;
        Ok(Self {
            registry,
            sse_events_sent,
            http_duration,
        })
    }

    pub(crate) fn event_sent(&self) {
        self.sse_events_sent.inc();
    }

    fn encode(&self) -> Result<String, prometheus::Error> {
        TextEncoder::new().encode_to_string(&self.registry.gather())
    }
}

pub(crate) async fn observe_http(
    State(metrics): State<MessagesMetrics>,
    request: Request,
    next: Next,
) -> Response {
    // Axum supplies a registered template; never fall back to a raw URI.
    let route = request.extensions().get::<MatchedPath>().cloned();
    let method = match *request.method() {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::HEAD => "HEAD",
        Method::OPTIONS => "OPTIONS",
        Method::PATCH => "PATCH",
        Method::CONNECT => "CONNECT",
        Method::TRACE => "TRACE",
        _ => "_OTHER",
    };
    let start = Instant::now();
    let response = next.run(request).await;
    if let Some(route) = route {
        metrics
            .http_duration
            .with_label_values(&[
                route.as_str().trim_start_matches('/'),
                method,
                response.status().as_str(),
            ])
            .observe(start.elapsed().as_secs_f64());
    }
    response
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

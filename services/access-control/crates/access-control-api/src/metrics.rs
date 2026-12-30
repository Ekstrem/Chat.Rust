use std::time::Instant;

use axum::{
    extract::{MatchedPath, Request, State},
    http::{header, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use prometheus::{HistogramOpts, HistogramVec, IntGauge, Opts, Registry, TextEncoder};

#[derive(Clone)]
pub struct AccessMetrics {
    registry: Registry,
    http_duration: HistogramVec,
}

impl AccessMetrics {
    pub fn new() -> Result<Self, prometheus::Error> {
        let registry = Registry::new();
        let info = IntGauge::with_opts(
            Opts::new(
                "access_control_service_info",
                "AccessControl service identity",
            )
            .const_label("otel_scope_name", "Chat.Service")
            .const_label("service", "access-control")
            .const_label("service_name", "access-control"),
        )?;
        info.set(1);
        registry.register(Box::new(info))?;
        let http_duration = HistogramVec::new(
            HistogramOpts::new(
                "http_server_request_duration_seconds",
                "Matched HTTP request duration",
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
            http_duration,
        })
    }

    pub async fn observe_http(
        State(metrics): State<Self>,
        request: Request,
        next: Next,
    ) -> Response {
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

    pub async fn scrape(State(metrics): State<Self>) -> Response {
        match TextEncoder::new().encode_to_string(&metrics.registry.gather()) {
            Ok(body) => (
                [(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=utf-8; version=0.0.4"),
                )],
                body,
            )
                .into_response(),
            Err(error) => {
                tracing::error!(%error, "AccessControl metrics export failed");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            }
        }
    }
}

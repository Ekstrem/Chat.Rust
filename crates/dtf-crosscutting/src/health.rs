//! Aggregated health checks exposed through an Axum `/health` endpoint.

use std::{error::Error, fmt, sync::Arc};

use async_trait::async_trait;
use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde::Serialize;

/// An asynchronous component health check.
#[async_trait]
pub trait HealthCheck: Send + Sync + 'static {
    /// Stable component name included in the health report.
    fn name(&self) -> &str;

    /// Returns `Ok(())` when the component is healthy.
    async fn check(&self) -> Result<(), HealthCheckError>;
}

/// A health-check failure suitable for inclusion in an HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthCheckError {
    message: String,
}

impl HealthCheckError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for HealthCheckError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for HealthCheckError {}

/// Aggregate or component health state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HealthStatus {
    Healthy,
    Unhealthy,
}

/// Health result for one registered component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthCheckReport {
    pub name: String,
    pub status: HealthStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Response body returned by the `/health` handler.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HealthReport {
    pub status: HealthStatus,
    pub checks: Vec<HealthCheckReport>,
}

impl HealthReport {
    pub fn is_healthy(&self) -> bool {
        self.status == HealthStatus::Healthy
    }
}

/// Cloneable collection used as Axum state.
#[derive(Clone, Default)]
pub struct HealthChecks {
    checks: Arc<Vec<Arc<dyn HealthCheck>>>,
}

impl HealthChecks {
    pub fn new(checks: Vec<Arc<dyn HealthCheck>>) -> Self {
        Self {
            checks: Arc::new(checks),
        }
    }

    /// Runs every check and aggregates the results.
    ///
    /// An empty collection is healthy. A single failed check makes the whole
    /// report unhealthy without preventing the remaining checks from running.
    pub async fn run(&self) -> HealthReport {
        let mut reports = Vec::with_capacity(self.checks.len());

        for check in self.checks.iter() {
            let report = match check.check().await {
                Ok(()) => HealthCheckReport {
                    name: check.name().to_owned(),
                    status: HealthStatus::Healthy,
                    error: None,
                },
                Err(error) => HealthCheckReport {
                    name: check.name().to_owned(),
                    status: HealthStatus::Unhealthy,
                    error: Some(error.to_string()),
                },
            };
            reports.push(report);
        }

        let status = if reports
            .iter()
            .all(|report| report.status == HealthStatus::Healthy)
        {
            HealthStatus::Healthy
        } else {
            HealthStatus::Unhealthy
        };

        HealthReport {
            status,
            checks: reports,
        }
    }
}

/// Axum handler that returns `200 OK` for a healthy aggregate and
/// `503 Service Unavailable` otherwise.
pub async fn health_handler(State(checks): State<HealthChecks>) -> Response {
    let report = checks.run().await;
    let status = if report.is_healthy() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (status, Json(report)).into_response()
}

/// Builds a router serving `GET /health` with the supplied checks.
pub fn health_router(checks: Vec<Arc<dyn HealthCheck>>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .with_state(HealthChecks::new(checks))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use http_body_util::BodyExt;
    use serde_json::Value;
    use tower::ServiceExt;

    use super::{health_router, HealthCheck, HealthCheckError};

    struct StaticCheck {
        name: &'static str,
        result: Result<(), HealthCheckError>,
    }

    #[async_trait]
    impl HealthCheck for StaticCheck {
        fn name(&self) -> &str {
            self.name
        }

        async fn check(&self) -> Result<(), HealthCheckError> {
            self.result.clone()
        }
    }

    fn check(name: &'static str, result: Result<(), HealthCheckError>) -> Arc<dyn HealthCheck> {
        Arc::new(StaticCheck { name, result })
    }

    async fn call_health(checks: Vec<Arc<dyn HealthCheck>>) -> (StatusCode, Value) {
        let response = health_router(checks)
            .oneshot(
                Request::builder()
                    .uri("/health")
                    .body(Body::empty())
                    .expect("request must be valid"),
            )
            .await
            .expect("health router must not fail");
        let status = response.status();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("response body must be readable")
            .to_bytes();
        let body = serde_json::from_slice(&bytes).expect("health response must be JSON");
        (status, body)
    }

    #[tokio::test]
    async fn healthy_checks_return_200_and_healthy_report() {
        let (status, body) =
            call_health(vec![check("database", Ok(())), check("bus", Ok(()))]).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "healthy");
        assert_eq!(body["checks"].as_array().map(Vec::len), Some(2));
        assert!(body["checks"]
            .as_array()
            .expect("checks must be an array")
            .iter()
            .all(|check| check["status"] == "healthy"));
    }

    #[tokio::test]
    async fn one_failed_check_returns_503_and_unhealthy_aggregate() {
        let (status, body) = call_health(vec![
            check("database", Ok(())),
            check("bus", Err(HealthCheckError::new("connection unavailable"))),
        ])
        .await;

        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["status"], "unhealthy");
        assert_eq!(body["checks"][0]["status"], "healthy");
        assert_eq!(body["checks"][1]["status"], "unhealthy");
        assert_eq!(body["checks"][1]["error"], "connection unavailable");
    }

    #[tokio::test]
    async fn no_checks_is_a_healthy_aggregate() {
        let (status, body) = call_health(Vec::new()).await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "healthy");
        assert_eq!(body["checks"].as_array().map(Vec::len), Some(0));
    }
}

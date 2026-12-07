//! Shared infrastructure for DigiTFactory microservices.
//!
//! This crate is independent of SeedWorks and contains no domain abstractions.

pub mod config;
pub mod health;
pub mod http_client;
pub mod resilience;

pub use config::{DeploymentProfile, DeploymentProfileEnvError, ParseDeploymentProfileError};
pub use health::{
    health_handler, health_router, HealthCheck, HealthCheckError, HealthCheckReport, HealthChecks,
    HealthReport, HealthStatus,
};
pub use http_client::{HttpClient, HttpClientConfig};
pub use resilience::{RetryPolicy, RetryableError};

//! Agents HTTP API (registry SSE and gRPC are separate slices).

mod contracts;
mod deep_health;
mod host;
mod jwt;
mod metrics;

pub mod grpc;

pub use contracts::*;
pub use host::{
    build_app, build_postgres_app, build_postgres_app_with_mode, build_postgres_host_with_mode,
    build_services, build_services_with_mode,
};
pub use jwt::{AgentsAuth, AgentsAuthError, AgentsIdentity};
pub use metrics::AgentsMetrics;

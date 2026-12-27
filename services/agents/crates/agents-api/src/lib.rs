//! Agents HTTP API (registry SSE and gRPC are separate slices).

mod contracts;
mod host;
mod jwt;
mod metrics;

pub mod grpc;

pub use contracts::*;
pub use host::{build_app, build_postgres_app, build_services};
pub use jwt::{AgentsAuth, AgentsAuthError, AgentsIdentity};
pub use metrics::AgentsMetrics;

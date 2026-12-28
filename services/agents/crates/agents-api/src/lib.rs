//! Agents HTTP API (registry SSE and gRPC are separate slices).

mod access;
mod contracts;
mod host;
mod jwt;
mod metrics;

pub mod grpc;

pub use access::{HttpRecipientAccessClient, RecipientAccessConfigError};
pub use contracts::*;
pub use host::{
    build_app, build_app_with_recipient_access, build_postgres_app, build_postgres_app_with_mode,
    build_recipient_app, build_services, build_services_with_mode,
};
pub use jwt::{AgentSender, AgentSenderError, AgentsAuth, AgentsAuthError, AgentsIdentity};
pub use metrics::AgentsMetrics;

//! Agents HTTP API (registry SSE and gRPC are separate slices).

mod contracts;
mod host;
mod jwt;
mod metrics;

pub mod grpc;
pub mod session_access;

pub use contracts::*;
pub use host::{
    build_app, build_app_with_session_access, build_postgres_app, build_postgres_app_with_mode,
    build_services, build_services_with_mode,
};
pub use jwt::{AgentsAuth, AgentsAuthError, AgentsIdentity};
pub use metrics::AgentsMetrics;
pub use session_access::{
    IssuedSessionAccess, SessionAccess, SessionAccessBinding, SessionAccessConfigError,
    SessionAccessIssuerError, SessionAccessMap, SessionAccessRevision, SessionCredentialIssuer,
    SessionTokenIssuer,
};

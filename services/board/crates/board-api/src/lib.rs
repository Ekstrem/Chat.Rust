//! Board standalone read-only HTTP API.

mod config;
mod host;
mod jwt;

pub use config::StandaloneConfig;
pub use host::{build_app, spawn_poller};

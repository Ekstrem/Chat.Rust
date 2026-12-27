//! Agents aggregate orchestration, VO serialization and storage-independent replay.

mod aggregate_provider;
mod bus_adapter;
mod notifier;
mod registry;
mod replay;

pub use aggregate_provider::{AggregateCompletion, AggregateProvider};
pub use bus_adapter::{AggregateObserver, BusAdapter};
pub use notifier::Notifier;
pub use registry::{agents_value_object_registry, agents_value_object_serializer};
pub use replay::{rehydrate, AgentReplayEvent};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainServicesError {
    #[error("event publish failed: {0}")]
    Publish(String),
    #[error("async runtime failure: {0}")]
    Runtime(String),
}

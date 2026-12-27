//! AccessControl aggregate orchestration and typed value-object registry.

mod aggregate_provider;
mod bus_adapter;
mod notifier;
mod registry;

pub use aggregate_provider::{AggregateCompletion, AggregateProvider};
pub use bus_adapter::{AggregateObserver, BusAdapter};
pub use notifier::Notifier;
pub use registry::{access_control_value_object_registry, access_control_value_object_serializer};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum DomainServicesError {
    #[error("event publish failed: {0}")]
    Publish(String),
    #[error("async runtime failure: {0}")]
    Runtime(String),
}

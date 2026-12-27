//! AccessControl bounded context: immutable access, delegation and manager state.

mod aggregate;
mod identity;
mod model;
mod policy;
mod specifications;
mod value_objects;

use dtf_seedworks::{BoundedContext, BoundedContextDescription};

pub use aggregate::{AgentAccessAggregate, AgentAccessResult, Aggregate};
pub use dtf_seedworks::DomainOperationResult;
pub use model::AgentAccessAnemicModel;
pub use policy::AgentAccessPolicy;
pub use value_objects::*;

/// Marker of the AccessControl bounded context.
#[derive(Debug, BoundedContext)]
#[bounded_context(name = "AccessControl", version = 1)]
pub enum AccessControl {}

/// Stable wire-level description of the AccessControl bounded context.
pub const ACCESS_CONTROL_CONTEXT: BoundedContextDescription = BoundedContextDescription {
    context_name: "AccessControl",
    microservice_version: 1,
};

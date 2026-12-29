//! Agents bounded context: role identity and its current session binding.

mod aggregate;
mod contract_mode;
mod model;
mod specifications;
mod value_objects;

use dtf_seedworks::{BoundedContext, BoundedContextDescription};

pub use aggregate::{AgentAggregate, AgentResult, Aggregate};
pub use contract_mode::{AgentsContractMode, AgentsContractModeError, CHAT_CONTRACT_MODE_ENV};
pub use dtf_seedworks::DomainOperationResult;
pub use model::AgentAnemicModel;
pub use value_objects::{AgentRoot, AgentState, SessionBinding};

#[derive(Debug, BoundedContext)]
#[bounded_context(name = "IAgents", version = 1)]
pub enum Agents {}

pub const AGENTS_CONTEXT: BoundedContextDescription = BoundedContextDescription {
    context_name: "IAgents",
    microservice_version: 1,
};

//! Chat bounded context: immutable domain model and business operations.

mod error;
mod implementation;
mod specifications;

use dtf_seedworks::{BoundedContext, BoundedContextDescription};

pub use dtf_seedworks::DomainOperationResult;
pub use error::DomainError;
pub use implementation::*;
pub use specifications::*;

/// Marker of the Chat bounded context.
#[derive(Debug, BoundedContext)]
#[bounded_context(name = "Chat", version = 1)]
pub enum Chat {}

/// Stable wire-level description of the Chat bounded context.
pub const CHAT_CONTEXT: BoundedContextDescription = BoundedContextDescription {
    context_name: "Chat",
    microservice_version: 1,
};

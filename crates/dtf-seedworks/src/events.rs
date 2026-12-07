use std::{collections::HashMap, marker::PhantomData, sync::Arc};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

use crate::{BoundedContext, DomainOperationResult, ValueObjectMap};

/// Metadata linking a domain event to the command that produced it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandToAggregate {
    pub correlation_token: Uuid,
    pub command_name: String,
    pub subject_name: String,
    pub version: i64,
}

impl CommandToAggregate {
    pub fn commit(
        correlation_token: Uuid,
        command_name: impl Into<String>,
        subject_name: impl Into<String>,
        version: i64,
    ) -> Self {
        Self {
            correlation_token,
            command_name: command_name.into(),
            subject_name: subject_name.into(),
            version,
        }
    }
}

/// Read contract of a domain event.
pub trait DomainEvent<BC: BoundedContext>: Send + Sync {
    fn id(&self) -> Uuid;
    fn version(&self) -> i64;
    fn command(&self) -> &CommandToAggregate;
    fn changed_value_objects(&self) -> &ValueObjectMap;
    fn result(&self) -> DomainOperationResult;
    fn reason(&self) -> &str;
}

/// Transport-independent domain event. Serialization is provided by the
/// infrastructure adapter so it can use the context's VO registry.
pub struct DomainEventData<BC: BoundedContext> {
    pub id: Uuid,
    /// Aggregate version before applying this command, as in .NET SeedWorks.
    pub version: i64,
    pub command: CommandToAggregate,
    pub changed_value_objects: ValueObjectMap,
    pub context_name: String,
    pub microservice_version: i32,
    pub result: DomainOperationResult,
    pub reason: String,
    pub(crate) bounded_context: PhantomData<BC>,
}

impl<BC: BoundedContext> DomainEventData<BC> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: Uuid,
        version: i64,
        command: CommandToAggregate,
        changed_value_objects: ValueObjectMap,
        result: DomainOperationResult,
        reason: String,
    ) -> Self {
        let description = BC::description();
        Self {
            id,
            version,
            command,
            changed_value_objects,
            context_name: description.context_name.to_owned(),
            microservice_version: description.microservice_version,
            result,
            reason,
            bounded_context: PhantomData,
        }
    }

    /// Bounded-context type name used by the existing .NET contract.
    pub fn bounded_context(&self) -> &'static str {
        std::any::type_name::<BC>()
            .rsplit("::")
            .next()
            .unwrap_or(std::any::type_name::<BC>())
    }
}

impl<BC: BoundedContext> DomainEvent<BC> for DomainEventData<BC> {
    fn id(&self) -> Uuid {
        self.id
    }
    fn version(&self) -> i64 {
        self.version
    }
    fn command(&self) -> &CommandToAggregate {
        &self.command
    }
    fn changed_value_objects(&self) -> &ValueObjectMap {
        &self.changed_value_objects
    }
    fn result(&self) -> DomainOperationResult {
        self.result
    }
    fn reason(&self) -> &str {
        &self.reason
    }
}

#[derive(Debug, Error)]
pub enum EventBusError {
    #[error("event bus failure: {0}")]
    Failure(String),
}

#[derive(Debug, Error)]
pub enum EventHandlerError {
    #[error("event handler failure: {0}")]
    Failure(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventHandlerRole {
    /// Event Store and other durable side effects; publish waits for these.
    Durable,
    /// Read-side/outbound projections; InMemory dispatch starts them after durable commit.
    Projection,
}

#[async_trait]
pub trait AsyncDomainEventHandler<BC: BoundedContext>: Send + Sync {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }

    async fn handle(&self, event: Arc<DomainEventData<BC>>) -> Result<(), EventHandlerError>;
}

pub trait DomainEventHandler<BC: BoundedContext>: Send + Sync {
    fn handle(&self, event: &DomainEventData<BC>) -> Result<(), EventHandlerError>;
}

#[async_trait]
pub trait EventBusProducer<BC: BoundedContext>: Send + Sync {
    async fn publish(&self, event: DomainEventData<BC>) -> Result<(), EventBusError>;
}

#[async_trait]
pub trait EventBusConsumer<BC: BoundedContext>: Send + Sync {
    async fn subscribe(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError>;
}

#[async_trait]
pub trait EventBus<BC: BoundedContext>: EventBusProducer<BC> + EventBusConsumer<BC> {}

impl<BC, T> EventBus<BC> for T
where
    BC: BoundedContext,
    T: EventBusProducer<BC> + EventBusConsumer<BC> + ?Sized,
{
}

/// Utility for projections that consume the raw map without cloning values.
pub fn empty_changed_values() -> HashMap<String, Box<dyn crate::ValueObject>> {
    ValueObjectMap::new()
}

use crate::{AnemicModel, BoundedContext, ValueObject};

/// An aggregate exposes business operations and delegates state to its anemic model.
pub trait Aggregate<BC: BoundedContext>: AnemicModel<BC> {}

/// Marker for the value object serving as aggregate root.
pub trait AggregateRoot<BC: BoundedContext>: ValueObject {}

/// Marker for a denormalized read-side projection.
pub trait ReadModel<BC: BoundedContext>: Send + Sync {}

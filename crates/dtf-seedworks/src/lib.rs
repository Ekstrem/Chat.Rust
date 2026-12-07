//! DigiTFactory SeedWorks for Rust.
//!
//! Platform-independent DDD and CEQRS primitives. Domain crates should depend
//! only on this crate; storage and transport implementations live separately.

extern crate self as dtf_seedworks;

mod aggregate;
mod anemic_model;
mod bounded_context;
mod characteristics;
mod events;
mod invariants;
mod operation;
mod repository;
mod result;
mod serialization;
mod value_object;

pub use aggregate::*;
pub use anemic_model::*;
pub use bounded_context::*;
pub use characteristics::*;
pub use dtf_seedworks_derive::{
    AggregateRoot, AnemicModel, BoundedContext, ReadModel, ValueObject,
};
pub use events::*;
pub use invariants::*;
pub use operation::*;
pub use repository::*;
pub use result::*;
pub use serialization::*;
pub use value_object::*;

// Re-exported for hygienic derive expansion in downstream crates.
#[doc(hidden)]
pub use serde;
#[doc(hidden)]
pub use serde_json;
#[doc(hidden)]
pub use uuid;

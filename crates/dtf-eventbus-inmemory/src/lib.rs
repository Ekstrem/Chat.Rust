//! In-memory domain event dispatch.
//!
//! Durable handlers are awaited sequentially in subscription order. Projection
//! handlers are spawned only after every durable handler succeeds and are
//! tracked so tests and graceful shutdown can wait for their completion.

mod in_memory;

pub use in_memory::InMemoryEventBus;

#[cfg(test)]
mod tests;

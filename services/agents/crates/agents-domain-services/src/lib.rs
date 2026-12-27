//! Agents VO serialization and storage-independent replay.

mod registry;
mod replay;

pub use registry::{agents_value_object_registry, agents_value_object_serializer};
pub use replay::{rehydrate, AgentReplayEvent};

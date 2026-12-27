//! AccessControl event mapping, replay and projection support.

mod event_serializer;
mod projection;

pub use event_serializer::AccessEventSerializer;
pub use projection::AccessProjectionWriter;

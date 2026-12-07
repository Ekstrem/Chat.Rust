use uuid::Uuid;

use crate::{BoundedContext, ValueObjectMap};

/// Complete persisted state of an aggregate plus command metadata.
///
/// Implement with `#[derive(AnemicModel)]`; fields carrying `#[vo]` become
/// entries in the event's changed-value-object map.
pub trait AnemicModel<BC: BoundedContext>: Send + Sync {
    fn id(&self) -> Uuid;
    fn version(&self) -> i64;
    fn correlation_token(&self) -> Uuid;
    fn command_name(&self) -> &str;
    fn subject_name(&self) -> &str;
    fn value_objects(&self) -> ValueObjectMap;
}

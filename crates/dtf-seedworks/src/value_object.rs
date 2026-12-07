use std::{any::Any, collections::HashMap, fmt::Debug};

use crate::SerializationError;

/// A cloneable, type-erasable immutable value object.
///
/// Implement this trait with `#[derive(ValueObject)]` together with
/// `Debug`, `Clone`, `Serialize` and `Deserialize`.
pub trait ValueObject: Debug + Send + Sync {
    fn as_any(&self) -> &dyn Any;
    fn into_any(self: Box<Self>) -> Box<dyn Any>;
    fn clone_box(&self) -> Box<dyn ValueObject>;
    fn json_payload(&self) -> Result<serde_json::Value, SerializationError>;

    /// Rust-local fallback name. Wire aliases are controlled by the registry.
    fn type_name(&self) -> &'static str;

    /// Equality uses the concrete type and its stable JSON representation.
    fn equals(&self, other: &dyn ValueObject) -> bool {
        self.type_name() == other.type_name()
            && match (self.json_payload(), other.json_payload()) {
                (Ok(left), Ok(right)) => left == right,
                _ => false,
            }
    }
}

impl Clone for Box<dyn ValueObject> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

impl PartialEq for dyn ValueObject {
    fn eq(&self, other: &Self) -> bool {
        self.equals(other)
    }
}

impl Eq for dyn ValueObject {}

impl dyn ValueObject {
    pub fn downcast_ref<T: ValueObject + 'static>(&self) -> Option<&T> {
        self.as_any().downcast_ref::<T>()
    }
}

pub type ValueObjectMap = HashMap<String, Box<dyn ValueObject>>;

pub fn clone_value_objects(source: &ValueObjectMap) -> ValueObjectMap {
    source
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

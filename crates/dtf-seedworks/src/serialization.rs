use std::{any::TypeId, collections::HashMap};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;

use crate::{ValueObject, ValueObjectMap};

#[derive(Debug, Error)]
pub enum SerializationError {
    #[error("failed to serialize value object: {0}")]
    Serialize(String),
    #[error("unknown value object type discriminator: '{0}'")]
    UnknownType(String),
    #[error("failed to deserialize value object '{type_name}': {message}")]
    Deserialize { type_name: String, message: String },
    #[error("invalid value-object envelope: {0}")]
    InvalidEnvelope(#[from] serde_json::Error),
    #[error("unknown value-object key in compatibility payload: '{0}'")]
    UnknownKey(String),
    #[error("invalid value-object payload shape: {0}")]
    InvalidShape(String),
}

type DeserializeFn = fn(&serde_json::Value) -> Result<Box<dyn ValueObject>, SerializationError>;

/// Explicit allow-list mapping stable wire aliases to concrete Rust VO types.
#[derive(Default)]
pub struct ValueObjectTypeRegistry {
    names_by_type: HashMap<TypeId, String>,
    deserializers: HashMap<String, DeserializeFn>,
    deserializers_by_key: HashMap<String, DeserializeFn>,
}

impl ValueObjectTypeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register<T>(&mut self, alias: impl Into<String>) -> &mut Self
    where
        T: ValueObject + DeserializeOwned + 'static,
    {
        fn deserialize<T>(
            value: &serde_json::Value,
        ) -> Result<Box<dyn ValueObject>, SerializationError>
        where
            T: ValueObject + DeserializeOwned + 'static,
        {
            serde_json::from_value::<T>(value.clone())
                .map(|value| Box::new(value) as Box<dyn ValueObject>)
                .map_err(|error| SerializationError::Deserialize {
                    type_name: std::any::type_name::<T>().to_owned(),
                    message: error.to_string(),
                })
        }

        let alias = alias.into();
        self.names_by_type.insert(TypeId::of::<T>(), alias.clone());
        self.deserializers.insert(alias, deserialize::<T>);
        self
    }

    /// Registers a stable alias and the top-level dictionary key used by the
    /// legacy .NET Kafka transport (which has no per-value type discriminator).
    pub fn register_at<T>(&mut self, key: impl Into<String>, alias: impl Into<String>) -> &mut Self
    where
        T: ValueObject + DeserializeOwned + 'static,
    {
        let alias = alias.into();
        self.register::<T>(alias.clone());
        let deserialize = self.deserializers[&alias];
        self.deserializers_by_key.insert(key.into(), deserialize);
        self
    }

    pub fn with_at<T>(mut self, key: impl Into<String>, alias: impl Into<String>) -> Self
    where
        T: ValueObject + DeserializeOwned + 'static,
    {
        self.register_at::<T>(key, alias);
        self
    }

    pub fn with<T>(mut self, alias: impl Into<String>) -> Self
    where
        T: ValueObject + DeserializeOwned + 'static,
    {
        self.register::<T>(alias);
        self
    }

    pub fn wire_name<T: ValueObject + 'static>(&self) -> Option<&str> {
        self.names_by_type
            .get(&TypeId::of::<T>())
            .map(String::as_str)
    }
}

/// Versioned JSON-envelope format compatible with DigiTFactory .NET:
/// `[{"key":"Root","type":"MessageRoot","payload":{...}}]`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VoEnvelope {
    key: String,
    #[serde(rename = "type")]
    value_type: String,
    payload: serde_json::Value,
}

#[derive(Clone)]
pub struct JsonEnvelopeValueObjectSerializer {
    registry: std::sync::Arc<ValueObjectTypeRegistry>,
}

impl JsonEnvelopeValueObjectSerializer {
    pub fn new(registry: ValueObjectTypeRegistry) -> Self {
        Self {
            registry: std::sync::Arc::new(registry),
        }
    }

    pub fn from_shared(registry: std::sync::Arc<ValueObjectTypeRegistry>) -> Self {
        Self { registry }
    }

    pub fn serialize(&self, value_objects: &ValueObjectMap) -> Result<String, SerializationError> {
        let mut entries = value_objects.iter().collect::<Vec<_>>();
        // Stable output makes persistence and cross-language golden tests reproducible.
        entries.sort_by_key(|(key, _)| *key);

        let mut envelopes = Vec::with_capacity(entries.len());
        for (key, value) in entries {
            let type_id = value.as_any().type_id();
            let value_type = self
                .registry
                .names_by_type
                .get(&type_id)
                .cloned()
                .unwrap_or_else(|| value.type_name().to_owned());
            envelopes.push(VoEnvelope {
                key: key.clone(),
                value_type,
                payload: value.json_payload()?,
            });
        }
        serde_json::to_string(&envelopes).map_err(SerializationError::InvalidEnvelope)
    }

    pub fn deserialize(&self, payload: &str) -> Result<ValueObjectMap, SerializationError> {
        let envelopes =
            serde_json::from_str::<Option<Vec<VoEnvelope>>>(payload)?.unwrap_or_default();
        let mut result = HashMap::with_capacity(envelopes.len());
        for envelope in envelopes {
            let deserialize = self
                .registry
                .deserializers
                .get(&envelope.value_type)
                .ok_or_else(|| SerializationError::UnknownType(envelope.value_type.clone()))?;
            result.insert(envelope.key, deserialize(&envelope.payload)?);
        }
        Ok(result)
    }

    /// Raw dictionary shape used by the existing .NET Kafka EventBus.
    /// Values are serialized by runtime type, but the outer keys carry no type alias.
    pub fn serialize_dictionary(
        &self,
        value_objects: &ValueObjectMap,
    ) -> Result<String, SerializationError> {
        let mut result = serde_json::Map::new();
        let mut entries = value_objects.iter().collect::<Vec<_>>();
        entries.sort_by_key(|(key, _)| *key);
        for (key, value) in entries {
            result.insert(key.clone(), value.json_payload()?);
        }
        serde_json::to_string(&result).map_err(SerializationError::InvalidEnvelope)
    }

    /// Reads both the current `{key,type,payload}` array and the legacy raw
    /// dictionary. Raw values are resolved only through explicitly registered keys.
    pub fn deserialize_compat(&self, payload: &str) -> Result<ValueObjectMap, SerializationError> {
        if payload.trim().is_empty() {
            return Ok(ValueObjectMap::new());
        }
        let value = serde_json::from_str::<serde_json::Value>(payload)?;
        match value {
            serde_json::Value::Array(_) => self.deserialize(payload),
            serde_json::Value::Object(object) => {
                let mut result = HashMap::with_capacity(object.len());
                for (key, payload) in object {
                    let deserialize = self
                        .registry
                        .deserializers_by_key
                        .get(&key)
                        .ok_or_else(|| SerializationError::UnknownKey(key.clone()))?;
                    result.insert(key, deserialize(&payload)?);
                }
                Ok(result)
            }
            serde_json::Value::Null => Ok(ValueObjectMap::new()),
            other => Err(SerializationError::InvalidShape(format!(
                "expected array or object, got {other}"
            ))),
        }
    }
}

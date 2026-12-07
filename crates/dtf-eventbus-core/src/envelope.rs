use chrono::{DateTime, Utc};
use dtf_seedworks::{
    BoundedContext, CommandToAggregate, DomainEventData, DomainOperationResult,
    JsonEnvelopeValueObjectSerializer, SerializationError,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

/// Flat JSON DTO used by the existing .NET Kafka transport.
///
/// `changed_value_objects_json` is deliberately a **string** containing raw
/// dictionary JSON, not a nested JSON object and not the versioned VO array.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DomainEventEnvelope {
    pub aggregate_id: Uuid,
    pub version: i64,
    pub correlation_token: Uuid,
    pub bounded_context: String,
    pub command_name: String,
    pub subject_name: String,
    pub command_version: i64,
    pub changed_value_objects_json: String,
    pub result: String,
    pub reason: String,
    #[serde(with = "dotnet_datetime")]
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Error)]
pub enum EventMappingError {
    #[error("value-object mapping failed: {0}")]
    ValueObjectSerialization(#[from] SerializationError),
    #[error("invalid domain-event JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unknown DomainOperationResult value '{0}'")]
    UnknownDomainOperationResult(String),
    #[error("bounded context mismatch: expected '{expected}', got '{actual}'")]
    BoundedContextMismatch { expected: String, actual: String },
}

impl DomainEventEnvelope {
    /// Maps an event exactly like the .NET serializer. In particular, `version`
    /// is the acted-on aggregate version and `command_version` is distinct.
    pub fn from_event<BC: BoundedContext>(
        event: &DomainEventData<BC>,
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Self, EventMappingError> {
        Ok(Self {
            aggregate_id: event.id,
            version: event.version,
            correlation_token: event.command.correlation_token,
            bounded_context: event.context_name.clone(),
            command_name: event.command.command_name.clone(),
            subject_name: event.command.subject_name.clone(),
            command_version: event.command.version,
            changed_value_objects_json: serializer
                .serialize_dictionary(&event.changed_value_objects)?,
            result: domain_result_name(event.result).to_owned(),
            reason: event.reason.clone(),
            created_at: Utc::now(),
        })
    }

    /// Restores an event with the supplied, explicit key-aware VO registry.
    ///
    /// `created_at` has no field in [`DomainEventData`] and is therefore not
    /// retained by this mapping. Context metadata comes from `BC`; a wire
    /// context that does not match `BC::description().context_name` is rejected.
    pub fn to_event<BC: BoundedContext>(
        &self,
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<DomainEventData<BC>, EventMappingError> {
        let expected = BC::description().context_name;
        if self.bounded_context != expected {
            return Err(EventMappingError::BoundedContextMismatch {
                expected: expected.to_owned(),
                actual: self.bounded_context.clone(),
            });
        }

        Ok(DomainEventData::new(
            self.aggregate_id,
            self.version,
            CommandToAggregate::commit(
                self.correlation_token,
                self.command_name.clone(),
                self.subject_name.clone(),
                self.command_version,
            ),
            serializer.deserialize_compat(&self.changed_value_objects_json)?,
            parse_domain_result(&self.result)?,
            self.reason.clone(),
        ))
    }

    pub fn to_json(&self) -> Result<String, EventMappingError> {
        serde_json::to_string(self).map_err(EventMappingError::from)
    }

    pub fn from_json(json: &str) -> Result<Self, EventMappingError> {
        serde_json::from_str(json).map_err(EventMappingError::from)
    }
}

fn domain_result_name(result: DomainOperationResult) -> &'static str {
    match result {
        DomainOperationResult::Success => "Success",
        DomainOperationResult::WithWarnings => "WithWarnings",
        DomainOperationResult::Exception => "Exception",
    }
}

fn parse_domain_result(value: &str) -> Result<DomainOperationResult, EventMappingError> {
    match value {
        "Success" => Ok(DomainOperationResult::Success),
        "WithWarnings" => Ok(DomainOperationResult::WithWarnings),
        "Exception" => Ok(DomainOperationResult::Exception),
        other => Err(EventMappingError::UnknownDomainOperationResult(
            other.to_owned(),
        )),
    }
}

/// System.Text.Json writes UTC DateTime with seven fractional-second digits.
/// Deserialization also accepts ordinary RFC 3339 offsets and other precision.
mod dotnet_datetime {
    use chrono::{DateTime, Utc};
    use serde::{de::Error as _, Deserialize, Deserializer, Serializer};

    pub fn serialize<S>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let seconds = value.format("%Y-%m-%dT%H:%M:%S");
        let ticks = value.timestamp_subsec_nanos() / 100;
        serializer.serialize_str(&format!("{seconds}.{ticks:07}Z"))
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<DateTime<Utc>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&value)
            .map(|value| value.with_timezone(&Utc))
            .map_err(D::Error::custom)
    }
}

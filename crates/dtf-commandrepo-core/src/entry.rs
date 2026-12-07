use chrono::{DateTime, Utc};
use dtf_seedworks::{
    BoundedContext, CommandToAggregate, DomainEventData, DomainOperationResult,
    JsonEnvelopeValueObjectSerializer, SerializationError,
};
use thiserror::Error;
use uuid::Uuid;

/// A persisted event with exactly the fields of the .NET `DomainEventEntry`.
///
/// `version` is the resulting `command.version`, not the acted-on aggregate
/// version. `reason` and the acted-on version have no fields in the .NET record
/// and consequently cannot be restored by [`Self::to_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainEventEntry {
    pub id: Uuid,
    pub version: i64,
    pub correlation_token: Uuid,
    pub bounded_context: String,
    pub command_name: String,
    pub subject_name: String,
    pub changed_value_objects_json: String,
    pub result: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Error)]
pub enum EventMappingError {
    #[error("value-object envelope mapping failed: {0}")]
    ValueObjectSerialization(#[from] SerializationError),
    #[error("unknown DomainOperationResult value '{0}'")]
    UnknownDomainOperationResult(String),
}

impl DomainEventEntry {
    /// Maps a domain event to the .NET record and serializes its VO envelope.
    /// The stored version is deliberately `event.command.version`.
    pub fn from_event<BC: BoundedContext>(
        event: &DomainEventData<BC>,
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<Self, EventMappingError> {
        Ok(Self {
            id: event.id,
            version: event.command.version,
            correlation_token: event.command.correlation_token,
            bounded_context: event.context_name.clone(),
            command_name: event.command.command_name.clone(),
            subject_name: event.command.subject_name.clone(),
            changed_value_objects_json: serializer.serialize(&event.changed_value_objects)?,
            result: domain_result_name(event.result).to_owned(),
            created_at: Utc::now(),
        })
    }

    /// Restores an event using the current bounded-context description and VO
    /// registry.
    ///
    /// The .NET record has no acted-on version or reason fields. Therefore the
    /// resulting `self.version` is used for both version fields and `reason` is
    /// empty. The original acted-on value is unrecoverable from this record.
    pub fn to_event<BC: BoundedContext>(
        &self,
        serializer: &JsonEnvelopeValueObjectSerializer,
    ) -> Result<DomainEventData<BC>, EventMappingError> {
        Ok(DomainEventData::new(
            self.id,
            self.version,
            CommandToAggregate::commit(
                self.correlation_token,
                self.command_name.clone(),
                self.subject_name.clone(),
                self.version,
            ),
            serializer.deserialize(&self.changed_value_objects_json)?,
            parse_domain_result(&self.result)?,
            String::new(),
        ))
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

#[cfg(test)]
mod tests {
    use dtf_seedworks::{BoundedContext, ValueObjectMap, ValueObjectTypeRegistry};
    use serde::{Deserialize, Serialize};

    use super::*;

    #[derive(Debug, BoundedContext)]
    #[bounded_context(name = "MappingTest", version = 3)]
    enum TestContext {}

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
    #[serde(rename_all = "camelCase")]
    struct Name {
        value: String,
    }

    fn serializer() -> JsonEnvelopeValueObjectSerializer {
        JsonEnvelopeValueObjectSerializer::new(ValueObjectTypeRegistry::new().with::<Name>("Name"))
    }

    fn event() -> DomainEventData<TestContext> {
        let mut changed = ValueObjectMap::new();
        changed.insert(
            "Name".to_owned(),
            Box::new(Name {
                value: "Привет 😀".to_owned(),
            }),
        );
        DomainEventData::new(
            Uuid::parse_str("10000000-0000-0000-0000-000000000001").unwrap(),
            41,
            CommandToAggregate::commit(
                Uuid::parse_str("20000000-0000-0000-0000-000000000002").unwrap(),
                "Rename",
                "@tester",
                42,
            ),
            changed,
            DomainOperationResult::WithWarnings,
            "original reason".to_owned(),
        )
    }

    #[test]
    fn mapping_uses_all_dotnet_fields_and_resulting_version() {
        let event = event();
        let entry = DomainEventEntry::from_event(&event, &serializer()).unwrap();

        assert_eq!(entry.id, event.id);
        assert_eq!(entry.version, 42);
        assert_eq!(entry.correlation_token, event.command.correlation_token);
        assert_eq!(entry.bounded_context, "MappingTest");
        assert_eq!(entry.command_name, "Rename");
        assert_eq!(entry.subject_name, "@tester");
        assert_eq!(entry.result, "WithWarnings");

        let json: serde_json::Value =
            serde_json::from_str(&entry.changed_value_objects_json).unwrap();
        assert_eq!(json[0]["key"], "Name");
        assert_eq!(json[0]["type"], "Name");
        assert_eq!(json[0]["payload"]["value"], "Привет 😀");
    }

    #[test]
    fn serializer_roundtrip_documents_lossy_dotnet_version_and_reason() {
        let original = event();
        let entry = DomainEventEntry::from_event(&original, &serializer()).unwrap();
        let restored = entry.to_event::<TestContext>(&serializer()).unwrap();

        assert_eq!(restored.id, original.id);
        assert_eq!(restored.version, 42);
        assert_eq!(restored.command.version, 42);
        assert_ne!(restored.version, original.version);
        assert_eq!(restored.reason, "");
        assert_eq!(restored.result, DomainOperationResult::WithWarnings);
        assert_eq!(restored.context_name, "MappingTest");
        assert_eq!(restored.microservice_version, 3);
        assert_eq!(
            restored.changed_value_objects["Name"].downcast_ref::<Name>(),
            Some(&Name {
                value: "Привет 😀".to_owned(),
            })
        );
    }

    #[test]
    fn mapping_rejects_unknown_result_and_vo_discriminator() {
        let mut entry = DomainEventEntry::from_event(&event(), &serializer()).unwrap();
        entry.result = "0".to_owned();
        assert!(matches!(
            entry.to_event::<TestContext>(&serializer()),
            Err(EventMappingError::UnknownDomainOperationResult(value)) if value == "0"
        ));

        entry.result = "Success".to_owned();
        entry.changed_value_objects_json =
            r#"[{"key":"Name","type":"Unregistered","payload":{}}]"#.to_owned();
        assert!(matches!(
            entry.to_event::<TestContext>(&serializer()),
            Err(EventMappingError::ValueObjectSerialization(
                SerializationError::UnknownType(value)
            )) if value == "Unregistered"
        ));
    }
}

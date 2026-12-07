use std::sync::{Arc, Mutex as StdMutex};

use async_trait::async_trait;
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, BoundedContextDescription, CommandToAggregate,
    DomainEventData, DomainOperationResult, EventBusError, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, SerializationError, ValueObjectMap, ValueObjectTypeRegistry,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    kafka::Dispatcher, topic_name_for, AutoOffsetReset, DomainEventEnvelope, EventMappingError,
    KafkaEventBusOptions, KafkaOffsetStore,
};

enum IChat {}
impl BoundedContext for IChat {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "IChat",
            microservice_version: 1,
        }
    }
}

enum Chat {}
impl BoundedContext for Chat {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "Chat",
            microservice_version: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
#[serde(rename_all = "camelCase")]
struct Name {
    value: String,
}

fn serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(
        ValueObjectTypeRegistry::new().with_at::<Name>("Root", "MessageRoot"),
    )
}

fn event() -> DomainEventData<Chat> {
    let mut changed = ValueObjectMap::new();
    changed.insert(
        "Root".to_owned(),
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
fn wire_roundtrip_uses_dotnet_camel_case_and_raw_dictionary_string() {
    let original = event();
    let mut envelope = DomainEventEnvelope::from_event(&original, &serializer()).unwrap();
    envelope.created_at = chrono::DateTime::parse_from_rfc3339("2025-01-02T03:04:05.1234567Z")
        .unwrap()
        .with_timezone(&chrono::Utc);

    assert_eq!(envelope.aggregate_id, original.id);
    assert_eq!(envelope.version, 41);
    assert_eq!(envelope.command_version, 42);
    assert_eq!(envelope.bounded_context, "Chat");
    assert_eq!(
        envelope.changed_value_objects_json,
        r#"{"Root":{"value":"Привет 😀"}}"#
    );

    let json = envelope.to_json().unwrap();
    let wire: serde_json::Value = serde_json::from_str(&json).unwrap();
    let object = wire.as_object().unwrap();
    assert_eq!(object.len(), 11);
    for key in [
        "aggregateId",
        "version",
        "correlationToken",
        "boundedContext",
        "commandName",
        "subjectName",
        "commandVersion",
        "changedValueObjectsJson",
        "result",
        "reason",
        "createdAt",
    ] {
        assert!(object.contains_key(key), "missing wire field {key}");
    }
    assert!(wire["changedValueObjectsJson"].is_string());
    assert_eq!(wire["createdAt"], "2025-01-02T03:04:05.1234567Z");
    assert!(!json.contains("MessageRoot"));

    let decoded = DomainEventEnvelope::from_json(&json).unwrap();
    assert_eq!(decoded, envelope);
    let restored = decoded.to_event::<Chat>(&serializer()).unwrap();
    assert_eq!(restored.id, original.id);
    assert_eq!(restored.version, original.version);
    assert_eq!(restored.command, original.command);
    assert_eq!(restored.result, original.result);
    assert_eq!(restored.reason, original.reason);
    assert_eq!(restored.context_name, "Chat");
    assert_eq!(restored.microservice_version, 3);
    assert_eq!(
        restored.changed_value_objects["Root"].downcast_ref::<Name>(),
        Some(&Name {
            value: "Привет 😀".to_owned(),
        })
    );
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
#[serde(transparent)]
struct DynamicValue(serde_json::Value);

#[test]
fn reads_real_dotnet_golden_and_preserves_raw_dictionary_values() {
    let mut registry = ValueObjectTypeRegistry::new();
    for key in [
        "Root",
        "Text",
        "To",
        "Attachments",
        "Reply",
        "ExtendedFields",
        "ReadReceipts",
    ] {
        registry.register_at::<DynamicValue>(key, "DynamicValue");
    }
    let serializer = JsonEnvelopeValueObjectSerializer::new(registry);
    let envelope =
        DomainEventEnvelope::from_json(include_str!("../tests/golden/dotnet-domain-event.json"))
            .unwrap();
    assert_eq!(envelope.bounded_context, "Chat");
    assert_eq!(envelope.result, "WithWarnings");
    assert_eq!(envelope.reason, "test warning");

    let restored = envelope.to_event::<Chat>(&serializer).unwrap();
    assert_eq!(restored.version, 1_764_999_999_000);
    assert_eq!(restored.command.version, 1_765_000_000_000);
    assert_eq!(restored.changed_value_objects.len(), 7);
    assert_eq!(
        restored.changed_value_objects["Text"].downcast_ref::<DynamicValue>(),
        Some(&DynamicValue(serde_json::json!({"value": "Привет 😀"})))
    );

    let wire = DomainEventEnvelope::from_event(&restored, &serializer).unwrap();
    let original_dictionary: serde_json::Value =
        serde_json::from_str(&envelope.changed_value_objects_json).unwrap();
    let restored_dictionary: serde_json::Value =
        serde_json::from_str(&wire.changed_value_objects_json).unwrap();
    assert_eq!(restored_dictionary, original_dictionary);
    assert!(wire.changed_value_objects_json.starts_with('{'));
}

#[test]
fn to_event_also_accepts_versioned_envelope_through_compat_deserializer() {
    let mut envelope = DomainEventEnvelope::from_event(&event(), &serializer()).unwrap();
    envelope.changed_value_objects_json =
        r#"[{"key":"Root","type":"MessageRoot","payload":{"value":"array"}}]"#.to_owned();
    let restored = envelope.to_event::<Chat>(&serializer()).unwrap();
    assert_eq!(
        restored.changed_value_objects["Root"].downcast_ref::<Name>(),
        Some(&Name {
            value: "array".to_owned(),
        })
    );
}

#[test]
fn mapping_rejects_bad_result_unknown_key_and_wrong_context() {
    let mut envelope = DomainEventEnvelope::from_event(&event(), &serializer()).unwrap();
    envelope.result = "0".to_owned();
    assert!(matches!(
        envelope.to_event::<Chat>(&serializer()),
        Err(EventMappingError::UnknownDomainOperationResult(value)) if value == "0"
    ));

    envelope.result = "Success".to_owned();
    envelope.changed_value_objects_json = r#"{"Unregistered":{"value":"x"}}"#.to_owned();
    assert!(matches!(
        envelope.to_event::<Chat>(&serializer()),
        Err(EventMappingError::ValueObjectSerialization(
            SerializationError::UnknownKey(key)
        )) if key == "Unregistered"
    ));

    envelope.changed_value_objects_json = "{}".to_owned();
    envelope.bounded_context = "IChat".to_owned();
    assert!(matches!(
        envelope.to_event::<Chat>(&serializer()),
        Err(EventMappingError::BoundedContextMismatch { expected, actual })
            if expected == "Chat" && actual == "IChat"
    ));
    assert!(matches!(
        DomainEventEnvelope::from_json("{not-json"),
        Err(EventMappingError::Json(_))
    ));
}

#[test]
fn topic_uses_marker_type_name_not_context_description() {
    assert_eq!(
        topic_name_for::<IChat>("domain-events"),
        "domain-events.ichat"
    );
    assert_eq!(
        topic_name_for::<Chat>("domain-events"),
        "domain-events.chat"
    );

    let options = KafkaEventBusOptions::default();
    assert_eq!(options.bootstrap_servers, "localhost:9092");
    assert_eq!(options.topic_prefix, "domain-events");
    assert_eq!(options.group_id, "default-group");
    assert_eq!(options.auto_offset_reset, AutoOffsetReset::Earliest);
    assert_eq!(options.assigned_partitions, None);
    assert_eq!(options.topic_for::<IChat>(), "domain-events.ichat");
}

#[test]
fn options_validate_addresses_prefix_and_group() {
    let mut options = KafkaEventBusOptions {
        bootstrap_servers: " first:9092, second:9093 ".to_owned(),
        ..KafkaEventBusOptions::default()
    };
    assert_eq!(
        options.bootstrap_hosts().unwrap(),
        ["first:9092".to_owned(), "second:9093".to_owned()]
    );
    options.bootstrap_servers = " , ".to_owned();
    assert!(options.validate().is_err());
    options.bootstrap_servers = "localhost:9092".to_owned();
    options.topic_prefix = " ".to_owned();
    assert!(options.validate().is_err());
    options.topic_prefix = "domain-events".to_owned();
    options.group_id = String::new();
    assert!(options.validate().is_err());
}

#[test]
fn partition_assignment_is_explicit_and_checked_against_topic_metadata() {
    let valid = KafkaEventBusOptions {
        assigned_partitions: Some(vec![0, 2]),
        ..KafkaEventBusOptions::default()
    };
    assert!(valid.validate().is_ok());
    assert_eq!(
        crate::options::select_partitions(&[0, 1, 2], valid.assigned_partitions.as_deref())
            .unwrap(),
        [0, 2]
    );
    assert_eq!(
        crate::options::select_partitions(&[0, 1, 2], None).unwrap(),
        [0, 1, 2]
    );
    assert!(crate::options::select_partitions(&[0, 1], Some(&[2])).is_err());

    for partitions in [vec![], vec![-1], vec![0, 0]] {
        let invalid = KafkaEventBusOptions {
            assigned_partitions: Some(partitions),
            ..KafkaEventBusOptions::default()
        };
        assert!(invalid.validate().is_err());
    }
}

type Calls = Arc<StdMutex<Vec<String>>>;

struct RecordingHandler {
    name: &'static str,
    role: EventHandlerRole,
    calls: Calls,
    failure: bool,
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for RecordingHandler {
    fn role(&self) -> EventHandlerRole {
        self.role
    }

    async fn handle(&self, _event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        self.calls.lock().unwrap().push(self.name.to_owned());
        if self.failure {
            Err(EventHandlerError::Failure(format!("{} failed", self.name)))
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct RecordingOffsetStore {
    calls: Calls,
    commits: StdMutex<Vec<(String, String, i32, i64)>>,
    fail_commit: bool,
}

#[async_trait]
impl KafkaOffsetStore for RecordingOffsetStore {
    async fn load(
        &self,
        _group_id: &str,
        _topic: &str,
        _partition: i32,
    ) -> Result<Option<i64>, EventBusError> {
        Ok(None)
    }

    async fn commit(
        &self,
        group_id: &str,
        topic: &str,
        partition: i32,
        next_offset: i64,
    ) -> Result<(), EventBusError> {
        self.calls.lock().unwrap().push("commit".to_owned());
        if self.fail_commit {
            return Err(EventBusError::Failure("commit failed".to_owned()));
        }
        self.commits.lock().unwrap().push((
            group_id.to_owned(),
            topic.to_owned(),
            partition,
            next_offset,
        ));
        Ok(())
    }
}

fn handler(
    name: &'static str,
    role: EventHandlerRole,
    calls: &Calls,
    failure: bool,
) -> Arc<dyn AsyncDomainEventHandler<Chat>> {
    Arc::new(RecordingHandler {
        name,
        role,
        calls: Arc::clone(calls),
        failure,
    })
}

#[tokio::test]
async fn dispatch_commits_after_durable_and_then_starts_projection() {
    let calls = Calls::default();
    let store = Arc::new(RecordingOffsetStore {
        calls: Arc::clone(&calls),
        ..RecordingOffsetStore::default()
    });
    let dispatcher = Dispatcher::new("group".to_owned(), store.clone());
    dispatcher
        .add_handler(handler(
            "durable-1",
            EventHandlerRole::Durable,
            &calls,
            false,
        ))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "projection",
            EventHandlerRole::Projection,
            &calls,
            false,
        ))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "durable-2",
            EventHandlerRole::Durable,
            &calls,
            false,
        ))
        .unwrap();

    dispatcher
        .dispatch(event(), "domain-events.chat", 2, 41)
        .await
        .unwrap();
    dispatcher.wait_for_idle().await;

    assert_eq!(
        *calls.lock().unwrap(),
        ["durable-1", "durable-2", "commit", "projection"]
    );
    assert_eq!(
        *store.commits.lock().unwrap(),
        [("group".to_owned(), "domain-events.chat".to_owned(), 2, 42)]
    );
}

#[tokio::test]
async fn durable_failure_blocks_later_handlers_projection_and_commit() {
    let calls = Calls::default();
    let store = Arc::new(RecordingOffsetStore {
        calls: Arc::clone(&calls),
        ..RecordingOffsetStore::default()
    });
    let dispatcher = Dispatcher::new("group".to_owned(), store.clone());
    dispatcher
        .add_handler(handler(
            "durable-1",
            EventHandlerRole::Durable,
            &calls,
            false,
        ))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "durable-fail",
            EventHandlerRole::Durable,
            &calls,
            true,
        ))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "durable-2",
            EventHandlerRole::Durable,
            &calls,
            false,
        ))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "projection",
            EventHandlerRole::Projection,
            &calls,
            false,
        ))
        .unwrap();

    let error = dispatcher
        .dispatch(event(), "domain-events.chat", 0, 7)
        .await
        .unwrap_err();
    dispatcher.wait_for_idle().await;

    assert!(error.to_string().contains("durable-fail failed"));
    assert_eq!(*calls.lock().unwrap(), ["durable-1", "durable-fail"]);
    assert!(store.commits.lock().unwrap().is_empty());
}

#[tokio::test]
async fn commit_failure_blocks_projections() {
    let calls = Calls::default();
    let store = Arc::new(RecordingOffsetStore {
        calls: Arc::clone(&calls),
        fail_commit: true,
        ..RecordingOffsetStore::default()
    });
    let dispatcher = Dispatcher::new("group".to_owned(), store);
    dispatcher
        .add_handler(handler("durable", EventHandlerRole::Durable, &calls, false))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "projection",
            EventHandlerRole::Projection,
            &calls,
            false,
        ))
        .unwrap();

    let error = dispatcher
        .dispatch(event(), "domain-events.chat", 0, 0)
        .await
        .unwrap_err();
    dispatcher.wait_for_idle().await;

    assert!(error.to_string().contains("commit failed"));
    assert_eq!(*calls.lock().unwrap(), ["durable", "commit"]);
}

#[tokio::test]
async fn projection_failure_is_logged_without_failing_dispatch_or_commit() {
    let calls = Calls::default();
    let store = Arc::new(RecordingOffsetStore {
        calls: Arc::clone(&calls),
        ..RecordingOffsetStore::default()
    });
    let dispatcher = Dispatcher::new("group".to_owned(), store.clone());
    dispatcher
        .add_handler(handler(
            "projection-fail",
            EventHandlerRole::Projection,
            &calls,
            true,
        ))
        .unwrap();

    dispatcher
        .dispatch(event(), "domain-events.chat", 0, 9)
        .await
        .unwrap();
    dispatcher.wait_for_idle().await;
    assert_eq!(*calls.lock().unwrap(), ["commit", "projection-fail"]);
    assert_eq!(store.commits.lock().unwrap()[0].3, 10);
}

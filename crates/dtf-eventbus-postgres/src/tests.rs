use std::{
    sync::{Arc, Mutex as StdMutex},
    time::Duration,
};

use async_trait::async_trait;
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, BoundedContextDescription, CommandToAggregate,
    DomainEventData, DomainOperationResult, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, ValueObjectMap, ValueObjectTypeRegistry,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{postgres::Dispatcher, DomainEventEnvelope, EventMappingError};

enum RustMarkerName {}
impl BoundedContext for RustMarkerName {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "Chat",
            microservice_version: 3,
        }
    }
}

enum AnotherRustMarkerName {}
impl BoundedContext for AnotherRustMarkerName {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "Chat",
            microservice_version: 4,
        }
    }
}

enum OtherContext {}
impl BoundedContext for OtherContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "IChat",
            microservice_version: 1,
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

fn event() -> DomainEventData<RustMarkerName> {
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
fn shared_codec_roundtrip_uses_raw_dictionary_and_description_context() {
    let original = event();
    let envelope = DomainEventEnvelope::from_event(&original, &serializer()).unwrap();
    assert_eq!(envelope.bounded_context, "Chat");
    assert_eq!(envelope.version, 41);
    assert_eq!(envelope.command_version, 42);
    assert_eq!(
        envelope.changed_value_objects_json,
        r#"{"Root":{"value":"Привет 😀"}}"#
    );

    let decoded = DomainEventEnvelope::from_json(&envelope.to_json().unwrap()).unwrap();
    // A different Rust marker with the same description is the same wire context.
    let restored = decoded
        .to_event::<AnotherRustMarkerName>(&serializer())
        .unwrap();
    assert_eq!(restored.context_name, "Chat");
    assert_eq!(restored.microservice_version, 4);
    assert_eq!(restored.command, original.command);
    assert_eq!(
        restored.changed_value_objects["Root"].downcast_ref::<Name>(),
        Some(&Name {
            value: "Привет 😀".to_owned(),
        })
    );

    assert!(matches!(
        decoded.to_event::<OtherContext>(&serializer()),
        Err(EventMappingError::BoundedContextMismatch { expected, actual })
            if expected == "IChat" && actual == "Chat"
    ));
}

#[test]
fn shared_codec_rejects_invalid_result_and_json() {
    let mut envelope = DomainEventEnvelope::from_event(&event(), &serializer()).unwrap();
    envelope.result = "0".to_owned();
    assert!(matches!(
        envelope.to_event::<RustMarkerName>(&serializer()),
        Err(EventMappingError::UnknownDomainOperationResult(value)) if value == "0"
    ));
    assert!(matches!(
        DomainEventEnvelope::from_json("{not-json"),
        Err(EventMappingError::Json(_))
    ));
}

type Calls = Arc<StdMutex<Vec<String>>>;

struct RecordingHandler {
    name: &'static str,
    role: EventHandlerRole,
    calls: Calls,
    failure: bool,
    delay: Duration,
}

#[async_trait]
impl AsyncDomainEventHandler<RustMarkerName> for RecordingHandler {
    fn role(&self) -> EventHandlerRole {
        self.role
    }

    async fn handle(
        &self,
        _event: Arc<DomainEventData<RustMarkerName>>,
    ) -> Result<(), EventHandlerError> {
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        self.calls.lock().unwrap().push(self.name.to_owned());
        if self.failure {
            Err(EventHandlerError::Failure(format!("{} failed", self.name)))
        } else {
            Ok(())
        }
    }
}

fn handler(
    name: &'static str,
    role: EventHandlerRole,
    calls: &Calls,
    failure: bool,
) -> Arc<dyn AsyncDomainEventHandler<RustMarkerName>> {
    delayed_handler(name, role, calls, failure, Duration::ZERO)
}

fn delayed_handler(
    name: &'static str,
    role: EventHandlerRole,
    calls: &Calls,
    failure: bool,
    delay: Duration,
) -> Arc<dyn AsyncDomainEventHandler<RustMarkerName>> {
    Arc::new(RecordingHandler {
        name,
        role,
        calls: Arc::clone(calls),
        failure,
        delay,
    })
}

#[tokio::test]
async fn durable_handlers_finish_before_commit_and_projections_start_after_it() {
    let calls = Calls::default();
    let dispatcher = Dispatcher::default();
    dispatcher
        .add_handler(handler(
            "durable-1",
            EventHandlerRole::Durable,
            &calls,
            false,
        ))
        .unwrap();
    dispatcher
        .add_handler(delayed_handler(
            "projection",
            EventHandlerRole::Projection,
            &calls,
            false,
            Duration::from_millis(20),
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

    let pending = dispatcher.run_durable(event()).await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["durable-1", "durable-2"]);

    // This marker represents the processed_at transaction commit in poll_batch.
    calls.lock().unwrap().push("commit".to_owned());
    dispatcher.start_projections(pending).await;
    dispatcher.wait_for_idle().await;
    assert_eq!(
        *calls.lock().unwrap(),
        ["durable-1", "durable-2", "commit", "projection"]
    );
}

#[tokio::test]
async fn durable_failure_prevents_commit_later_handlers_and_projections() {
    let calls = Calls::default();
    let dispatcher = Dispatcher::default();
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

    let error = match dispatcher.run_durable(event()).await {
        Ok(_) => panic!("durable failure unexpectedly produced pending projections"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("durable-fail failed"));
    // No PendingProjections value exists, so the caller cannot mark or project it.
    assert_eq!(*calls.lock().unwrap(), ["durable-1", "durable-fail"]);
    dispatcher.wait_for_idle().await;
    assert_eq!(*calls.lock().unwrap(), ["durable-1", "durable-fail"]);
}

#[tokio::test]
async fn projection_failure_does_not_undo_a_successful_durable_dispatch() {
    let calls = Calls::default();
    let dispatcher = Dispatcher::default();
    dispatcher
        .add_handler(handler("durable", EventHandlerRole::Durable, &calls, false))
        .unwrap();
    dispatcher
        .add_handler(handler(
            "projection-fail",
            EventHandlerRole::Projection,
            &calls,
            true,
        ))
        .unwrap();

    let pending = dispatcher.run_durable(event()).await.unwrap();
    calls.lock().unwrap().push("commit".to_owned());
    dispatcher.start_projections(pending).await;
    dispatcher.wait_for_idle().await;
    assert_eq!(
        *calls.lock().unwrap(),
        ["durable", "commit", "projection-fail"]
    );
}

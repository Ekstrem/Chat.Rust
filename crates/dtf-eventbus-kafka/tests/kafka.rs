use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use dtf_eventbus_kafka::{
    AutoOffsetReset, DomainEventEnvelope, KafkaEventBus, KafkaEventBusOptions,
};
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, BoundedContextDescription, CommandToAggregate,
    DomainEventData, DomainOperationResult, EventBusConsumer, EventBusProducer, EventHandlerError,
    EventHandlerRole, JsonEnvelopeValueObjectSerializer, ValueObjectMap, ValueObjectTypeRegistry,
};
use rskafka::client::{partition::UnknownTopicHandling, ClientBuilder};
use serde::{Deserialize, Serialize};
use tokio::{sync::Notify, time::timeout};
use uuid::Uuid;

enum Chat {}
impl BoundedContext for Chat {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "Chat",
            microservice_version: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
struct Name {
    value: String,
}

#[derive(Debug, PartialEq, Eq)]
struct Received {
    id: Uuid,
    version: i64,
    command_version: i64,
    name: String,
}

struct RecordingHandler {
    role: EventHandlerRole,
    received: Arc<Mutex<Vec<Received>>>,
    notify: Arc<Notify>,
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for RecordingHandler {
    fn role(&self) -> EventHandlerRole {
        self.role
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        let name = event.changed_value_objects["Root"]
            .downcast_ref::<Name>()
            .expect("registered Name value object")
            .value
            .clone();
        self.received.lock().unwrap().push(Received {
            id: event.id,
            version: event.version,
            command_version: event.command.version,
            name,
        });
        self.notify.notify_one();
        Ok(())
    }
}

fn test_event(id: Uuid, correlation_token: Uuid) -> DomainEventData<Chat> {
    let mut changed = ValueObjectMap::new();
    changed.insert(
        "Root".to_owned(),
        Box::new(Name {
            value: "kafka-roundtrip".to_owned(),
        }),
    );
    DomainEventData::new(
        id,
        12,
        CommandToAggregate::commit(correlation_token, "Rename", "subject", 13),
        changed,
        DomainOperationResult::Success,
        String::new(),
    )
}

/// Real network test. Missing DTF_TEST_KAFKA, an unavailable broker, topic
/// creation failure, or missing delivery all fail rather than silently skip.
#[tokio::test]
#[ignore = "requires a real Kafka broker in DTF_TEST_KAFKA"]
async fn produce_fetch_dispatch_and_shutdown_against_real_kafka() {
    let bootstrap = std::env::var("DTF_TEST_KAFKA")
        .expect("DTF_TEST_KAFKA must contain an available Kafka bootstrap address");
    timeout(Duration::from_secs(45), async move {
        let prefix = format!("dtf-rust-test-{}", Uuid::new_v4().simple());
        let topic = format!("{prefix}.chat");
        let admin = ClientBuilder::new(vec![bootstrap.clone()])
            .build()
            .await
            .expect("Kafka broker must be reachable");
        admin
            .controller_client()
            .expect("controller client")
            .create_topic(topic.clone(), 1, 1, 10_000)
            .await
            .expect("create integration-test topic");

        let serializer = JsonEnvelopeValueObjectSerializer::new(
            ValueObjectTypeRegistry::new().with_at::<Name>("Root", "MessageRoot"),
        );
        let bus = KafkaEventBus::<Chat>::new(
            KafkaEventBusOptions {
                bootstrap_servers: bootstrap,
                topic_prefix: prefix,
                group_id: format!("dtf-test-{}", Uuid::new_v4().simple()),
                auto_offset_reset: AutoOffsetReset::Earliest,
                assigned_partitions: Some(vec![0]),
            },
            serializer,
        )
        .await
        .expect("connect event bus to Kafka");

        let durable_received = Arc::new(Mutex::new(Vec::new()));
        let projection_received = Arc::new(Mutex::new(Vec::new()));
        let durable_notify = Arc::new(Notify::new());
        let projection_notify = Arc::new(Notify::new());
        bus.subscribe(Arc::new(RecordingHandler {
            role: EventHandlerRole::Durable,
            received: Arc::clone(&durable_received),
            notify: Arc::clone(&durable_notify),
        }))
        .await
        .expect("start durable consumer");
        bus.subscribe(Arc::new(RecordingHandler {
            role: EventHandlerRole::Projection,
            received: Arc::clone(&projection_received),
            notify: Arc::clone(&projection_notify),
        }))
        .await
        .expect("register projection consumer");
        bus.start_consuming()
            .await
            .expect("start Kafka consumers after all subscriptions");

        let id = Uuid::new_v4();
        let correlation_token = Uuid::new_v4();
        bus.publish(test_event(id, correlation_token))
            .await
            .expect("await broker delivery acknowledgement");
        timeout(Duration::from_secs(15), durable_notify.notified())
            .await
            .expect("durable handler did not receive Kafka event");
        timeout(Duration::from_secs(15), projection_notify.notified())
            .await
            .expect("projection handler did not receive Kafka event");
        bus.shutdown().await.expect("graceful Kafka shutdown");

        for received in [&durable_received, &projection_received] {
            let received = received.lock().unwrap();
            assert_eq!(received.len(), 1);
            assert_eq!(received[0].id, id);
            assert_eq!(received[0].version, 12);
            assert_eq!(received[0].command_version, 13);
            assert_eq!(received[0].name, "kafka-roundtrip");
        }

        // Inspect the physical record independently of the consumer handlers.
        let partition = admin
            .partition_client(topic, 0, UnknownTopicHandling::Retry)
            .await
            .expect("raw partition client");
        let (records, _) = partition
            .fetch_records(0, 1..1024 * 1024, 1_000)
            .await
            .expect("fetch published record");
        assert_eq!(records.len(), 1);
        let record = &records[0].record;
        let expected_key = correlation_token.to_string();
        assert_eq!(record.key.as_deref(), Some(expected_key.as_bytes()));
        let json = std::str::from_utf8(record.value.as_ref().unwrap()).unwrap();
        let envelope = DomainEventEnvelope::from_json(json).unwrap();
        assert_eq!(envelope.aggregate_id, id);
        assert_eq!(envelope.version, 12);
        assert_eq!(envelope.command_version, 13);
        assert_eq!(
            envelope.changed_value_objects_json,
            r#"{"Root":{"value":"kafka-roundtrip"}}"#
        );
    })
    .await
    .expect("real Kafka integration test timed out");
}

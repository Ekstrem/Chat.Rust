use dtf_eventbus_kafka::DomainEventEnvelope;
use messages_domain::{Chat, MessageRoot, MessageText};
use messages_domain_services::chat_value_object_serializer;

#[test]
fn actual_dotnet_kafka_envelope_restores_chat_domain_types() {
    let envelope = DomainEventEnvelope::from_json(include_str!(
        "../../../../DigiTFactory.Rust.Libraries/crates/dtf-eventbus-kafka/tests/golden/dotnet-domain-event.json"
    ))
    .unwrap();
    let event = envelope
        .to_event::<Chat>(&chat_value_object_serializer())
        .unwrap();
    assert_eq!(event.context_name, "Chat");
    assert_eq!(event.command.command_name, "SendMessage");
    assert_eq!(event.changed_value_objects.len(), 7);
    assert_eq!(
        event.changed_value_objects["Root"]
            .downcast_ref::<MessageRoot>()
            .unwrap()
            .product,
        "Chat"
    );
    assert_eq!(
        event.changed_value_objects["Text"]
            .downcast_ref::<MessageText>()
            .unwrap()
            .value,
        "Привет 😀"
    );
}

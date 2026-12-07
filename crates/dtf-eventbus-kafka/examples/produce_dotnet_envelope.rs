use dtf_eventbus_kafka::DomainEventEnvelope;
use dtf_seedworks::{
    BoundedContext, CommandToAggregate, DomainEventData, DomainOperationResult,
    JsonEnvelopeValueObjectSerializer, ValueObject, ValueObjectMap, ValueObjectTypeRegistry,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, BoundedContext)]
#[bounded_context(name = "Chat", version = 1)]
enum ProbeContext {}

#[derive(Debug, Clone, Serialize, Deserialize, ValueObject)]
#[serde(transparent)]
struct DynamicValue(serde_json::Value);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().collect::<Vec<_>>();
    if args.len() != 3 {
        return Err("usage: produce_dotnet_envelope <vo-envelope.json> <output.json>".into());
    }
    let input: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&args[1])?)?;
    let mut registry = ValueObjectTypeRegistry::new();
    let mut values = ValueObjectMap::new();
    for item in input.as_array().expect("VO envelope array") {
        let key = item["key"].as_str().expect("envelope key");
        registry.register_at::<DynamicValue>(key, "DynamicValue");
        values.insert(
            key.to_owned(),
            Box::new(DynamicValue(item["payload"].clone())),
        );
    }
    let event = DomainEventData::<ProbeContext>::new(
        Uuid::parse_str("10000000-0000-0000-0000-000000000001")?,
        1764999999000,
        CommandToAggregate::commit(
            Uuid::parse_str("20000000-0000-0000-0000-000000000002")?,
            "SendMessage",
            "@BE",
            1765000000000,
        ),
        values,
        DomainOperationResult::WithWarnings,
        "test warning".to_owned(),
    );
    let serializer = JsonEnvelopeValueObjectSerializer::new(registry);
    let envelope = DomainEventEnvelope::from_event(&event, &serializer)?;
    std::fs::write(&args[2], envelope.to_json()?)?;
    Ok(())
}

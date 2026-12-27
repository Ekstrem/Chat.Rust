use agents_domain::{AgentRoot, AgentState, SessionBinding};
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, ValueObjectTypeRegistry};

pub fn agents_value_object_registry() -> ValueObjectTypeRegistry {
    let mut registry = ValueObjectTypeRegistry::new();
    registry
        .register_at::<AgentRoot>("Root", "AgentRoot")
        .register_at::<SessionBinding>("SessionBinding", "SessionBinding")
        .register_at::<AgentState>("State", "AgentState");
    registry
}

pub fn agents_value_object_serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(agents_value_object_registry())
}

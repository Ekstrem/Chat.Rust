use access_control_domain::{
    AccessManager, AccessManagerList, AccessTarget, AgentAccessRoot, ReadAccess, Throttle,
    TopicDelegation, TopicDelegationList, WriteAccess,
};
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, ValueObjectTypeRegistry};

pub fn access_control_value_object_registry() -> ValueObjectTypeRegistry {
    let mut registry = ValueObjectTypeRegistry::new();
    registry
        .register_at::<AgentAccessRoot>("Root", "AgentAccessRoot")
        .register_at::<WriteAccess>("WriteAccess", "WriteAccess")
        .register_at::<ReadAccess>("ReadAccess", "ReadAccess")
        .register::<AccessTarget>("AccessTarget")
        .register::<Throttle>("Throttle")
        .register_at::<TopicDelegationList>("Delegations", "TopicDelegationList")
        .register::<TopicDelegation>("TopicDelegation")
        .register_at::<AccessManagerList>("Managers", "AccessManagerList")
        .register::<AccessManager>("AccessManager");
    registry
}

pub fn access_control_value_object_serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(access_control_value_object_registry())
}

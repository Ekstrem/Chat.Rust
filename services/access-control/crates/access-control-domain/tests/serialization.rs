use access_control_domain::{
    AccessControl, AccessManager, AccessManagerList, AccessTarget, AgentAccessAnemicModel,
    AgentAccessRoot, ReadAccess, Throttle, TopicDelegation, TopicDelegationList, TopicKind,
    WriteAccess,
};
use dtf_seedworks::{
    serde_json::{self, Value},
    uuid::Uuid,
    AnemicModel, BoundedContext, JsonEnvelopeValueObjectSerializer, ValueObjectTypeRegistry,
};

fn serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(
        ValueObjectTypeRegistry::new()
            .with_at::<AgentAccessRoot>("Root", "AgentAccessRoot")
            .with_at::<WriteAccess>("WriteAccess", "WriteAccess")
            .with_at::<ReadAccess>("ReadAccess", "ReadAccess")
            .with_at::<TopicDelegationList>("Delegations", "TopicDelegationList")
            .with_at::<AccessManagerList>("Managers", "AccessManagerList"),
    )
}

#[test]
fn topic_kind_with_numeric_serde_accepts_only_defined_numbers() {
    for (kind, number) in [
        (TopicKind::Question, "0"),
        (TopicKind::Card, "1"),
        (TopicKind::Thread, "2"),
    ] {
        assert_eq!(serde_json::to_string(&kind).unwrap(), number);
        assert_eq!(serde_json::from_str::<TopicKind>(number).unwrap(), kind);
    }
    assert_eq!(TopicKind::default(), TopicKind::Question);
    assert!(serde_json::from_str::<TopicKind>("3").is_err());
    assert!(serde_json::from_str::<TopicKind>("\"Card\"").is_err());
}

#[test]
fn access_control_marker_has_stable_name_and_version() {
    let description = AccessControl::description();
    assert_eq!(description.context_name, "IAccessControl");
    assert_eq!(description.microservice_version, 1);
}

#[test]
fn default_empty_model_has_no_value_object_diff() {
    let model = AgentAccessAnemicModel::default_empty(Uuid::new_v4());
    assert!(model.value_objects().is_empty());
    assert!(!AgentAccessAnemicModel::new(Uuid::new_v4())
        .value_objects()
        .is_empty());
}

#[test]
fn dotnet_golden_envelope_roundtrips_all_registered_value_objects() {
    let golden =
        include_str!("../../../../../docs/Discovery/AccessControl/golden/vo-envelope.json");
    let serializer = serializer();
    let decoded = serializer.deserialize(golden).unwrap();

    assert_eq!(decoded.len(), 5);
    let root = decoded["Root"]
        .as_any()
        .downcast_ref::<AgentAccessRoot>()
        .unwrap();
    assert_eq!(root, &AgentAccessRoot::create_instance("Chat", "@BE"));
    let delegations = decoded["Delegations"]
        .as_any()
        .downcast_ref::<TopicDelegationList>()
        .unwrap();
    assert_eq!(delegations.items[0].topic_kind, TopicKind::Card);
    assert!(golden.contains("\"topicKind\":1"));

    let encoded = serializer.serialize(&decoded).unwrap();
    let actual = serde_json::from_str::<Value>(&encoded).unwrap();
    let expected = serde_json::from_str::<Value>(golden).unwrap();
    let by_key = |value: &Value| {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["key"].as_str().unwrap().to_owned(),
                    (entry["type"].clone(), entry["payload"].clone()),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(by_key(&actual), by_key(&expected));
}

#[test]
fn public_constructors_create_dotnet_compatible_golden_model() {
    let model = AgentAccessAnemicModel {
        id: Uuid::new_v4(),
        version: 1_796_700_000_000,
        command_name: "GrantWriteAccess".into(),
        subject_name: "@LM@Chat".into(),
        correlation_token: Uuid::nil(),
        root: AgentAccessRoot::create_instance("Chat", "@BE"),
        write_access: WriteAccess::create_instance(vec![AccessTarget::create_instance(
            "@TE@Chat",
            1_796_700_000_000,
            1_796_786_399_000,
            None,
            Some(Throttle::create_instance(10, 2, 60_000, "@LM")),
        )]),
        read_access: ReadAccess::create_instance(vec![AccessTarget::create_instance(
            "Chat",
            1_796_700_000_000,
            1_796_786_399_000,
            None,
            None,
        )]),
        delegations: TopicDelegationList::create_instance(vec![TopicDelegation::create_instance(
            "@AR@Chat",
            TopicKind::Card,
            "MRD-001",
            "Chat",
            1_796_786_399_000,
            None,
            None,
        )]),
        managers: AccessManagerList::create_instance(vec![
            AccessManager::create_instance("@EX", 1_796_700_000_000),
            AccessManager::create_instance("@LM", 1_796_700_000_000),
        ]),
        is_default: false,
    };

    let encoded = serializer().serialize(&model.value_objects()).unwrap();
    let expected: Value = serde_json::from_str(include_str!(
        "../../../../../docs/Discovery/AccessControl/golden/vo-envelope.json"
    ))
    .unwrap();
    let actual: Value = serde_json::from_str(&encoded).unwrap();
    let payload = |value: &Value, key: &str| {
        value
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["key"] == key)
            .unwrap()["payload"]
            .clone()
    };
    for key in [
        "Root",
        "WriteAccess",
        "ReadAccess",
        "Delegations",
        "Managers",
    ] {
        assert_eq!(payload(&actual, key), payload(&expected, key));
    }
}

use dtf_seedworks::{
    AggregateOperation, AnemicModel, BoundedContext, BusinessOperationAssertion,
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult, JsonEnvelopeValueObjectSerializer, ValueObject, ValueObjectTypeRegistry,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, BoundedContext)]
#[bounded_context(name = "Test", version = 7)]
enum TestContext {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
struct Name {
    value: String,
}

#[derive(Debug, Clone, AnemicModel)]
#[bounded_context = "TestContext"]
struct TestModel {
    id: Uuid,
    version: i64,
    correlation_token: Uuid,
    command_name: String,
    subject_name: String,
    #[vo(key = "Name")]
    name: Name,
}

impl TestModel {
    fn new(name: &str) -> Self {
        Self {
            id: Uuid::new_v4(),
            version: 10,
            correlation_token: Uuid::new_v4(),
            command_name: "Rename".to_owned(),
            subject_name: "@Test".to_owned(),
            name: Name {
                value: name.to_owned(),
            },
        }
    }
}

#[test]
fn derives_generate_context_and_value_object_map() {
    let model = TestModel::new("before");
    let description = TestContext::description();
    assert_eq!(description.context_name, "Test");
    assert_eq!(description.microservice_version, 7);
    let objects = model.value_objects();
    assert_eq!(
        objects["Name"].downcast_ref::<Name>().unwrap().value,
        "before"
    );
}

#[test]
fn json_envelope_is_dotnet_compatible_and_roundtrips() {
    let registry = ValueObjectTypeRegistry::new().with::<Name>("Name");
    let serializer = JsonEnvelopeValueObjectSerializer::new(registry);
    let model = TestModel::new("Привет");
    let json = serializer.serialize(&model.value_objects()).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value[0]["key"], "Name");
    assert_eq!(value[0]["type"], "Name");
    assert_eq!(value[0]["payload"]["value"], "Привет");

    let restored = serializer.deserialize(&json).unwrap();
    assert_eq!(restored["Name"].downcast_ref::<Name>(), Some(&model.name));
}

#[test]
fn operation_diff_and_event_follow_seedworks() {
    let aggregate = TestModel::new("before");
    let mut candidate = aggregate.clone();
    candidate.name.value = "after".to_owned();
    candidate.version = 11;
    let result =
        AggregateOperation::<TestContext>::commit(&aggregate, candidate).without_validation();
    assert_eq!(result.result(), DomainOperationResult::Success);
    let event = result.event();
    assert_eq!(event.id, aggregate.id);
    assert_eq!(event.version, 10, "acted-on version");
    assert_eq!(event.command.version, 11, "resulting version");
    assert_eq!(event.context_name, "Test");
    assert_eq!(event.changed_value_objects.len(), 1);
}

#[derive(Default)]
struct RejectCommand;

impl BusinessOperationSpecification<TestContext, TestModel> for RejectCommand {
    fn is_satisfied_by(&self, _: &BusinessOperationData<TestContext, TestModel>) -> bool {
        false
    }
    fn reason(&self) -> &str {
        "command rejected"
    }
    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}
impl BusinessOperationValidator<TestContext, TestModel> for RejectCommand {}

#[derive(Default)]
struct WarningAssertion;

impl BusinessOperationSpecification<TestContext, TestModel> for WarningAssertion {
    fn is_satisfied_by(&self, _: &BusinessOperationData<TestContext, TestModel>) -> bool {
        false
    }
    fn reason(&self) -> &str {
        "state warning"
    }
    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::WithWarnings
    }
}
impl BusinessOperationAssertion<TestContext, TestModel> for WarningAssertion {}

#[test]
fn blocking_command_skips_state_assertions_and_has_no_event() {
    let aggregate = TestModel::new("before");
    let candidate = aggregate.clone();
    let result = AggregateOperation::<TestContext>::commit(&aggregate, candidate)
        .validate_command::<RejectCommand>()
        .validate_state::<WarningAssertion>()
        .to_aggregate_result();
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert_eq!(result.reasons(), &["command rejected"]);
    assert!(result.try_event().is_err());
}

#[test]
fn warning_assertion_produces_publishable_result() {
    let aggregate = TestModel::new("same");
    let result = AggregateOperation::<TestContext>::commit(&aggregate, aggregate.clone())
        .without_command_validation()
        .validate_state::<WarningAssertion>()
        .to_aggregate_result();
    assert_eq!(result.result(), DomainOperationResult::WithWarnings);
    assert_eq!(result.reasons(), &["state warning"]);
    assert!(result.try_event().is_ok());
}

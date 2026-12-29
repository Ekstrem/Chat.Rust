use agents_domain::{
    AgentAggregate, AgentAnemicModel, AgentResult, AgentState, AgentsContractMode, Aggregate,
    DomainOperationResult,
};
use dtf_seedworks::{uuid::Uuid, AnemicModel, CommandToAggregate};

fn command(name: &str, actor: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, actor, version)
}

fn empty() -> Aggregate {
    Aggregate::create_instance(AgentAnemicModel::default_empty(Uuid::new_v4()))
}

fn model(result: &AgentResult) -> AgentAnemicModel {
    result.business_operation_data().model().clone()
}

fn next(result: &AgentResult) -> Aggregate {
    Aggregate::create_instance(model(result))
}

fn registered() -> AgentResult {
    empty().register_session(
        &command("RegisterSession", "@BE@Chat", 1_000),
        "Chat",
        "@BE",
        "session-a",
    )
}

fn assert_exception(result: &AgentResult, expected: &str) {
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert!(!result.is_publishable());
    assert!(result.try_event().is_err());
    assert!(
        result
            .reasons()
            .iter()
            .any(|reason| reason.contains(expected)),
        "{:?}",
        result.reasons()
    );
}

#[test]
fn contract_mode_parses_only_exact_split_and_legacy_values() {
    assert_eq!(AgentsContractMode::default(), AgentsContractMode::Split);
    assert_eq!(
        AgentsContractMode::parse("split"),
        Ok(AgentsContractMode::Split)
    );
    assert_eq!(
        AgentsContractMode::parse("legacy"),
        Ok(AgentsContractMode::Legacy)
    );
    for invalid in [
        "", "Split", "Legacy", " split", "split ", " legacy", "legacy ",
    ] {
        assert!(
            AgentsContractMode::parse(invalid).is_err(),
            "unexpected accepted mode {invalid:?}"
        );
    }
}

#[test]
fn legacy_missing_identity_deregister_is_an_exact_successful_noop() {
    let initial = AgentAnemicModel::default_empty(Uuid::new_v4());
    let command = command("DeregisterSession", "@BE@Chat", 1_000);
    let split = Aggregate::create_instance(initial.clone()).deregister_session(&command);
    assert_exception(&split, "product/role");

    let legacy = Aggregate::create_instance_with_mode(initial.clone(), AgentsContractMode::Legacy)
        .deregister_session(&command);
    assert_eq!(legacy.result(), DomainOperationResult::Success);
    assert_eq!(model(&legacy), initial);
    assert!(legacy.reasons().is_empty());
    assert!(legacy.changed_value_objects().is_empty());
    assert!(!legacy.is_publishable());
    assert!(legacy.try_event().is_err());

    let mut removed = initial;
    removed.state = AgentState::removed();
    let removed_result = Aggregate::create_instance_with_mode(removed, AgentsContractMode::Legacy)
        .deregister_session(&command);
    assert_exception(&removed_result, "Removed");
}

#[test]
fn first_register_creates_bound_state_and_registered_at_is_version() {
    let result = registered();
    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(
        (created.root.product.as_str(), created.root.role.as_str()),
        ("Chat", "@BE")
    );
    assert!(created.state.is_bound());
    assert_eq!(created.version, 1_000);
    assert_eq!(created.binding().unwrap().session_id, "session-a");
    assert_eq!(created.binding().unwrap().registered_at, 1_000);
    for key in ["Root", "SessionBinding", "State"] {
        assert!(result.changed_value_objects().contains_key(key));
    }
}

#[test]
fn same_binding_is_successful_noop_without_event_or_new_correlation() {
    let first = registered();
    let token = model(&first).correlation_token;
    let repeated = next(&first).register_session(
        &command("RegisterSession", "@other", 2_000),
        "Chat",
        "@BE",
        "session-a",
    );
    assert_eq!(repeated.result(), DomainOperationResult::Success);
    assert!(repeated.changed_value_objects().is_empty());
    assert_eq!(model(&repeated).version, model(&first).version);
    assert_eq!(model(&repeated).correlation_token, token);
}

#[test]
fn rebind_replaces_only_session_binding() {
    let first = registered();
    let rebound = next(&first).register_session(
        &command("RegisterSession", "@BE@Chat", 2_000),
        "Chat",
        "@BE",
        "session-b",
    );
    assert_eq!(rebound.result(), DomainOperationResult::Success);
    assert_eq!(model(&rebound).root, model(&first).root);
    assert_eq!(model(&first).binding().unwrap().session_id, "session-a");
    assert_eq!(model(&rebound).binding().unwrap().session_id, "session-b");
    assert_eq!(model(&rebound).binding().unwrap().registered_at, 2_000);
    assert_eq!(rebound.changed_value_objects().len(), 1);
    assert!(rebound
        .changed_value_objects()
        .contains_key("SessionBinding"));
}

#[test]
fn deregister_and_existing_unbound_follow_distinct_noop_rules() {
    let first = registered();
    let unbound = next(&first).deregister_session(&command("DeregisterSession", "@BE@Chat", 2_000));
    assert_eq!(unbound.result(), DomainOperationResult::Success);
    assert!(model(&unbound).state.is_unbound());
    assert!(model(&unbound).binding().is_none());
    assert!(unbound
        .changed_value_objects()
        .contains_key("SessionBinding"));
    let repeated =
        next(&unbound).deregister_session(&command("DeregisterSession", "@BE@Chat", 3_000));
    assert_eq!(repeated.result(), DomainOperationResult::Success);
    assert!(repeated.changed_value_objects().is_empty());
    assert_eq!(model(&repeated).version, model(&unbound).version);
    let missing = empty().deregister_session(&command("DeregisterSession", "", 1_000));
    assert!(missing.changed_value_objects().is_empty());
    assert_exception(&missing, "product/role");
}

#[test]
fn remove_is_terminal_for_every_command() {
    let first = registered();
    let removed = next(&first).remove_agent(&command("RemoveAgent", "@EX@Chat", 2_000));
    assert_eq!(removed.result(), DomainOperationResult::Success);
    assert!(model(&removed).state.is_removed());
    assert!(model(&removed).binding().is_none());
    assert_exception(
        &next(&removed).register_session(
            &command("RegisterSession", "@BE@Chat", 3_000),
            "Chat",
            "@BE",
            "s",
        ),
        "Removed",
    );
    assert_exception(
        &next(&removed).deregister_session(&command("DeregisterSession", "@BE@Chat", 3_000)),
        "Removed",
    );
    assert_exception(
        &next(&removed).remove_agent(&command("RemoveAgent", "@EX@Chat", 3_000)),
        "Removed",
    );
}

#[test]
fn strict_role_product_identity_and_session_rules_match_dotnet() {
    for role in ["@BE@Chat", "@1BE", "BE", "@BE-R", "@DO "] {
        assert_exception(
            &empty().register_session(&command("RegisterSession", "", 1_000), "Chat", role, "s"),
            "composite role not allowed",
        );
    }
    assert_exception(
        &empty().register_session(&command("RegisterSession", "", 1_000), "Chat", "", "s"),
        "product/role",
    );
    assert_exception(
        &empty().register_session(&command("RegisterSession", "", 1_000), "", "@BE", "s"),
        "product/role",
    );
    assert_exception(
        &empty().register_session(&command("RegisterSession", "", 1_000), "Chat", "@BE", ""),
        "sessionId",
    );
    assert_exception(
        &empty().register_session(&command("RegisterSession", "", 1_000), "Chat", "@BE", "   "),
        "sessionId",
    );
    for role in ["@R2", "@DO_2"] {
        let allowed =
            empty().register_session(&command("RegisterSession", "", 1_000), "Chat", role, "s");
        assert_eq!(allowed.result(), DomainOperationResult::Success);
        assert_eq!(model(&allowed).root.role, role);
    }
    let first = registered();
    assert_exception(
        &next(&first).register_session(
            &command("RegisterSession", "", 2_000),
            "OtherProduct",
            "@BE",
            "other",
        ),
        "неизменна",
    );
    assert_exception(
        &next(&first).register_session(
            &command("RegisterSession", "", 2_000),
            "chat",
            "@be",
            "other",
        ),
        "неизменна",
    );
}

#[test]
fn version_is_monotonic_and_maximum_fails_without_event() {
    let first = registered();
    let rebound = next(&first).register_session(
        &command("RegisterSession", "", 1),
        "Chat",
        "@BE",
        "session-b",
    );
    assert_eq!(model(&rebound).version, 1_001);
    let mut at_max = model(&first);
    at_max.version = i64::MAX;
    let failed = Aggregate::create_instance(at_max).register_session(
        &command("RegisterSession", "", 1),
        "Chat",
        "@BE",
        "session-b",
    );
    assert_exception(&failed, "version");
}

#[test]
fn empty_model_has_no_vo_diff_and_empty_correlation_is_accepted() {
    let id = Uuid::new_v4();
    assert!(AgentAnemicModel::default_empty(id)
        .value_objects()
        .is_empty());
    let command = CommandToAggregate::commit(Uuid::nil(), "RegisterSession", "", 1_000);
    let result = empty().register_session(&command, "Chat", "@BE", "session-a");
    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(model(&result).correlation_token, Uuid::nil());
}

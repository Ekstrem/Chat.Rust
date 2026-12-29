use access_control_domain::{
    AccessManager, AccessManagerList, AccessTarget, AgentAccessAggregate, AgentAccessAnemicModel,
    AgentAccessPolicy, AgentAccessResult, Aggregate, DomainOperationResult, ReadAccess, Throttle,
    TopicDelegationList, TopicKind, WriteAccess,
};
use dtf_seedworks::{uuid::Uuid, AnemicModel, CommandToAggregate};

const PRODUCT: &str = "Chat";
const ROLE: &str = "@BE";
const TARGET: &str = "@DO@XDiary";
const DELEGATE: &str = "@DO@XDiary";
const DELEGATOR: &str = "@TL@Chat";

fn command(name: &str, actor: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, actor, version)
}

fn empty() -> Aggregate {
    Aggregate::create_instance(AgentAccessAnemicModel::default_empty(Uuid::new_v4()))
}

fn model(result: &AgentAccessResult) -> AgentAccessAnemicModel {
    result.business_operation_data().model().clone()
}

fn next(result: &AgentAccessResult) -> Aggregate {
    Aggregate::create_instance(model(result))
}

fn granted_write() -> AgentAccessResult {
    empty().grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        None,
    )
}

fn delegated(kind: TopicKind, expires_at: i64) -> AgentAccessResult {
    empty().delegate_topic(
        &command("DelegateTopic", DELEGATOR, 1_000),
        DELEGATE,
        kind,
        "BE-170",
        "Chat",
        expires_at,
    )
}

fn legacy_write_without_expiry() -> AgentAccessAnemicModel {
    let mut legacy = model(&granted_write());
    legacy.write_access = WriteAccess::create_instance(vec![AccessTarget::create_instance(
        TARGET,
        legacy.version,
        0,
        None,
        None,
    )]);
    legacy
}

fn assert_exception(result: &AgentAccessResult, expected_reason: &str) {
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert!(!result.is_publishable());
    assert!(result.try_event().is_err());
    assert!(
        result
            .reasons()
            .iter()
            .any(|reason| reason.contains(expected_reason)),
        "expected reason containing {expected_reason:?}, got {:?}",
        result.reasons()
    );
}

#[test]
fn grant_write_with_lm_creates_state_event_and_default_managers() {
    let aggregate = empty();
    let id = aggregate.model().id;
    let command = command("GrantWriteAccess", "@LM@Chat", 1_000);

    let result = aggregate.grant_write(&command, PRODUCT, ROLE, TARGET, 5_000, None);

    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(created.root.product, PRODUCT);
    assert_eq!(created.root.role, ROLE);
    assert_eq!(created.write_access.targets.len(), 1);
    let target = created.write_access.targets.first().unwrap();
    assert_eq!(target.target, TARGET);
    assert_eq!((target.granted_at, target.expires_at), (1_000, 5_000));
    assert_eq!(target.revoked_at, None);
    assert_eq!(
        AgentAccessPolicy::active_write_targets(&created, 1_000).len(),
        1
    );
    assert_eq!(
        created
            .managers
            .items
            .iter()
            .map(|manager| manager.manager_role.as_str())
            .collect::<Vec<_>>(),
        ["@EX", "@LM"]
    );
    assert!(created
        .managers
        .items
        .iter()
        .all(|manager| manager.since == 1_000));
    let event = result.try_event().unwrap();
    assert_eq!(event.id, id);
    assert_eq!(event.version, 0);
    assert_eq!(event.command.version, 1_000);
    assert_eq!(event.command.correlation_token, command.correlation_token);
    assert_eq!(event.command.subject_name, "@LM@Chat");
    for key in ["Root", "WriteAccess", "Managers"] {
        assert!(event.changed_value_objects.contains_key(key));
    }
    assert!(aggregate.model().write_access.targets.is_empty());
}

#[test]
fn grant_write_with_non_manager_returns_unpublishable_exception() {
    let aggregate = empty();
    let result = aggregate.grant_write(
        &command("GrantWriteAccess", "@DO@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        None,
    );

    assert_exception(&result, "AC1");
    assert!(aggregate.model().write_access.targets.is_empty());
    assert!(aggregate.model().root.product.is_empty());
}

#[test]
fn grant_write_with_active_duplicate_preserves_expiry_and_throttle() {
    let old_throttle = Throttle::create_instance(10, 2, 60_000, "@LM");
    let first = empty().grant_write(
        &command("GrantWriteAccess", "@LM@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        Some(old_throttle.clone()),
    );
    let replacement = Throttle::create_instance(99, 9, 1_000, "@EX");

    let result = next(&first).grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        &TARGET.to_uppercase(),
        6_000,
        Some(replacement),
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(model(&result).write_access.targets.len(), 1);
    let target = model(&result).write_access.targets.first().unwrap().clone();
    assert_eq!((target.granted_at, target.expires_at), (1_000, 5_000));
    assert_eq!(target.throttle, Some(old_throttle));
    assert!(result.changed_value_objects().is_empty());
}

#[test]
fn grant_write_with_expired_target_replaces_instead_of_noop() {
    let first = empty().grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        1_500,
        None,
    );
    let result = next(&first).grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        None,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    let targets = &model(&result).write_access.targets;
    assert_eq!(targets.len(), 1);
    assert_eq!(
        (targets[0].granted_at, targets[0].expires_at),
        (2_000, 5_000)
    );
    assert!(result.changed_value_objects().contains_key("WriteAccess"));
}

#[test]
fn revoke_write_with_existing_target_sets_revocation_and_event() {
    let first = granted_write();
    let result = next(&first).revoke_write(
        &command("RevokeWriteAccess", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        TARGET,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(created.write_access.targets.len(), 1);
    let target = created.write_access.targets.first().unwrap();
    assert_eq!(target.revoked_at, Some(2_000));
    assert_eq!(target.expires_at, 5_000);
    assert!(AgentAccessPolicy::active_write_targets(&created, 2_000).is_empty());
    let event = result.try_event().unwrap();
    assert_eq!(event.command.subject_name, "@LM@Chat");
    assert!(event.changed_value_objects.contains_key("WriteAccess"));
}

#[test]
fn grant_read_with_revoked_target_replaces_without_duplicate() {
    let granted = empty().grant_read(
        &command("GrantReadAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );
    let revoked = next(&granted).revoke_read(
        &command("RevokeReadAccess", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        "XDiary",
    );
    let result = next(&revoked).grant_read(
        &command("GrantReadAccess", "@LM@Chat", 3_000),
        PRODUCT,
        ROLE,
        "XDiary",
        6_000,
        None,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(created.read_access.targets.len(), 1);
    let target = &created.read_access.targets[0];
    assert_eq!((target.granted_at, target.expires_at), (3_000, 6_000));
    assert_eq!(target.revoked_at, None);
    assert_eq!(
        AgentAccessPolicy::active_read_targets(&created, 3_000).len(),
        1
    );
}

#[test]
fn grant_read_with_same_target_preserves_independent_write_and_read_targets() {
    let write = granted_write();
    let read = next(&write).grant_read(
        &command("GrantReadAccess", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        None,
    );
    assert_eq!(read.result(), DomainOperationResult::Success);
    let model = model(&read);
    assert_eq!(model.write_access.targets.len(), 1);
    assert_eq!(model.write_access.targets[0].target, TARGET);
    assert_eq!(model.read_access.targets.len(), 1);
    assert_eq!(model.read_access.targets[0].target, TARGET);
}

#[test]
fn revoke_read_with_missing_target_succeeds_as_noop() {
    let first = empty().grant_read(
        &command("GrantReadAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );
    let before = model(&first);

    let result = next(&first).revoke_read(
        &command("RevokeReadAccess", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        "OtherProduct",
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(model(&result).read_access, before.read_access);
    assert!(result.changed_value_objects().is_empty());
    assert!(result.try_event().is_ok());
    assert_eq!(model(&first).read_access, before.read_access);
}

#[test]
fn revoke_write_on_empty_aggregate_preserves_empty_vo_map() {
    let result = empty().revoke_write(
        &command("RevokeWriteAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    assert!(model(&result).is_default);
    assert!(model(&result).value_objects().is_empty());
    assert!(result.changed_value_objects().is_empty());
}

#[test]
fn grant_access_with_non_future_expiry_rejects_write_and_read() {
    for expires_at in [0, 999, 1_000] {
        let write = empty().grant_write(
            &command("GrantWriteAccess", "@EX@Chat", 1_000),
            PRODUCT,
            ROLE,
            TARGET,
            expires_at,
            None,
        );
        let read = empty().grant_read(
            &command("GrantReadAccess", "@EX@Chat", 1_000),
            PRODUCT,
            ROLE,
            TARGET,
            expires_at,
            None,
        );
        assert_exception(&write, "AC3");
        assert_exception(&read, "AC3");
    }
}

#[test]
fn access_policy_at_expiry_excludes_without_mutation() {
    for write in [true, false] {
        let aggregate = empty();
        let result = if write {
            aggregate.grant_write(
                &command("GrantWriteAccess", "@EX@Chat", 1_000),
                PRODUCT,
                ROLE,
                TARGET,
                2_000,
                None,
            )
        } else {
            aggregate.grant_read(
                &command("GrantReadAccess", "@EX@Chat", 1_000),
                PRODUCT,
                ROLE,
                TARGET,
                2_000,
                None,
            )
        };
        let created = model(&result);
        let active = |now| {
            if write {
                AgentAccessPolicy::active_write_targets(&created, now).len()
            } else {
                AgentAccessPolicy::active_read_targets(&created, now).len()
            }
        };
        assert_eq!(active(1_999), 1);
        assert_eq!(active(2_000), 0);
        let targets = if write {
            &created.write_access.targets
        } else {
            &created.read_access.targets
        };
        assert_eq!(targets[0].revoked_at, None);
    }
}

#[test]
fn grant_write_with_throttle_checks_actor_and_shape() {
    let throttle = Throttle::create_instance(10, 2, 1_000, "@LM");
    let owner = empty().grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        Some(throttle.clone()),
    );
    assert_exception(&owner, "throttle");

    let lm = empty().grant_write(
        &command("GrantWriteAccess", "@LM@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        Some(throttle),
    );
    assert_eq!(lm.result(), DomainOperationResult::Success);

    let invalid = empty().grant_write(
        &command("GrantWriteAccess", "@LM@Chat", 1_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        Some(Throttle::create_instance(0, 2, 1_000, "@LM")),
    );
    assert_exception(&invalid, "target");
}

#[test]
fn grant_write_with_invalid_target_or_changed_root_rejects() {
    let invalid_target = empty().grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        "not a target",
        5_000,
        None,
    );
    assert_exception(&invalid_target, "target");

    let first = granted_write();
    let before = model(&first);
    let changed_root = next(&first).grant_write(
        &command("GrantWriteAccess", "@EX@Chat", 2_000),
        "Other",
        ROLE,
        "NewProduct",
        5_000,
        None,
    );
    assert_exception(&changed_root, "product/role");
    assert_eq!(model(&first).root, before.root);
}

#[test]
fn access_identity_with_mixed_case_preserves_original_root() {
    let first = granted_write();
    let result = next(&first).grant_write(
        &command("GrantWriteAccess", "@eX@AnyProduct", 2_000),
        "cHaT",
        "@be",
        "NewProduct",
        5_000,
        None,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(model(&result).root.product, PRODUCT);
    assert_eq!(model(&result).root.role, ROLE);
}

#[test]
fn cross_product_owner_can_grant_read_on_existing_aggregate() {
    let existing = granted_write();
    let result = next(&existing).grant_read(
        &command("GrantReadAccess", "@EX@XDiary", 2_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );
    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(model(&result).read_access.targets[0].target, "XDiary");
}

#[test]
fn grant_with_legacy_target_allows_other_collection_and_reissue() {
    let legacy = legacy_write_without_expiry();
    let read = Aggregate::create_instance(legacy.clone()).grant_read(
        &command("GrantReadAccess", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        "@AR@XDiary",
        5_000,
        None,
    );
    assert_eq!(read.result(), DomainOperationResult::Success);
    assert_eq!(model(&read).read_access.targets.len(), 1);
    assert_eq!(model(&read).read_access.targets[0].target, "@AR@XDiary");

    let reissued = Aggregate::create_instance(legacy).grant_write(
        &command("GrantWriteAccess", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        TARGET,
        5_000,
        None,
    );
    assert_eq!(reissued.result(), DomainOperationResult::Success);
    let targets = &model(&reissued).write_access.targets;
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].revoked_at, None);
    assert_eq!(
        (targets[0].granted_at, targets[0].expires_at),
        (2_000, 5_000)
    );
}

#[test]
fn grant_with_legacy_target_still_rejects_new_missing_expiry() {
    let result = Aggregate::create_instance(legacy_write_without_expiry()).grant_read(
        &command("GrantReadAccess", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        "@AR@XDiary",
        0,
        None,
    );

    assert_exception(&result, "AC3");
}

#[test]
fn version_with_nonmonotonic_command_is_adjusted_with_warning() {
    let first = granted_write();
    let result = next(&first).grant_read(
        &command("GrantReadAccess", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );

    assert_eq!(result.result(), DomainOperationResult::WithWarnings);
    assert_eq!(model(&result).version, 1_001);
    assert!(result.reasons()[0].contains("previous+1"));
    let event = result.try_event().unwrap();
    assert_eq!(event.version, 1_000);
    assert_eq!(event.command.version, 1_001);

    let normal = next(&result).revoke_read(
        &command("RevokeReadAccess", "@EX@Chat", 1_002),
        PRODUCT,
        ROLE,
        "missing",
    );
    assert_eq!(normal.result(), DomainOperationResult::Success);
    assert_eq!(model(&normal).version, 1_002);
}

#[test]
fn version_at_maximum_returns_unpublishable_exception() {
    let first = granted_write();
    let mut current = model(&first);
    current.version = i64::MAX;

    let result = Aggregate::create_instance(current).revoke_read(
        &command("RevokeReadAccess", "@EX@Chat", 100),
        PRODUCT,
        ROLE,
        "missing",
    );

    assert_exception(&result, "version");
}

#[test]
fn delegate_topic_with_valid_input_stores_delegator_and_delegate() {
    let result = delegated(TopicKind::Card, 5_000);

    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(created.delegations.items.len(), 1);
    let delegation = created.delegations.items.first().unwrap();
    assert_eq!(delegation.delegator, DELEGATOR);
    assert_eq!(delegation.expires_at, 5_000);
    assert_eq!(created.root.product, "XDiary");
    assert_eq!(created.root.role, "@DO");
    assert_eq!(created.managers.items.len(), 2);
    let event = result.try_event().unwrap();
    assert_eq!(event.command.subject_name, DELEGATOR);
    assert!(event.changed_value_objects.contains_key("Delegations"));
}

#[test]
fn delegate_topic_with_invalid_expiry_or_self_delegation_rejects() {
    for expires_at in [0, 1_000] {
        assert_exception(&delegated(TopicKind::Card, expires_at), "AC3");
    }

    let same = empty().delegate_topic(
        &command("DelegateTopic", DELEGATOR, 1_000),
        DELEGATOR,
        TopicKind::Card,
        "BE-170",
        "Chat",
        5_000,
    );
    assert_exception(&same, "delegate != delegator");
}

#[test]
fn delegate_topic_with_incomplete_topic_key_rejects() {
    for (delegate, topic_id, topic_product) in [
        ("@DO", "BE-170", "Chat"),
        (DELEGATE, " \t ", "Chat"),
        (DELEGATE, "BE-170", "bad product"),
    ] {
        let result = empty().delegate_topic(
            &command("DelegateTopic", DELEGATOR, 1_000),
            delegate,
            TopicKind::Card,
            topic_id,
            topic_product,
            5_000,
        );
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert!(result.try_event().is_err());
    }
}

#[test]
fn delegate_topic_with_active_or_expired_duplicate_follows_noop_rules() {
    let first = delegated(TopicKind::Card, 1_500);
    let expired = next(&first).delegate_topic(
        &command("DelegateTopic", DELEGATOR, 2_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
        5_000,
    );
    assert_eq!(expired.result(), DomainOperationResult::Success);
    assert_eq!(model(&expired).delegations.items[0].expires_at, 5_000);

    let duplicate = next(&expired).delegate_topic(
        &command("DelegateTopic", DELEGATOR, 3_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
        6_000,
    );
    assert_eq!(duplicate.result(), DomainOperationResult::Success);
    assert_eq!(model(&duplicate).delegations.items.len(), 1);
    assert_eq!(model(&duplicate).delegations.items[0].expires_at, 5_000);
    assert!(duplicate.changed_value_objects().is_empty());
}

#[test]
fn revoke_delegation_with_delegator_sets_actor_and_version() {
    let first = delegated(TopicKind::Card, 5_000);
    let result = next(&first).revoke_delegation(
        &command("RevokeDelegation", DELEGATOR, 2_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    let created = model(&result);
    assert_eq!(created.delegations.items.len(), 1);
    let delegation = created.delegations.items.first().unwrap();
    assert_eq!(delegation.revoked_at, Some(2_000));
    assert_eq!(delegation.revoked_by.as_deref(), Some(DELEGATOR));
    assert!(AgentAccessPolicy::active_delegations(&created, 2_000).is_empty());
}

#[test]
fn revoke_delegation_with_owner_or_lm_succeeds() {
    for actor in ["@EX@Chat", "@LM@Chat"] {
        let first = delegated(TopicKind::Card, 5_000);
        let result = next(&first).revoke_delegation(
            &command("RevokeDelegation", actor, 2_000),
            DELEGATE,
            TopicKind::Card,
            "BE-170",
            "Chat",
        );
        assert_eq!(result.result(), DomainOperationResult::Success);
        assert_eq!(
            model(&result).delegations.items[0].revoked_by.as_deref(),
            Some(actor)
        );
    }
}

#[test]
fn revoke_delegation_with_unauthorized_actor_rejects_ac4() {
    let first = delegated(TopicKind::Card, 5_000);
    let before = model(&first);
    let result = next(&first).revoke_delegation(
        &command("RevokeDelegation", "@AR@Chat", 2_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
    );

    assert_exception(&result, "AC4");
    assert_eq!(model(&first).delegations.items.len(), 1);
    assert_eq!(model(&first).delegations.items[0].revoked_at, None);
    assert_eq!(before.delegations.items[0].revoked_by, None);
}

#[test]
fn revoke_delegation_with_missing_or_ambiguous_match_rejects() {
    let first = delegated(TopicKind::Card, 5_000);
    let missing = next(&first).revoke_delegation(
        &command("RevokeDelegation", DELEGATOR, 2_000),
        DELEGATE,
        TopicKind::Thread,
        "missing",
        "Chat",
    );
    assert_exception(&missing, "не найдена");

    let second = next(&first).delegate_topic(
        &command("DelegateTopic", "@AR@Chat", 2_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
        6_000,
    );
    let ambiguous = next(&second).revoke_delegation(
        &command("RevokeDelegation", "@EX@Chat", 3_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
    );
    assert_exception(&ambiguous, "однозначный");
}

#[test]
fn revoke_delegation_with_topic_kind_selects_only_requested_record() {
    let first = delegated(TopicKind::Question, 5_000);
    let second = next(&first).delegate_topic(
        &command("DelegateTopic", DELEGATOR, 2_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
        6_000,
    );
    let result = next(&second).revoke_delegation(
        &command("RevokeDelegation", "@EX@Chat", 3_000),
        DELEGATE,
        TopicKind::Card,
        "BE-170",
        "Chat",
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
    let delegations = &model(&result).delegations.items;
    assert_eq!(delegations.len(), 2);
    assert_eq!(
        delegations
            .iter()
            .find(|item| item.topic_kind == TopicKind::Question)
            .unwrap()
            .revoked_at,
        None
    );
    assert_eq!(
        delegations
            .iter()
            .find(|item| item.topic_kind == TopicKind::Card)
            .unwrap()
            .revoked_at,
        Some(3_000)
    );
}

#[test]
fn active_delegations_at_expiry_exclude_without_mutation() {
    let created = model(&delegated(TopicKind::Card, 2_000));

    assert_eq!(
        AgentAccessPolicy::active_delegations(&created, 1_999).len(),
        1
    );
    assert!(AgentAccessPolicy::active_delegations(&created, 2_000).is_empty());
    assert_eq!(created.delegations.items[0].revoked_at, None);
}

#[test]
fn set_managers_with_replacement_deduplicates_and_preserves_since() {
    let first = granted_write();
    let changed = next(&first).set_managers(
        &command("SetManagers", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        &["@PO".into(), "@po".into()],
    );
    assert_eq!(changed.result(), DomainOperationResult::Success);
    assert_eq!(model(&changed).managers.items.len(), 1);
    assert_eq!(model(&changed).managers.items[0].manager_role, "@PO");

    let replaced = next(&changed).set_managers(
        &command("SetManagers", "@EX@Chat", 3_000),
        PRODUCT,
        ROLE,
        &["@PO".into(), "@AR".into()],
    );
    let managers = &model(&replaced).managers.items;
    assert_eq!(managers.len(), 2);
    assert_eq!(managers[0].since, 2_000);
    assert_eq!(managers[1].since, 3_000);

    let allowed = next(&replaced).grant_write(
        &command("GrantWriteAccess", "@PO", 4_000),
        PRODUCT,
        ROLE,
        "NewProduct",
        5_000,
        None,
    );
    assert_eq!(allowed.result(), DomainOperationResult::Success);
}

#[test]
fn set_managers_with_non_owner_rejects_without_event() {
    let first = granted_write();
    let result = next(&first).set_managers(
        &command("SetManagers", "@LM@Chat", 2_000),
        PRODUCT,
        ROLE,
        &["@PO".into()],
    );

    assert_exception(&result, "SetManagers");
}

#[test]
fn set_managers_with_empty_list_keeps_owner_and_lm_authorization() {
    let changed = empty().set_managers(
        &command("SetManagers", "@EX@Chat", 1_000),
        PRODUCT,
        ROLE,
        &[],
    );
    assert!(model(&changed).managers.items.is_empty());

    for actor in ["@LM@Chat", "@EX@AnyProduct"] {
        let result = next(&changed).grant_write(
            &command("GrantWriteAccess", actor, 2_000),
            PRODUCT,
            ROLE,
            TARGET,
            5_000,
            None,
        );
        assert_eq!(result.result(), DomainOperationResult::Success);
    }
}

#[test]
fn access_commands_with_cross_product_lm_reject() {
    let first = granted_write();
    let write = next(&first).grant_write(
        &command("GrantWriteAccess", "@LM@XDiary", 2_000),
        PRODUCT,
        ROLE,
        "NewProduct",
        5_000,
        None,
    );
    let read = next(&first).grant_read(
        &command("GrantReadAccess", "@LM@XDiary", 2_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );
    let revoke = next(&first).revoke_write(
        &command("RevokeWriteAccess", "@LM@XDiary", 2_000),
        PRODUCT,
        ROLE,
        TARGET,
    );

    assert_exception(&write, "AC1");
    assert_exception(&read, "AC1");
    assert_exception(&revoke, "AC1");
}

#[test]
fn explicit_agent_manager_with_mixed_case_can_manage() {
    let first = granted_write();
    let changed = next(&first).set_managers(
        &command("SetManagers", "@EX@Chat", 2_000),
        PRODUCT,
        ROLE,
        &["@PO@Chat".into()],
    );
    let result = next(&changed).grant_write(
        &command("GrantWriteAccess", "@po@cHaT", 3_000),
        PRODUCT,
        ROLE,
        "NewProduct",
        5_000,
        None,
    );

    assert_eq!(result.result(), DomainOperationResult::Success);
}

#[test]
fn lm_meta_channel_matches_only_lm_agent_target() {
    assert!(AgentAccessPolicy::is_lm_to_lm("@LM@Chat", "@LM@XDiary"));
    assert!(!AgentAccessPolicy::is_lm_to_lm("@LM@Chat", TARGET));
}

#[test]
fn public_constructors_support_rehydrated_model_fixtures() {
    let current = model(&granted_write());
    let rebuilt = AgentAccessAnemicModel {
        id: current.id,
        version: current.version,
        command_name: current.command_name.clone(),
        subject_name: current.subject_name.clone(),
        correlation_token: current.correlation_token,
        root: current.root.clone(),
        write_access: WriteAccess::create_instance(current.write_access.targets.clone()),
        read_access: ReadAccess::empty(),
        delegations: TopicDelegationList::empty(),
        managers: AccessManagerList::create_instance(vec![AccessManager::create_instance(
            "@EX", 1_000,
        )]),
        is_default: false,
    };

    let result = Aggregate::create_instance(rebuilt).grant_read(
        &command("GrantReadAccess", "@EX", 2_000),
        PRODUCT,
        ROLE,
        "XDiary",
        5_000,
        None,
    );
    assert_eq!(result.result(), DomainOperationResult::Success);
}

use access_control_application::{evaluate_verdict, VerdictInput};
use access_control_domain::TopicKind;
use access_control_internal_contracts::{
    AccessTargetReadModel, AgentAccessReadModel, DelegationReadModel, ThrottleReadModel,
};

fn input(target: &str) -> VerdictInput<'_> {
    VerdictInput {
        write: true,
        product: "Chat",
        role: "@BE",
        target,
        topic_kind: None,
        topic_id: None,
        topic_product: None,
        current_hour_count: 0,
        current_window_count: 0,
        now: 2_000,
    }
}

fn access() -> AgentAccessReadModel {
    AgentAccessReadModel {
        product: "Chat".into(),
        role: "@BE".into(),
        write_targets: vec![AccessTargetReadModel {
            target: "XDiary".into(),
            granted_at: 1_000,
            expires_at: 3_000,
            revoked_at: None,
            throttle: None,
        }],
        read_targets: vec![AccessTargetReadModel {
            target: "@AR@XDiary".into(),
            granted_at: 1_000,
            expires_at: 3_000,
            revoked_at: None,
            throttle: None,
        }],
        delegations: vec![DelegationReadModel {
            delegator: "@AR@XDiary".into(),
            topic_kind: TopicKind::Card,
            topic_id: "A-1".into(),
            topic_product: "XDiary".into(),
            expires_at: 3_000,
            revoked_at: None,
            revoked_by: None,
        }],
        ..Default::default()
    }
}

#[test]
fn applies_same_product_and_default_deny_rules() {
    assert!(evaluate_verdict(None, input("@AR@Chat")).allowed);
    assert!(!evaluate_verdict(None, input("@AR@XDiary")).allowed);
    assert!(!evaluate_verdict(None, input("bad target")).allowed);
}

#[test]
fn product_write_grant_covers_agents_but_read_does_not_open_inbox() {
    let model = access();
    assert!(evaluate_verdict(Some(&model), input("@AR@XDiary")).allowed);
    let read = VerdictInput {
        write: false,
        ..input("@AR@XDiary")
    };
    assert!(evaluate_verdict(Some(&model), read).allowed);
    let without_read = AgentAccessReadModel {
        read_targets: vec![],
        ..model
    };
    assert!(!evaluate_verdict(Some(&without_read), read).allowed);
}

#[test]
fn applies_expiry_and_throttle() {
    let mut model = access();
    model.write_targets[0].expires_at = 2_000;
    assert_eq!(
        evaluate_verdict(Some(&model), input("@AR@XDiary")).reason,
        "право истекло"
    );
    model.write_targets[0].expires_at = 3_000;
    model.write_targets[0].throttle = Some(ThrottleReadModel {
        max_per_hour: 10,
        max_per_window: 2,
        window_ms: 60_000,
        escalation_role: "@LM".into(),
    });
    let throttled = VerdictInput {
        current_window_count: 2,
        ..input("@AR@XDiary")
    };
    let verdict = evaluate_verdict(Some(&model), throttled);
    assert!(!verdict.allowed);
    assert_eq!(verdict.escalation_role.as_deref(), Some("@LM"));
}

#[test]
fn applies_delegation_only_with_complete_topic_key() {
    let model = AgentAccessReadModel {
        write_targets: vec![],
        read_targets: vec![],
        ..access()
    };
    let active = VerdictInput {
        topic_kind: Some(TopicKind::Card),
        topic_id: Some("A-1"),
        topic_product: Some("XDiary"),
        ..input("@AR@XDiary")
    };
    assert_eq!(
        evaluate_verdict(Some(&model), active).reason,
        "активная делегация темы"
    );
    let no_topic = VerdictInput {
        topic_id: None,
        ..active
    };
    assert!(!evaluate_verdict(Some(&model), no_topic).allowed);
    let mut revoked = model;
    revoked.delegations[0].revoked_at = Some(1_500);
    assert_eq!(
        evaluate_verdict(Some(&revoked), active).reason,
        "делегация отозвана"
    );
}

use crate::{
    identity::{is_lm, try_parse_agent_target, LM_ROLE},
    AccessTarget, AgentAccessAnemicModel, TopicDelegation,
};

/// Pure active-access projections used by verdict/read logic.
pub struct AgentAccessPolicy;

impl AgentAccessPolicy {
    pub fn active_write_targets(model: &AgentAccessAnemicModel, now: i64) -> Vec<&AccessTarget> {
        active(&model.write_access.targets, now)
    }

    pub fn active_read_targets(model: &AgentAccessAnemicModel, now: i64) -> Vec<&AccessTarget> {
        active(&model.read_access.targets, now)
    }

    pub fn active_delegations(model: &AgentAccessAnemicModel, now: i64) -> Vec<&TopicDelegation> {
        model
            .delegations
            .items
            .iter()
            .filter(|delegation| delegation.revoked_at.is_none() && delegation.expires_at > now)
            .collect()
    }

    pub fn is_lm_to_lm(subject_name: &str, target: &str) -> bool {
        is_lm(subject_name)
            && try_parse_agent_target(target)
                .is_some_and(|(_, role)| crate::identity::eq_ci(&role, LM_ROLE))
    }
}

fn active(targets: &[AccessTarget], now: i64) -> Vec<&AccessTarget> {
    targets
        .iter()
        .filter(|target| target.revoked_at.is_none() && target.expires_at > now)
        .collect()
}

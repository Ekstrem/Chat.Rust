use crate::{AgentAccessAnemicModel, AgentAccessRoot};

pub(crate) const OWNER_ROLE: &str = "@EX";
pub(crate) const LM_ROLE: &str = "@LM";

pub(crate) fn eq_ci(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

pub(crate) fn is_product(value: &str) -> bool {
    !value.trim().is_empty() && !value.chars().any(char::is_whitespace) && !value.contains('@')
}

pub(crate) fn is_role(value: &str) -> bool {
    value.starts_with('@')
        && value.len() > 1
        && !value[1..].contains('@')
        && !value.chars().any(char::is_whitespace)
}

pub(crate) fn try_parse_agent_target(value: &str) -> Option<(String, String)> {
    if value.trim().is_empty() || value.chars().any(char::is_whitespace) {
        return None;
    }
    let (role, product) = value.strip_prefix('@')?.split_once('@')?;
    let role = format!("@{role}");
    if product.contains('@') || !is_role(&role) || !is_product(product) {
        return None;
    }
    Some((product.to_owned(), role))
}

pub(crate) fn is_agent_target(value: &str) -> bool {
    try_parse_agent_target(value).is_some()
}

pub(crate) fn is_manager_role(value: &str) -> bool {
    is_role(value) || is_agent_target(value)
}

pub(crate) fn role_of(actor: &str) -> String {
    if is_role(actor) {
        actor.to_owned()
    } else {
        try_parse_agent_target(actor)
            .map(|(_, role)| role)
            .unwrap_or_default()
    }
}

pub(crate) fn is_owner(actor: &str) -> bool {
    eq_ci(&role_of(actor), OWNER_ROLE)
}

pub(crate) fn is_lm(actor: &str) -> bool {
    eq_ci(&role_of(actor), LM_ROLE)
}

pub(crate) fn same_agent(left: &str, right: &str) -> bool {
    match (try_parse_agent_target(left), try_parse_agent_target(right)) {
        (Some((left_product, left_role)), Some((right_product, right_role))) => {
            eq_ci(&left_product, &right_product) && eq_ci(&left_role, &right_role)
        }
        _ => is_role(left) && is_role(right) && eq_ci(left, right),
    }
}

fn matches_manager(actor: &str, manager_role: &str) -> bool {
    if is_agent_target(manager_role) {
        same_agent(actor, manager_role)
    } else {
        let role = role_of(actor);
        !role.is_empty() && eq_ci(&role, manager_role)
    }
}

/// AC1: global owner, explicit non-LM managers, or LM of the subject product.
pub(crate) fn is_access_manager(model: &AgentAccessAnemicModel, actor: &str) -> bool {
    is_owner(actor)
        || model.managers.items.iter().any(|manager| {
            !is_lm(&manager.manager_role) && matches_manager(actor, &manager.manager_role)
        })
        || (is_lm(actor)
            && is_product(&model.root.product)
            && try_parse_agent_target(actor)
                .is_some_and(|(product, _)| eq_ci(&product, &model.root.product)))
}

pub(crate) fn is_new(model: &AgentAccessAnemicModel) -> bool {
    model.root.product.trim().is_empty() && model.root.role.trim().is_empty()
}

pub(crate) fn same_root(left: &AgentAccessRoot, right: &AgentAccessRoot) -> bool {
    eq_ci(&left.product, &right.product) && eq_ci(&left.role, &right.role)
}

pub(crate) fn format(root: &AgentAccessRoot) -> String {
    format!("{}@{}", root.role, root.product)
}

use access_control_domain::TopicKind;
use access_control_internal_contracts::{AgentAccessReadModel, VerdictView};

#[derive(Debug, Clone, Copy)]
pub struct VerdictInput<'a> {
    pub write: bool,
    pub product: &'a str,
    pub role: &'a str,
    pub target: &'a str,
    pub topic_kind: Option<TopicKind>,
    pub topic_id: Option<&'a str>,
    pub topic_product: Option<&'a str>,
    pub current_hour_count: i32,
    pub current_window_count: i32,
    pub now: i64,
}

pub fn evaluate_verdict(
    access: Option<&AgentAccessReadModel>,
    input: VerdictInput<'_>,
) -> VerdictView {
    let parsed = parse_agent(input.target);
    let (target_product, is_agent) = match parsed {
        Some((product, _)) => (product, true),
        None if is_product(input.target) => (input.target.to_owned(), false),
        None => return deny("target: ожидается @роль@product или product, без пробелов"),
    };
    if input.product.eq_ignore_ascii_case(&target_product) {
        return allow("внутри product коммуникация свободна");
    }
    let subject = format!("{}@{}", input.role, input.product);
    if is_agent && is_lm(&subject) && is_lm(input.target) {
        return allow("LM↔LM — мета-канал координации");
    }
    if !input.write && !is_agent && is_lm(&subject) {
        return allow("LM читает ленту product без пометки прочтения");
    }

    let candidates = match access {
        Some(model) if input.write => model.write_targets.as_slice(),
        Some(model) => model.read_targets.as_slice(),
        None => &[],
    };
    let mut matched = candidates
        .iter()
        .filter(|candidate| {
            candidate.target.eq_ignore_ascii_case(input.target)
                || (input.write
                    && is_agent
                    && is_product(&candidate.target)
                    && candidate.target.eq_ignore_ascii_case(&target_product))
        })
        .collect::<Vec<_>>();
    matched.sort_by_key(|candidate| !candidate.target.eq_ignore_ascii_case(input.target));

    if let Some(grant) = matched
        .iter()
        .copied()
        .find(|candidate| candidate.revoked_at.is_none() && candidate.expires_at > input.now)
    {
        if let Some(throttle) = &grant.throttle {
            if input.current_hour_count.max(0) >= throttle.max_per_hour
                || input.current_window_count.max(0) >= throttle.max_per_window
            {
                return VerdictView {
                    allowed: false,
                    reason: "превышен лимит цели (throttle)".to_owned(),
                    escalation_role: Some(throttle.escalation_role.clone()),
                };
            }
        }
        return allow("активный grant");
    }

    if let Some(verdict) = evaluate_delegation(access, input.target, &input) {
        return verdict;
    }
    if matched
        .iter()
        .any(|candidate| candidate.revoked_at.is_none() && candidate.expires_at <= input.now)
    {
        return deny("право истекло");
    }
    if matched
        .iter()
        .any(|candidate| candidate.revoked_at.is_some())
    {
        return deny(if input.write {
            "право записи отозвано"
        } else {
            "право чтения отозвано"
        });
    }
    deny(if input.write {
        "нет права на адресат"
    } else {
        "нет права на чтение цели"
    })
}

fn evaluate_delegation(
    access: Option<&AgentAccessReadModel>,
    target: &str,
    input: &VerdictInput<'_>,
) -> Option<VerdictView> {
    let access = access?;
    let kind = input.topic_kind?;
    let topic_id = input.topic_id.filter(|value| !value.trim().is_empty())?;
    let topic_product = input
        .topic_product
        .filter(|value| !value.trim().is_empty())?;
    parse_agent(target)?;
    let delegation = access.delegations.iter().find(|candidate| {
        candidate.topic_kind == kind
            && candidate.topic_id == topic_id
            && candidate.topic_product.eq_ignore_ascii_case(topic_product)
            && same_agent(&candidate.delegator, target)
    })?;
    if delegation.revoked_at.is_some() {
        return Some(deny("делегация отозвана"));
    }
    Some(if delegation.expires_at <= input.now {
        deny("делегация истекла")
    } else {
        allow("активная делегация темы")
    })
}

fn parse_agent(value: &str) -> Option<(String, String)> {
    if value.trim().is_empty() || value.chars().any(char::is_whitespace) {
        return None;
    }
    let parts = value.split('@').collect::<Vec<_>>();
    if parts.len() != 3 || !parts[0].is_empty() {
        return None;
    }
    let role = format!("@{}", parts[1]);
    let product = parts[2];
    (is_role(&role) && is_product(product)).then(|| (product.to_owned(), role))
}

fn is_product(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains('@') && !value.chars().any(char::is_whitespace)
}

fn is_role(value: &str) -> bool {
    value.starts_with('@')
        && value.len() > 1
        && value[1..].find('@').is_none()
        && !value.chars().any(char::is_whitespace)
}

fn role_of(value: &str) -> String {
    if is_role(value) {
        return value.to_owned();
    }
    parse_agent(value).map(|(_, role)| role).unwrap_or_default()
}

fn same_agent(left: &str, right: &str) -> bool {
    match (parse_agent(left), parse_agent(right)) {
        (Some((lp, lr)), Some((rp, rr))) => {
            lp.eq_ignore_ascii_case(&rp) && lr.eq_ignore_ascii_case(&rr)
        }
        _ => is_role(left) && is_role(right) && left.eq_ignore_ascii_case(right),
    }
}

fn is_lm(actor: &str) -> bool {
    role_of(actor).eq_ignore_ascii_case("@LM")
}

fn allow(reason: &str) -> VerdictView {
    VerdictView {
        allowed: true,
        reason: reason.to_owned(),
        escalation_role: None,
    }
}

fn deny(reason: &str) -> VerdictView {
    VerdictView {
        allowed: false,
        reason: reason.to_owned(),
        escalation_role: None,
    }
}

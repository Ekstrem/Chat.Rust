use access_control_domain::{
    AccessManagerList, AccessTarget, AgentAccessRoot, ReadAccess, Throttle, TopicDelegation,
    TopicDelegationList, WriteAccess,
};
use access_control_internal_contracts::{
    deterministic_id, AccessTargetReadModel, AgentAccessReadModel, DelegationAuditEntry,
    DelegationAuditReadModel, DelegationReadModel, ThrottleReadModel,
};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, SerializationError, ValueObjectMap};

pub struct AccessProjectionWriter;

impl AccessProjectionWriter {
    pub fn apply(
        entry: &DomainEventEntry,
        serializer: &JsonEnvelopeValueObjectSerializer,
        existing: Option<&AgentAccessReadModel>,
    ) -> Result<Option<(AgentAccessReadModel, Vec<DelegationAuditReadModel>)>, SerializationError>
    {
        let values = if entry.changed_value_objects_json.trim().is_empty() {
            ValueObjectMap::default()
        } else {
            serializer.deserialize(&entry.changed_value_objects_json)?
        };
        if existing.is_none() && values.is_empty() {
            return Ok(None);
        }
        let row = Self::build(entry.id, entry.version, &values, existing);
        let audit = Self::build_audit(
            &entry.command_name,
            &entry.subject_name,
            entry.version,
            &row,
            existing,
        );
        Ok(Some((row, audit)))
    }

    pub fn build(
        id: uuid::Uuid,
        version: i64,
        values: &ValueObjectMap,
        existing: Option<&AgentAccessReadModel>,
    ) -> AgentAccessReadModel {
        let root = values
            .get("Root")
            .and_then(|value| value.downcast_ref::<AgentAccessRoot>());
        let write = values
            .get("WriteAccess")
            .and_then(|value| value.downcast_ref::<WriteAccess>());
        let read = values
            .get("ReadAccess")
            .and_then(|value| value.downcast_ref::<ReadAccess>());
        let delegations = values
            .get("Delegations")
            .and_then(|value| value.downcast_ref::<TopicDelegationList>());
        let managers = values
            .get("Managers")
            .and_then(|value| value.downcast_ref::<AccessManagerList>());
        AgentAccessReadModel {
            id,
            product: root
                .map(|value| value.product.clone())
                .or_else(|| existing.map(|value| value.product.clone()))
                .unwrap_or_default(),
            role: root
                .map(|value| value.role.clone())
                .or_else(|| existing.map(|value| value.role.clone()))
                .unwrap_or_default(),
            write_targets: write
                .map(|value| value.targets.iter().map(map_target).collect())
                .or_else(|| existing.map(|value| value.write_targets.clone()))
                .unwrap_or_default(),
            read_targets: read
                .map(|value| value.targets.iter().map(map_target).collect())
                .or_else(|| existing.map(|value| value.read_targets.clone()))
                .unwrap_or_default(),
            delegations: delegations
                .map(|value| value.items.iter().map(map_delegation).collect())
                .or_else(|| existing.map(|value| value.delegations.clone()))
                .unwrap_or_default(),
            managers: managers
                .map(|value| {
                    value
                        .items
                        .iter()
                        .map(|item| item.manager_role.clone())
                        .collect()
                })
                .or_else(|| existing.map(|value| value.managers.clone()))
                .unwrap_or_default(),
            version,
        }
    }

    fn build_audit(
        command_name: &str,
        actor: &str,
        at: i64,
        row: &AgentAccessReadModel,
        existing: Option<&AgentAccessReadModel>,
    ) -> Vec<DelegationAuditReadModel> {
        if command_name != "DelegateTopic" && command_name != "RevokeDelegation" {
            return Vec::new();
        }
        let previous = existing
            .map(|value| value.delegations.as_slice())
            .unwrap_or(&[]);
        let revoked = command_name == "RevokeDelegation";
        row.delegations
            .iter()
            .filter(|current| {
                let old = previous
                    .iter()
                    .find(|candidate| same_delegation_key(candidate, current));
                if revoked {
                    old.is_some_and(|value| {
                        value.revoked_at.is_none() && current.revoked_at.is_some()
                    })
                } else {
                    old.is_none_or(|value| {
                        value.expires_at != current.expires_at
                            || value.revoked_at != current.revoked_at
                            || value.revoked_by != current.revoked_by
                    })
                }
            })
            .map(|delegation| {
                let action = if revoked { "revoked" } else { "delegated" };
                let kind = delegation.topic_kind as i32;
                let kind_text = kind.to_string();
                let row_id = row.id.simple().to_string();
                let at_text = at.to_string();
                DelegationAuditReadModel {
                    id: deterministic_id(&[
                        "delegation_audit",
                        &row_id,
                        &at_text,
                        action,
                        &delegation.delegator,
                        &kind_text,
                        &delegation.topic_id,
                        &delegation.topic_product,
                    ]),
                    at,
                    actor: actor.to_owned(),
                    action: action.to_owned(),
                    delegation: DelegationAuditEntry {
                        delegator: delegation.delegator.clone(),
                        delegate: format!("{}@{}", row.role, row.product),
                        topic_kind: delegation.topic_kind,
                        topic_id: delegation.topic_id.clone(),
                        topic_product: delegation.topic_product.clone(),
                        expires_at: delegation.expires_at,
                        revoked_at: delegation.revoked_at,
                        revoked_by: delegation.revoked_by.clone(),
                    },
                }
            })
            .collect()
    }
}

fn map_target(target: &AccessTarget) -> AccessTargetReadModel {
    AccessTargetReadModel {
        target: target.target.clone(),
        granted_at: target.granted_at,
        expires_at: target.expires_at,
        revoked_at: target.revoked_at,
        throttle: target.throttle.as_ref().map(map_throttle),
    }
}

fn map_throttle(throttle: &Throttle) -> ThrottleReadModel {
    ThrottleReadModel {
        max_per_hour: throttle.max_per_hour,
        max_per_window: throttle.max_per_window,
        window_ms: throttle.window_ms,
        escalation_role: throttle.escalation_role.clone(),
    }
}

fn map_delegation(delegation: &TopicDelegation) -> DelegationReadModel {
    DelegationReadModel {
        delegator: delegation.delegator.clone(),
        topic_kind: delegation.topic_kind,
        topic_id: delegation.topic_id.clone(),
        topic_product: delegation.topic_product.clone(),
        expires_at: delegation.expires_at,
        revoked_at: delegation.revoked_at,
        revoked_by: delegation.revoked_by.clone(),
    }
}

fn same_delegation_key(left: &DelegationReadModel, right: &DelegationReadModel) -> bool {
    same_agent(&left.delegator, &right.delegator)
        && left.topic_kind == right.topic_kind
        && left.topic_id == right.topic_id
        && left
            .topic_product
            .eq_ignore_ascii_case(&right.topic_product)
}

fn same_agent(left: &str, right: &str) -> bool {
    match (left.rsplit_once('@'), right.rsplit_once('@')) {
        (Some((left_role, left_product)), Some((right_role, right_product)))
            if left_role.starts_with('@') && right_role.starts_with('@') =>
        {
            left_role.eq_ignore_ascii_case(right_role)
                && left_product.eq_ignore_ascii_case(right_product)
        }
        _ => left.eq_ignore_ascii_case(right),
    }
}

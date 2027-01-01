use std::time::{SystemTime, UNIX_EPOCH};

use dtf_seedworks::{
    uuid::Uuid, Aggregate as AggregateContract, AggregateOperation, AggregateResult, AnemicModel,
    CommandToAggregate, ValueObjectMap,
};

use crate::{
    identity::{
        eq_ci, is_lm, is_new, is_owner, is_product, is_role, same_agent, try_parse_agent_target,
        LM_ROLE, OWNER_ROLE,
    },
    specifications::{
        AccessGrantExpiryValidator, AccessManagerAuthorizationValidator, AccessManagersValidator,
        AccessTargetsValidator, AgentAccessRootValidator, DelegateTopicValidator,
        DelegationRevokerValidator, DelegationsValidator, OwnerAuthorizationValidator,
        SingleDelegationRevocationValidator, ThrottleGrantValidator, VersionValidator,
    },
    AccessControl, AccessManager, AccessManagerList, AccessTarget, AgentAccessAnemicModel,
    AgentAccessRoot, ReadAccess, Throttle, TopicDelegation, TopicDelegationList, TopicKind,
    WriteAccess,
};

pub type AgentAccessResult = AggregateResult<AccessControl, AgentAccessAnemicModel>;

/// Commands accepted by the AgentAccess aggregate.
pub trait AgentAccessAggregate: AggregateContract<AccessControl> {
    fn model(&self) -> &AgentAccessAnemicModel;

    fn grant_write(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        expires_at: i64,
        throttle: Option<Throttle>,
    ) -> AgentAccessResult;

    fn grant_read(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        expires_at: i64,
        throttle: Option<Throttle>,
    ) -> AgentAccessResult;

    fn revoke_write(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult;

    fn revoke_read(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult;

    fn delegate_topic(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
        expires_at: i64,
    ) -> AgentAccessResult;

    fn revoke_delegation(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
    ) -> AgentAccessResult;

    fn set_managers(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        managers: &[String],
    ) -> AgentAccessResult;
}

/// AgentAccess aggregate. Operations build candidates without mutating acted-on state.
pub struct Aggregate {
    model: AgentAccessAnemicModel,
}

impl Aggregate {
    pub fn create_instance(model: AgentAccessAnemicModel) -> Self {
        Self { model }
    }

    /// Offline owner decision only. The caller must prove *absence* in raw
    /// history and the approved preimage: a deserialized zero is not proof.
    pub fn preserve_legacy_grants(
        &self,
        command: &CommandToAggregate,
        write: &[usize],
        read: &[usize],
    ) -> Option<AgentAccessResult> {
        let (version, version_rule) = self.version(command);
        let mut candidate = self.model.clone();
        for (targets, indices) in [
            (&mut candidate.write_access.targets, write),
            (&mut candidate.read_access.targets, read),
        ] {
            for &index in indices {
                let target = targets.get_mut(index)?;
                if target.expires_at != 0 || target.revoked_at.is_some() {
                    return None;
                }
                // 2027-02-01 00:00 Moscow, exclusive. Never relative to startup.
                target.expires_at = 1_801_429_200_000;
            }
        }
        candidate.version = version;
        candidate.command_name = command.command_name.clone();
        candidate.subject_name = command.subject_name.clone();
        candidate.correlation_token = command.correlation_token;
        Some(
            AggregateOperation::<AccessControl>::commit(&self.model, candidate)
                .validate_command::<AgentAccessRootValidator>()
                .validate_command::<OwnerAuthorizationValidator>()
                .validate_command::<AccessGrantExpiryValidator>()
                .validate_command::<AccessTargetsValidator>()
                .with_command_validator(version_rule)
                .without_state_assertions(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn grant_candidate(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        expires_at: i64,
        throttle: Option<Throttle>,
        write: bool,
        version: i64,
    ) -> (AgentAccessAnemicModel, ThrottleGrantValidator) {
        let access =
            AccessTarget::create_instance(target, version, expires_at, None, throttle.clone());
        let source = if write {
            &self.model.write_access.targets
        } else {
            &self.model.read_access.targets
        };
        let active = source.iter().any(|existing| {
            existing.revoked_at.is_none()
                && existing.expires_at > version
                && eq_ci(&existing.target, target)
        });
        let changed = !active || !access.is_valid();
        let mut targets = source.clone();
        if changed {
            targets.retain(|existing| !eq_ci(&existing.target, target));
            targets.push(access);
        }
        let root = self.root_for(subject_product, subject_role);
        let managers = self.managers_for_creation(version);
        let candidate = self.create_candidate(
            command,
            version,
            root,
            if write {
                WriteAccess::create_instance(targets.clone())
            } else {
                self.model.write_access.clone()
            },
            if write {
                self.model.read_access.clone()
            } else {
                ReadAccess::create_instance(targets)
            },
            self.model.delegations.clone(),
            managers,
        );
        let throttle_rule = ThrottleGrantValidator::new(changed && throttle.is_some());
        (candidate, throttle_rule)
    }

    fn revoke_candidate(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        write: bool,
        version: i64,
    ) -> AgentAccessAnemicModel {
        let valid_target = AccessTarget::is_valid_target(target);
        let valid_root = is_product(subject_product) && is_role(subject_role);
        if is_new(&self.model) && valid_target && valid_root {
            return self.copy_empty_for_no_op(command, version);
        }

        let source = if write {
            &self.model.write_access.targets
        } else {
            &self.model.read_access.targets
        };
        let active = valid_target.then(|| {
            source.iter().position(|existing| {
                existing.revoked_at.is_none() && eq_ci(&existing.target, target)
            })
        });
        let mut targets = source.clone();
        if let Some(Some(index)) = active {
            let existing = &targets[index];
            targets[index] = AccessTarget::create_instance(
                existing.target.clone(),
                existing.granted_at,
                existing.expires_at,
                Some(version),
                existing.throttle.clone(),
            );
        } else if is_new(&self.model) && !valid_target {
            targets.push(AccessTarget::create_instance(
                target, version, 0, None, None,
            ));
        }
        self.create_candidate(
            command,
            version,
            self.root_for(subject_product, subject_role),
            if write {
                WriteAccess::create_instance(targets.clone())
            } else {
                self.model.write_access.clone()
            },
            if write {
                self.model.read_access.clone()
            } else {
                ReadAccess::create_instance(targets)
            },
            self.model.delegations.clone(),
            self.model.managers.clone(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn delegate_candidate(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
        expires_at: i64,
        version: i64,
    ) -> (AgentAccessAnemicModel, DelegateTopicValidator) {
        let parsed = try_parse_agent_target(delegate);
        let root = parsed.as_ref().map_or_else(
            || AgentAccessRoot::create_instance(delegate, ""),
            |(product, role)| self.root_for(product, role),
        );
        let delegation = TopicDelegation::create_instance(
            command.subject_name.clone(),
            topic_kind,
            topic_id,
            topic_product,
            expires_at,
            None,
            None,
        );
        let valid_input = parsed.is_some()
            && !topic_id.trim().is_empty()
            && is_product(topic_product)
            && expires_at > version;
        let duplicate = valid_input
            && self.model.delegations.items.iter().any(|existing| {
                existing.same_key(&delegation)
                    && existing.revoked_at.is_none()
                    && existing.expires_at > version
            });
        let mut delegations = self.model.delegations.items.clone();
        if !duplicate {
            delegations.retain(|existing| !existing.same_key(&delegation));
            delegations.push(delegation.clone());
        }
        let candidate = self.create_candidate(
            command,
            version,
            root,
            self.model.write_access.clone(),
            self.model.read_access.clone(),
            TopicDelegationList::create_instance(delegations),
            self.managers_for_creation(version),
        );
        (
            candidate,
            DelegateTopicValidator::new(delegation, !duplicate),
        )
    }

    fn revoke_delegation_candidate(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
        version: i64,
    ) -> AgentAccessAnemicModel {
        let parsed = try_parse_agent_target(delegate);
        let root = parsed.as_ref().map_or_else(
            || AgentAccessRoot::create_instance(delegate, ""),
            |(product, role)| self.root_for(product, role),
        );
        let matches = self
            .model
            .delegations
            .items
            .iter()
            .enumerate()
            .filter(|(_, delegation)| {
                delegation.revoked_at.is_none()
                    && delegation.topic_kind == topic_kind
                    && delegation.topic_id == topic_id
                    && eq_ci(&delegation.topic_product, topic_product)
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let permitted = matches
            .iter()
            .copied()
            .filter(|index| {
                can_revoke(&self.model.delegations.items[*index], &command.subject_name)
            })
            .collect::<Vec<_>>();
        let selected = match permitted.as_slice() {
            [index] => Some(*index),
            [] if matches.len() == 1 => Some(matches[0]),
            _ => None,
        };
        let mut delegations = self.model.delegations.items.clone();
        if let Some(index) = selected {
            let existing = &delegations[index];
            delegations[index] = TopicDelegation::create_instance(
                existing.delegator.clone(),
                existing.topic_kind,
                existing.topic_id.clone(),
                existing.topic_product.clone(),
                existing.expires_at,
                Some(version),
                Some(command.subject_name.clone()),
            );
        }
        self.create_candidate(
            command,
            version,
            root,
            self.model.write_access.clone(),
            self.model.read_access.clone(),
            TopicDelegationList::create_instance(delegations),
            self.model.managers.clone(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_candidate(
        &self,
        command: &CommandToAggregate,
        version: i64,
        root: AgentAccessRoot,
        write_access: WriteAccess,
        read_access: ReadAccess,
        delegations: TopicDelegationList,
        managers: AccessManagerList,
    ) -> AgentAccessAnemicModel {
        AgentAccessAnemicModel {
            id: if self.model.id == Uuid::nil() {
                Uuid::new_v4()
            } else {
                self.model.id
            },
            version,
            command_name: command.command_name.clone(),
            subject_name: command.subject_name.clone(),
            correlation_token: command.correlation_token,
            root,
            write_access,
            read_access,
            delegations,
            managers,
            is_default: false,
        }
    }

    fn copy_empty_for_no_op(
        &self,
        command: &CommandToAggregate,
        version: i64,
    ) -> AgentAccessAnemicModel {
        AgentAccessAnemicModel {
            id: self.model.id,
            version,
            command_name: command.command_name.clone(),
            subject_name: command.subject_name.clone(),
            correlation_token: command.correlation_token,
            root: self.model.root.clone(),
            write_access: self.model.write_access.clone(),
            read_access: self.model.read_access.clone(),
            delegations: self.model.delegations.clone(),
            managers: self.model.managers.clone(),
            is_default: true,
        }
    }

    fn root_for(&self, product: &str, role: &str) -> AgentAccessRoot {
        let requested = AgentAccessRoot::create_instance(product, role);
        if is_new(&self.model) {
            requested
        } else if eq_ci(&self.model.root.product, product) && eq_ci(&self.model.root.role, role) {
            self.model.root.clone()
        } else {
            requested
        }
    }

    fn managers_for_creation(&self, version: i64) -> AccessManagerList {
        if is_new(&self.model) {
            AccessManagerList::create_instance(vec![
                AccessManager::create_instance(OWNER_ROLE, version),
                AccessManager::create_instance(LM_ROLE, version),
            ])
        } else {
            self.model.managers.clone()
        }
    }

    fn version(&self, command: &CommandToAggregate) -> (i64, VersionValidator) {
        let requested = if command.version > 0 {
            command.version
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| {
                    duration.as_millis().try_into().unwrap_or(i64::MAX)
                })
        };
        VersionValidator::resolve(self.model.version, requested)
    }
}

fn can_revoke(delegation: &TopicDelegation, actor: &str) -> bool {
    same_agent(&delegation.delegator, actor) || is_owner(actor) || is_lm(actor)
}

impl AnemicModel<AccessControl> for Aggregate {
    fn id(&self) -> Uuid {
        self.model.id()
    }

    fn version(&self) -> i64 {
        self.model.version()
    }

    fn correlation_token(&self) -> Uuid {
        self.model.correlation_token()
    }

    fn command_name(&self) -> &str {
        self.model.command_name()
    }

    fn subject_name(&self) -> &str {
        self.model.subject_name()
    }

    fn value_objects(&self) -> ValueObjectMap {
        self.model.value_objects()
    }
}

impl AggregateContract<AccessControl> for Aggregate {}

impl AgentAccessAggregate for Aggregate {
    fn model(&self) -> &AgentAccessAnemicModel {
        &self.model
    }

    fn grant_write(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        expires_at: i64,
        throttle: Option<Throttle>,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let (candidate, throttle_rule) = self.grant_candidate(
            command,
            subject_product,
            subject_role,
            target,
            expires_at,
            throttle,
            true,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<AccessManagerAuthorizationValidator>()
            .validate_command::<AccessGrantExpiryValidator>()
            .validate_command::<AccessTargetsValidator>()
            .with_command_validator(throttle_rule)
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn grant_read(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
        expires_at: i64,
        throttle: Option<Throttle>,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let (candidate, throttle_rule) = self.grant_candidate(
            command,
            subject_product,
            subject_role,
            target,
            expires_at,
            throttle,
            false,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<AccessManagerAuthorizationValidator>()
            .validate_command::<AccessGrantExpiryValidator>()
            .validate_command::<AccessTargetsValidator>()
            .with_command_validator(throttle_rule)
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn revoke_write(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let candidate = self.revoke_candidate(
            command,
            subject_product,
            subject_role,
            target,
            true,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<AccessManagerAuthorizationValidator>()
            .validate_command::<AccessTargetsValidator>()
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn revoke_read(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let candidate = self.revoke_candidate(
            command,
            subject_product,
            subject_role,
            target,
            false,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<AccessManagerAuthorizationValidator>()
            .validate_command::<AccessTargetsValidator>()
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn delegate_topic(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
        expires_at: i64,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let (candidate, delegate_rule) = self.delegate_candidate(
            command,
            delegate,
            topic_kind,
            topic_id,
            topic_product,
            expires_at,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .with_command_validator(delegate_rule)
            .validate_command::<DelegationsValidator>()
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn revoke_delegation(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let candidate = self.revoke_delegation_candidate(
            command,
            delegate,
            topic_kind,
            topic_id,
            topic_product,
            version,
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<DelegationRevokerValidator>()
            .validate_command::<SingleDelegationRevocationValidator>()
            .validate_command::<DelegationsValidator>()
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }

    fn set_managers(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        managers: &[String],
    ) -> AgentAccessResult {
        let (version, version_rule) = self.version(command);
        let mut replacements = Vec::<AccessManager>::new();
        for manager_role in managers {
            if replacements
                .iter()
                .any(|existing| eq_ci(&existing.manager_role, manager_role))
            {
                continue;
            }
            let since = self
                .model
                .managers
                .items
                .iter()
                .find(|existing| eq_ci(&existing.manager_role, manager_role))
                .map_or(version, |existing| existing.since);
            replacements.push(AccessManager::create_instance(manager_role, since));
        }
        let candidate = self.create_candidate(
            command,
            version,
            self.root_for(subject_product, subject_role),
            self.model.write_access.clone(),
            self.model.read_access.clone(),
            self.model.delegations.clone(),
            AccessManagerList::create_instance(replacements),
        );
        AggregateOperation::<AccessControl>::commit(&self.model, candidate)
            .validate_command::<AgentAccessRootValidator>()
            .validate_command::<OwnerAuthorizationValidator>()
            .validate_command::<AccessManagersValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
    }
}

use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{
    identity::{
        eq_ci, format, is_access_manager, is_agent_target, is_lm, is_new, is_owner, same_agent,
        same_root,
    },
    AccessControl, AccessTarget, AgentAccessAnemicModel, TopicDelegation,
};

type AccessData = BusinessOperationData<AccessControl, AgentAccessAnemicModel>;

#[derive(Default)]
pub(crate) struct AgentAccessRootValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for AgentAccessRootValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let aggregate = data.aggregate();
        let model = data.model();
        (model.root.is_valid() && (is_new(aggregate) || same_root(&aggregate.root, &model.root)))
            || (is_new(aggregate)
                && is_new(model)
                && matches!(
                    model.command_name.as_str(),
                    "RevokeWriteAccess" | "RevokeReadAccess"
                )
                && model.write_access.targets.is_empty()
                && model.read_access.targets.is_empty()
                && model.delegations.items.is_empty()
                && model.managers.items.is_empty())
    }

    fn reason(&self) -> &str {
        "product/role: идентичность агента обязательна и неизменяема"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for AgentAccessRootValidator
{
}

#[derive(Default)]
pub(crate) struct AccessManagerAuthorizationValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for AccessManagerAuthorizationValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        is_access_manager(data.model(), &data.model().subject_name)
    }

    fn reason(&self) -> &str {
        "AC1: инициатор не является AccessManager агента"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for AccessManagerAuthorizationValidator
{
}

#[derive(Default)]
pub(crate) struct OwnerAuthorizationValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for OwnerAuthorizationValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        is_owner(&data.model().subject_name)
    }

    fn reason(&self) -> &str {
        "SetManagers: полную замену списка выполняет только владелец"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for OwnerAuthorizationValidator
{
}

#[derive(Default)]
pub(crate) struct AccessGrantExpiryValidator;

impl AccessGrantExpiryValidator {
    fn valid(targets: &[AccessTarget], inherited: &[AccessTarget]) -> bool {
        targets
            .iter()
            .all(|target| target.expires_at > target.granted_at || is_inherited(target, inherited))
    }
}

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for AccessGrantExpiryValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        Self::valid(
            &data.model().write_access.targets,
            &data.aggregate().write_access.targets,
        ) && Self::valid(
            &data.model().read_access.targets,
            &data.aggregate().read_access.targets,
        )
    }

    fn reason(&self) -> &str {
        "AC3: expiresAt обязателен и должен быть больше grantedAt"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for AccessGrantExpiryValidator
{
}

#[derive(Default)]
pub(crate) struct AccessTargetsValidator;

impl AccessTargetsValidator {
    fn valid(targets: &[AccessTarget], inherited: &[AccessTarget]) -> bool {
        targets
            .iter()
            .all(|target| target.is_valid() || is_inherited(target, inherited))
            && targets.iter().enumerate().all(|(index, target)| {
                targets[..index]
                    .iter()
                    .all(|other| !eq_ci(&target.target, &other.target))
            })
    }
}

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for AccessTargetsValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        Self::valid(
            &data.model().write_access.targets,
            &data.aggregate().write_access.targets,
        ) && Self::valid(
            &data.model().read_access.targets,
            &data.aggregate().read_access.targets,
        )
    }

    fn reason(&self) -> &str {
        "target: невалидная цель, throttle или дубль активной/исторической цели"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for AccessTargetsValidator {}

fn is_inherited(target: &AccessTarget, inherited: &[AccessTarget]) -> bool {
    target.expires_at == 0
        && inherited.iter().any(|existing| {
            existing.expires_at == 0
                && existing.granted_at == target.granted_at
                && eq_ci(&existing.target, &target.target)
        })
}

pub(crate) struct ThrottleGrantValidator {
    introduced: bool,
}

impl ThrottleGrantValidator {
    pub(crate) fn new(introduced: bool) -> Self {
        Self { introduced }
    }
}

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for ThrottleGrantValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        is_lm(&data.model().subject_name) || !self.introduced
    }

    fn reason(&self) -> &str {
        "throttle: эксплуатационные лимиты при grant задаёт только LM"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for ThrottleGrantValidator {}

#[derive(Default)]
pub(crate) struct AccessManagersValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for AccessManagersValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let managers = &data.model().managers.items;
        managers.iter().all(|manager| manager.is_valid())
            && managers.iter().enumerate().all(|(index, manager)| {
                managers[..index]
                    .iter()
                    .all(|other| !eq_ci(&manager.manager_role, &other.manager_role))
            })
    }

    fn reason(&self) -> &str {
        "managers: managerRole/since невалидны или список содержит дубли"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for AccessManagersValidator {}

#[derive(Default)]
pub(crate) struct DelegationsValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for DelegationsValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let delegations = &data.model().delegations.items;
        delegations.iter().all(TopicDelegation::is_valid)
            && delegations.iter().enumerate().all(|(index, delegation)| {
                delegations[..index]
                    .iter()
                    .all(|other| !delegation.same_key(other))
            })
    }

    fn reason(&self) -> &str {
        "delegation: невалидная тема, revokedBy или дубль делегации"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for DelegationsValidator {}

pub(crate) struct DelegateTopicValidator {
    delegation: TopicDelegation,
    added: bool,
}

impl DelegateTopicValidator {
    pub(crate) fn new(delegation: TopicDelegation, added: bool) -> Self {
        Self { delegation, added }
    }
}

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for DelegateTopicValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let model = data.model();
        is_agent_target(&model.subject_name)
            && !same_agent(&model.subject_name, &format(&model.root))
            && (!self.added
                || (same_agent(&self.delegation.delegator, &model.subject_name)
                    && self.delegation.expires_at > model.version
                    && self.delegation.revoked_at.is_none()
                    && self.delegation.revoked_by.is_none()))
    }

    fn reason(&self) -> &str {
        "AC3: expiresAt должен быть в будущем; delegator совпадает с SubjectName; delegate != delegator"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for DelegateTopicValidator {}

#[derive(Default)]
pub(crate) struct DelegationRevokerValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for DelegationRevokerValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let aggregate = data.aggregate();
        let model = data.model();
        model
            .delegations
            .items
            .iter()
            .filter(|candidate| candidate.revoked_at.is_some())
            .filter(|candidate| {
                aggregate
                    .delegations
                    .items
                    .iter()
                    .all(|original| original != *candidate)
            })
            .all(|candidate| {
                aggregate
                    .delegations
                    .items
                    .iter()
                    .find(|original| original.same_key(candidate))
                    .is_some_and(|original| {
                        original.revoked_at.is_none()
                            && candidate.revoked_at == Some(model.version)
                            && candidate.revoked_by.as_deref() == Some(model.subject_name.as_str())
                            && (same_agent(&original.delegator, &model.subject_name)
                                || is_owner(&model.subject_name)
                                || is_lm(&model.subject_name))
                    })
            })
    }

    fn reason(&self) -> &str {
        "AC4: отозвать делегацию могут только делегатор, владелец и LM"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for DelegationRevokerValidator
{
}

#[derive(Default)]
pub(crate) struct SingleDelegationRevocationValidator;

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel>
    for SingleDelegationRevocationValidator
{
    fn is_satisfied_by(&self, data: &AccessData) -> bool {
        let aggregate = data.aggregate();
        let model = data.model();
        model
            .delegations
            .items
            .iter()
            .filter(|candidate| {
                candidate.revoked_at == Some(model.version)
                    && candidate.revoked_by.as_deref() == Some(model.subject_name.as_str())
                    && aggregate
                        .delegations
                        .items
                        .iter()
                        .all(|original| original != *candidate)
            })
            .count()
            == 1
    }

    fn reason(&self) -> &str {
        "delegation: запись не найдена или ключ не даёт однозначный отзыв"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel>
    for SingleDelegationRevocationValidator
{
}

pub(crate) struct VersionValidator {
    reason: String,
    exhausted: bool,
}

impl VersionValidator {
    pub(crate) fn resolve(previous: i64, requested: i64) -> (i64, Self) {
        if previous == 0 || requested > previous {
            return (
                requested,
                Self {
                    reason: String::new(),
                    exhausted: false,
                },
            );
        }
        if previous == i64::MAX {
            return (
                previous,
                Self {
                    reason: "version: достигнут максимум DTF Version, previous+1 невозможен".into(),
                    exhausted: true,
                },
            );
        }
        let adjusted = previous + 1;
        (
            adjusted,
            Self {
                reason: format!(
                    "version: входная метка {requested} не монотонна; использована {adjusted} (previous+1)"
                ),
                exhausted: false,
            },
        )
    }
}

impl BusinessOperationSpecification<AccessControl, AgentAccessAnemicModel> for VersionValidator {
    fn is_satisfied_by(&self, _data: &AccessData) -> bool {
        self.reason.is_empty()
    }

    fn reason(&self) -> &str {
        &self.reason
    }

    fn domain_result(&self) -> DomainOperationResult {
        if self.exhausted {
            DomainOperationResult::Exception
        } else {
            DomainOperationResult::WithWarnings
        }
    }
}

impl BusinessOperationValidator<AccessControl, AgentAccessAnemicModel> for VersionValidator {}

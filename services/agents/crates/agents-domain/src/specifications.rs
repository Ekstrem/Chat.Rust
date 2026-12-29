use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};

use crate::{AgentAnemicModel, Agents};

type AgentData = BusinessOperationData<Agents, AgentAnemicModel>;

macro_rules! validator {
    ($name:ident, $reason:expr, $rule:expr) => {
        #[derive(Default)]
        pub(crate) struct $name;
        impl BusinessOperationSpecification<Agents, AgentAnemicModel> for $name {
            fn is_satisfied_by(&self, data: &AgentData) -> bool {
                ($rule)(data)
            }
            fn reason(&self) -> &str {
                $reason
            }
            fn domain_result(&self) -> DomainOperationResult {
                DomainOperationResult::Exception
            }
        }
        impl BusinessOperationValidator<Agents, AgentAnemicModel> for $name {}
    };
}

validator!(
    NotRemovedValidator,
    "agent: роль снята владельцем; состояние Removed терминально",
    |data: &AgentData| !data.aggregate().state.is_removed()
);
validator!(
    AgentRootValidator,
    "product/role: обязательны; composite role not allowed",
    |data: &AgentData| data.model().root.is_valid()
);
validator!(
    AgentIdentityValidator,
    "product/role: доменная идентичность существующего агента неизменна",
    |data: &AgentData| {
        let previous = &data.aggregate().root;
        !previous.has_identity() || previous == &data.model().root
    }
);
validator!(
    SessionBindingValidator,
    "sessionId: Bound требует непустой sessionId; Unbound/Removed не содержат SessionBinding",
    |data: &AgentData| {
        let model = data.model();
        model.state.is_valid()
            && if model.state.is_bound() {
                model
                    .binding()
                    .is_some_and(|binding| !binding.session_id.trim().is_empty())
            } else {
                model.binding().is_none()
            }
    }
);

pub(crate) struct VersionValidator {
    valid: bool,
}

impl VersionValidator {
    pub fn new(valid: bool) -> Self {
        Self { valid }
    }
}

impl BusinessOperationSpecification<Agents, AgentAnemicModel> for VersionValidator {
    fn is_satisfied_by(&self, _data: &AgentData) -> bool {
        self.valid
    }
    fn reason(&self) -> &str {
        "version: достигнут максимум DTF Version, previous+1 невозможен"
    }
    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Agents, AgentAnemicModel> for VersionValidator {}

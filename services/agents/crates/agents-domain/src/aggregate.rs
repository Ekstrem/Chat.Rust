use std::time::{SystemTime, UNIX_EPOCH};

use dtf_seedworks::{
    uuid::Uuid, Aggregate as AggregateContract, AggregateOperation, AggregateResult, AnemicModel,
    BusinessOperationData, CommandToAggregate, DomainEventData, DomainOperationResult,
    EventUnavailable, ValueObjectMap,
};

use crate::{
    contract_mode::AgentsContractMode,
    specifications::{
        AgentIdentityValidator, AgentRootValidator, NotRemovedValidator, SessionBindingValidator,
        VersionValidator,
    },
    AgentAnemicModel, AgentRoot, AgentState, Agents, SessionBinding,
};

pub struct AgentResult {
    inner: AggregateResult<Agents, AgentAnemicModel>,
    publishable: bool,
}

impl AgentResult {
    fn without_event(inner: AggregateResult<Agents, AgentAnemicModel>) -> Self {
        Self {
            inner,
            publishable: false,
        }
    }

    pub fn result(&self) -> DomainOperationResult {
        self.inner.result()
    }

    pub fn reasons(&self) -> &[String] {
        self.inner.reasons()
    }

    pub fn business_operation_data(&self) -> &BusinessOperationData<Agents, AgentAnemicModel> {
        self.inner.business_operation_data()
    }

    pub fn changed_value_objects(&self) -> ValueObjectMap {
        self.inner.changed_value_objects()
    }

    pub fn is_publishable(&self) -> bool {
        self.publishable && self.inner.is_publishable()
    }

    pub fn try_event(&self) -> Result<DomainEventData<Agents>, EventUnavailable> {
        if self.is_publishable() {
            self.inner.try_event()
        } else {
            Err(EventUnavailable)
        }
    }
}

impl From<AggregateResult<Agents, AgentAnemicModel>> for AgentResult {
    fn from(inner: AggregateResult<Agents, AgentAnemicModel>) -> Self {
        let publishable = inner.is_publishable();
        Self { inner, publishable }
    }
}

pub trait AgentAggregate: AggregateContract<Agents> {
    fn model(&self) -> &AgentAnemicModel;
    fn register_session(
        &self,
        command: &CommandToAggregate,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> AgentResult;
    fn deregister_session(&self, command: &CommandToAggregate) -> AgentResult;
    fn remove_agent(&self, command: &CommandToAggregate) -> AgentResult;
}

pub struct Aggregate {
    model: AgentAnemicModel,
    mode: AgentsContractMode,
}

impl Aggregate {
    pub fn create_instance(model: AgentAnemicModel) -> Self {
        Self::create_instance_with_mode(model, AgentsContractMode::default())
    }

    pub fn create_instance_with_mode(model: AgentAnemicModel, mode: AgentsContractMode) -> Self {
        Self { model, mode }
    }

    fn candidate(
        &self,
        command: &CommandToAggregate,
        version: i64,
        state: AgentState,
        binding: SessionBinding,
        root: AgentRoot,
    ) -> AgentAnemicModel {
        AgentAnemicModel {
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
            session_binding: binding,
            state,
            is_default: false,
        }
    }

    fn version(&self, command: &CommandToAggregate) -> (i64, VersionValidator) {
        let requested = if command.version > 0 {
            command.version
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64
        };
        if self.model.version == 0 || requested > self.model.version {
            (requested, VersionValidator::new(true))
        } else if self.model.version == i64::MAX {
            (self.model.version, VersionValidator::new(false))
        } else {
            (self.model.version + 1, VersionValidator::new(true))
        }
    }
}

impl AnemicModel<Agents> for Aggregate {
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

impl AggregateContract<Agents> for Aggregate {}

impl AgentAggregate for Aggregate {
    fn model(&self) -> &AgentAnemicModel {
        &self.model
    }

    fn register_session(
        &self,
        command: &CommandToAggregate,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> AgentResult {
        let (version, version_rule) = self.version(command);
        let same_binding = self.model.state.is_bound()
            && self
                .model
                .binding()
                .is_some_and(|binding| binding.session_id == session_id);
        let candidate = if same_binding {
            self.model.clone()
        } else {
            self.candidate(
                command,
                version,
                AgentState::bound(),
                SessionBinding::create_instance(session_id, version),
                AgentRoot::create_instance(product, role),
            )
        };
        AggregateOperation::<Agents>::commit(&self.model, candidate)
            .validate_command::<NotRemovedValidator>()
            .validate_command::<AgentRootValidator>()
            .validate_command::<AgentIdentityValidator>()
            .validate_command::<SessionBindingValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
            .into()
    }

    fn deregister_session(&self, command: &CommandToAggregate) -> AgentResult {
        let missing_identity = !self.model.root.has_identity();
        let legacy_missing = self.mode == AgentsContractMode::Legacy && missing_identity;
        let already_unbound = self.model.state.is_unbound() && self.model.binding().is_none();
        let no_op = missing_identity || already_unbound;
        let (version, mut version_rule) = self.version(command);
        if no_op {
            version_rule = VersionValidator::new(true);
        }
        let candidate = if no_op {
            self.model.clone()
        } else {
            self.candidate(
                command,
                version,
                AgentState::unbound(),
                SessionBinding::empty(),
                self.model.root.clone(),
            )
        };
        let operation = AggregateOperation::<Agents>::commit(&self.model, candidate)
            .validate_command::<NotRemovedValidator>();
        let operation = if legacy_missing {
            operation
        } else {
            operation.validate_command::<AgentRootValidator>()
        };
        let result = operation
            .validate_command::<SessionBindingValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions();
        if legacy_missing {
            AgentResult::without_event(result)
        } else {
            result.into()
        }
    }

    fn remove_agent(&self, command: &CommandToAggregate) -> AgentResult {
        let (version, version_rule) = self.version(command);
        let candidate = self.candidate(
            command,
            version,
            AgentState::removed(),
            SessionBinding::empty(),
            self.model.root.clone(),
        );
        AggregateOperation::<Agents>::commit(&self.model, candidate)
            .validate_command::<NotRemovedValidator>()
            .validate_command::<AgentRootValidator>()
            .validate_command::<SessionBindingValidator>()
            .with_command_validator(version_rule)
            .without_state_assertions()
            .into()
    }
}

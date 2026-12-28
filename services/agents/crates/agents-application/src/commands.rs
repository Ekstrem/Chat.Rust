use std::sync::Arc;

use agents_domain::{AgentAnemicModel, AgentResult, Agents};
use agents_domain_services::{AggregateCompletion, AggregateProvider};
use agents_internal_contracts::{agent_id, AgentOperationResult, AgentRegistrationReceipt};
use agents_storage::{AgentSessionReservationStore, PostgresAgentsReadStore};
use dtf_seedworks::{
    AnemicModelRepository, CommandToAggregate, DomainOperationResult, RepositoryError,
};
use uuid::Uuid;

const SESSION_CONFLICT: &str = "session bound to another identity";

#[derive(Debug, Clone)]
pub struct RegisterCommand {
    pub correlation_token: Uuid,
    pub product: String,
    pub role: String,
    pub session_id: String,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct DeregisterCommand {
    pub correlation_token: Uuid,
    pub product: String,
    pub role: String,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct RemoveCommand {
    pub correlation_token: Uuid,
    pub product: String,
    pub role: String,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub enum AgentCommand {
    Register(RegisterCommand),
    Deregister(DeregisterCommand),
    Remove(RemoveCommand),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentRegistrationOutcome {
    Registered(AgentRegistrationReceipt),
    Rejected(AgentOperationResult),
    CorrelationConflict(Uuid),
    Superseded(Uuid),
}

impl AgentRegistrationOutcome {
    fn into_legacy_result(self) -> AgentOperationResult {
        match self {
            Self::Registered(receipt) => success(receipt.agent_id, receipt.warnings),
            Self::Rejected(result) => result,
            // The pre-credential API historically accepted an early correlation retry.
            Self::CorrelationConflict(id) | Self::Superseded(id) => success(id, Vec::new()),
        }
    }
}

#[derive(Clone)]
pub struct AgentCommands {
    provider: Arc<AggregateProvider>,
    repository: Arc<dyn AnemicModelRepository<Agents, AgentAnemicModel>>,
    reservations: AgentSessionReservationStore,
    read_store: PostgresAgentsReadStore,
}

impl AgentCommands {
    pub(crate) fn new(
        provider: Arc<AggregateProvider>,
        repository: Arc<dyn AnemicModelRepository<Agents, AgentAnemicModel>>,
        reservations: AgentSessionReservationStore,
        read_store: PostgresAgentsReadStore,
    ) -> Self {
        Self {
            provider,
            repository,
            reservations,
            read_store,
        }
    }

    pub async fn execute(
        &self,
        command: AgentCommand,
    ) -> Result<AgentOperationResult, RepositoryError> {
        let token = correlation_token(&command);
        if let Some(existing) = self.repository.get_by_correlation_token(token).await? {
            return Ok(success(existing.id, Vec::new()));
        }

        match command {
            AgentCommand::Register(request) => self
                .register_internal(request, false)
                .await
                .map(AgentRegistrationOutcome::into_legacy_result),
            AgentCommand::Deregister(request) => self.deregister(request).await,
            AgentCommand::Remove(request) => self.remove(request).await,
        }
    }

    /// Registers a mapped session and returns only canonical persisted data.
    /// Exact session-name mapping is an API transport precondition. Its unique
    /// (product, role) pair is also the persisted part of that fingerprint.
    pub async fn register_with_receipt(
        &self,
        request: RegisterCommand,
    ) -> Result<AgentRegistrationOutcome, RepositoryError> {
        if let Some(existing) = self
            .repository
            .get_by_correlation_token(request.correlation_token)
            .await?
        {
            return self.replay_registration(&request, existing).await;
        }
        self.register_internal(request, true).await
    }

    async fn register_internal(
        &self,
        request: RegisterCommand,
        credential: bool,
    ) -> Result<AgentRegistrationOutcome, RepositoryError> {
        let id = agent_id(&request.product, &request.role);
        let bound_to_another = self.read_store.list(None).await?.into_iter().any(|row| {
            row.id != id
                && row.state == "Bound"
                && row.session_id.as_deref() == Some(request.session_id.as_str())
        });
        if bound_to_another {
            return Ok(AgentRegistrationOutcome::Rejected(fail_one(
                SESSION_CONFLICT,
            )));
        }

        let reservation = self
            .reservations
            .try_reserve(&request.product, &request.role, &request.session_id)
            .await?;
        if !reservation.success {
            return Ok(AgentRegistrationOutcome::Rejected(fail_one(
                SESSION_CONFLICT,
            )));
        }

        let (aggregate, completion) = match self.provider.get_aggregate_with_completion(id).await {
            Ok(value) => value,
            Err(error) => {
                return self
                    .recover_register(&request, reservation.previous_session_id, error, credential)
                    .await;
            }
        };
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "RegisterSession",
            &request.subject_name,
            request.correlation_token,
            request.version,
        );
        let result = aggregate.register_session(
            &command,
            &request.product,
            &request.role,
            &request.session_id,
        );
        if let Err(error) = completion.wait().await {
            return self
                .recover_register(
                    &request,
                    reservation.previous_session_id,
                    RepositoryError::Failure(error.to_string()),
                    credential,
                )
                .await;
        }

        if result.result() == DomainOperationResult::Exception {
            self.reservations
                .rollback(
                    &request.product,
                    &request.role,
                    &request.session_id,
                    reservation.previous_session_id.as_deref(),
                )
                .await?;
            return Ok(AgentRegistrationOutcome::Rejected(failure(
                result.reasons().to_vec(),
            )));
        }
        let committed = result.is_publishable();
        let receipt = registration_receipt(
            result.business_operation_data().model(),
            with_warning(&result, warning),
            committed,
        )?;
        Ok(AgentRegistrationOutcome::Registered(receipt))
    }

    async fn recover_register(
        &self,
        request: &RegisterCommand,
        previous_session_id: Option<String>,
        error: RepositoryError,
        credential: bool,
    ) -> Result<AgentRegistrationOutcome, RepositoryError> {
        if let Some(existing) = self
            .repository
            .get_by_correlation_token(request.correlation_token)
            .await?
        {
            let outcome = if credential {
                self.replay_registration(request, existing).await?
            } else {
                AgentRegistrationOutcome::Registered(registration_receipt(
                    &existing,
                    Vec::new(),
                    true,
                )?)
            };
            if !matches!(outcome, AgentRegistrationOutcome::Registered(_)) {
                self.reservations
                    .rollback(
                        &request.product,
                        &request.role,
                        &request.session_id,
                        previous_session_id.as_deref(),
                    )
                    .await?;
            }
            return Ok(outcome);
        }
        self.reservations
            .rollback(
                &request.product,
                &request.role,
                &request.session_id,
                previous_session_id.as_deref(),
            )
            .await?;
        Err(error)
    }

    async fn replay_registration(
        &self,
        request: &RegisterCommand,
        original: AgentAnemicModel,
    ) -> Result<AgentRegistrationOutcome, RepositoryError> {
        let original_session = original
            .binding()
            .map(|binding| binding.session_id.as_str());
        if original.command_name != "RegisterSession"
            || original.root.product != request.product
            || original.root.role != request.role
            || original_session != Some(request.session_id.as_str())
        {
            return Ok(AgentRegistrationOutcome::CorrelationConflict(original.id));
        }

        let current = self
            .repository
            .get_by_id(original.id)
            .await?
            .pop()
            .ok_or(RepositoryError::NotFound(original.id))?;
        let still_same_session = current.state.is_bound()
            && current.root == original.root
            && current.binding().map(|binding| binding.session_id.as_str()) == original_session;
        if !still_same_session {
            return Ok(AgentRegistrationOutcome::Superseded(original.id));
        }
        Ok(AgentRegistrationOutcome::Registered(registration_receipt(
            &current,
            Vec::new(),
            true,
        )?))
    }

    async fn deregister(
        &self,
        request: DeregisterCommand,
    ) -> Result<AgentOperationResult, RepositoryError> {
        let id = agent_id(&request.product, &request.role);
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "DeregisterSession",
            &request.subject_name,
            request.correlation_token,
            request.version,
        );
        let result = aggregate.deregister_session(&command);
        self.complete_release(
            id,
            request.correlation_token,
            &request.product,
            &request.role,
            result,
            warning,
            completion,
        )
        .await
    }

    async fn remove(
        &self,
        request: RemoveCommand,
    ) -> Result<AgentOperationResult, RepositoryError> {
        let id = agent_id(&request.product, &request.role);
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "RemoveAgent",
            &request.subject_name,
            request.correlation_token,
            request.version,
        );
        let result = aggregate.remove_agent(&command);
        self.complete_release(
            id,
            request.correlation_token,
            &request.product,
            &request.role,
            result,
            warning,
            completion,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn complete_release(
        &self,
        id: Uuid,
        correlation_token: Uuid,
        product: &str,
        role: &str,
        result: AgentResult,
        warning: Option<String>,
        completion: AggregateCompletion,
    ) -> Result<AgentOperationResult, RepositoryError> {
        if let Err(error) = completion.wait().await {
            if let Some(existing) = self
                .repository
                .get_by_correlation_token(correlation_token)
                .await?
            {
                return Ok(success(existing.id, Vec::new()));
            }
            return Err(RepositoryError::Failure(error.to_string()));
        }

        if result.result() == DomainOperationResult::Exception {
            return Ok(failure(result.reasons().to_vec()));
        }
        if result.business_operation_data().model().root.has_identity() {
            self.reservations.release(product, role).await?;
        }
        Ok(success(id, with_warning(&result, warning)))
    }
}

fn registration_receipt(
    model: &AgentAnemicModel,
    warnings: Vec<String>,
    committed: bool,
) -> Result<AgentRegistrationReceipt, RepositoryError> {
    let session_id = model
        .binding()
        .map(|binding| binding.session_id.clone())
        .filter(|session_id| model.state.is_bound() && !session_id.trim().is_empty())
        .ok_or_else(|| {
            RepositoryError::Failure("persisted registration has no active session".into())
        })?;
    Ok(AgentRegistrationReceipt {
        agent_id: model.id,
        product: model.root.product.clone(),
        role: model.root.role.clone(),
        session_id,
        warnings,
        committed,
    })
}

fn correlation_token(command: &AgentCommand) -> Uuid {
    match command {
        AgentCommand::Register(request) => request.correlation_token,
        AgentCommand::Deregister(request) => request.correlation_token,
        AgentCommand::Remove(request) => request.correlation_token,
    }
}

fn resolve_command(
    previous: i64,
    name: &str,
    actor: &str,
    correlation_token: Uuid,
    requested_version: i64,
) -> (CommandToAggregate, Option<String>) {
    let requested = if requested_version > 0 {
        requested_version
    } else {
        unix_ms()
    };
    let adjusted = if previous == i64::MAX {
        requested
    } else {
        requested.max(previous + 1)
    };
    let warning = (adjusted != requested).then(|| {
        format!(
            "version: входная метка {requested} не монотонна; использована {adjusted} (previous+1)"
        )
    });
    (
        CommandToAggregate::commit(correlation_token, name, actor, adjusted),
        warning,
    )
}

fn with_warning(result: &AgentResult, warning: Option<String>) -> Vec<String> {
    let mut reasons = result.reasons().to_vec();
    if let Some(warning) = warning {
        reasons.push(warning);
    }
    reasons
}

fn success(agent_id: Uuid, reasons: Vec<String>) -> AgentOperationResult {
    AgentOperationResult {
        success: true,
        agent_id,
        reasons,
    }
}

fn failure(reasons: Vec<String>) -> AgentOperationResult {
    AgentOperationResult {
        success: false,
        agent_id: Uuid::nil(),
        reasons,
    }
}

fn fail_one(reason: impl Into<String>) -> AgentOperationResult {
    failure(vec![reason.into()])
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

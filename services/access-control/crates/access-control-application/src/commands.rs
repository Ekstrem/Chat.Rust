use std::sync::Arc;

use access_control_domain::{AgentAccessAnemicModel, AgentAccessResult, Throttle, TopicKind};
use access_control_domain_services::AggregateProvider;
use access_control_internal_contracts::{agent_access_id, deterministic_id};
use dtf_seedworks::{
    AnemicModelRepository, CommandToAggregate, DomainOperationResult, RepositoryError,
};
use serde::Serialize;
use uuid::Uuid;

use crate::{AccessControlQueries, VerdictInput};

#[derive(Debug, Clone)]
pub struct AccessGrantCommand {
    pub correlation_token: Uuid,
    pub subject_product: String,
    pub subject_role: String,
    pub target: String,
    pub expires_at: i64,
    pub throttle: Option<Throttle>,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct AccessRevokeCommand {
    pub correlation_token: Uuid,
    pub subject_product: String,
    pub subject_role: String,
    pub target: String,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub struct DelegateTopicCommand {
    pub correlation_token: Uuid,
    pub delegate: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
    pub subject_name: String,
    pub version: i64,
}

pub type RevokeDelegationCommand = DelegateTopicCommand;

#[derive(Debug, Clone)]
pub struct SetManagersCommand {
    pub correlation_token: Uuid,
    pub subject_product: String,
    pub subject_role: String,
    pub managers: Vec<String>,
    pub subject_name: String,
    pub version: i64,
}

#[derive(Debug, Clone)]
pub enum AccessCommand {
    GrantWrite(AccessGrantCommand),
    GrantRead(AccessGrantCommand),
    RevokeWrite(AccessRevokeCommand),
    RevokeRead(AccessRevokeCommand),
    DelegateTopic(DelegateTopicCommand),
    RevokeDelegation(RevokeDelegationCommand),
    SetManagers(SetManagersCommand),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessOperationResult {
    pub success: bool,
    pub access_id: Uuid,
    pub reasons: Vec<String>,
}

impl AccessOperationResult {
    pub fn ok(access_id: Uuid, reasons: Vec<String>) -> Self {
        Self {
            success: true,
            access_id,
            reasons,
        }
    }

    pub fn fail(reasons: Vec<String>) -> Self {
        Self {
            success: false,
            access_id: Uuid::nil(),
            reasons,
        }
    }

    pub fn fail_one(reason: impl Into<String>) -> Self {
        Self::fail(vec![reason.into()])
    }
}

#[derive(Clone)]
pub struct AccessControlCommands {
    provider: Arc<AggregateProvider>,
    repository: Arc<
        dyn AnemicModelRepository<access_control_domain::AccessControl, AgentAccessAnemicModel>,
    >,
    queries: AccessControlQueries,
}

impl AccessControlCommands {
    pub fn new(
        provider: Arc<AggregateProvider>,
        repository: Arc<
            dyn AnemicModelRepository<access_control_domain::AccessControl, AgentAccessAnemicModel>,
        >,
        queries: AccessControlQueries,
    ) -> Self {
        Self {
            provider,
            repository,
            queries,
        }
    }

    pub async fn execute(
        &self,
        command: AccessCommand,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let token = correlation_token(&command);
        if let Some(existing) = self.repository.get_by_correlation_token(token).await? {
            return Ok(AccessOperationResult::ok(existing.id, Vec::new()));
        }
        match command {
            AccessCommand::GrantWrite(request) => self.grant(request, true).await,
            AccessCommand::GrantRead(request) => self.grant(request, false).await,
            AccessCommand::RevokeWrite(request) => self.revoke(request, true).await,
            AccessCommand::RevokeRead(request) => self.revoke(request, false).await,
            AccessCommand::DelegateTopic(request) => self.delegate(request).await,
            AccessCommand::RevokeDelegation(request) => self.revoke_delegation(request).await,
            AccessCommand::SetManagers(request) => self.set_managers(request).await,
        }
    }

    async fn grant(
        &self,
        request: AccessGrantCommand,
        write: bool,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let id = agent_access_id(&request.subject_product, &request.subject_role);
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            if write {
                "GrantWriteAccess"
            } else {
                "GrantReadAccess"
            },
            &request.subject_name,
            &request,
        );
        let result = if write {
            aggregate.grant_write(
                &command,
                &request.subject_product,
                &request.subject_role,
                &request.target,
                request.expires_at,
                request.throttle,
            )
        } else {
            aggregate.grant_read(
                &command,
                &request.subject_product,
                &request.subject_role,
                &request.target,
                request.expires_at,
                request.throttle,
            )
        };
        self.complete(id, request.correlation_token, result, warning, completion)
            .await
    }

    async fn revoke(
        &self,
        request: AccessRevokeCommand,
        write: bool,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let id = agent_access_id(&request.subject_product, &request.subject_role);
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            if write {
                "RevokeWriteAccess"
            } else {
                "RevokeReadAccess"
            },
            &request.subject_name,
            &request,
        );
        let result = if write {
            aggregate.revoke_write(
                &command,
                &request.subject_product,
                &request.subject_role,
                &request.target,
            )
        } else {
            aggregate.revoke_read(
                &command,
                &request.subject_product,
                &request.subject_role,
                &request.target,
            )
        };
        self.complete(id, request.correlation_token, result, warning, completion)
            .await
    }

    async fn delegate(
        &self,
        request: DelegateTopicCommand,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let Some((product, role)) = parse_agent(&request.subject_name) else {
            return Ok(AccessOperationResult::fail_one(
                "AC2: SubjectName делегатора должен иметь формат @роль@product",
            ));
        };
        let delegator = self
            .queries
            .repository()
            .by_subject(&product, &role)
            .await?;
        let verdict = crate::evaluate_verdict(
            delegator.as_ref(),
            VerdictInput {
                write: true,
                product: &product,
                role: &role,
                target: &request.topic_product,
                topic_kind: None,
                topic_id: None,
                topic_product: None,
                current_hour_count: 0,
                current_window_count: 0,
                now: if request.version > 0 {
                    request.version
                } else {
                    unix_ms()
                },
            },
        );
        if !verdict.allowed {
            return Ok(AccessOperationResult::fail_one(format!(
                "AC2: у делегатора нет покрывающего права на тему ({})",
                verdict.reason
            )));
        }
        let id = parse_agent(&request.delegate)
            .map(|(product, role)| agent_access_id(&product, &role))
            .unwrap_or_else(|| deterministic_id(&["agent_access", "invalid", &request.delegate]));
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "DelegateTopic",
            &request.subject_name,
            &request,
        );
        let result = aggregate.delegate_topic(
            &command,
            &request.delegate,
            request.topic_kind,
            &request.topic_id,
            &request.topic_product,
            request.expires_at,
        );
        self.complete(id, request.correlation_token, result, warning, completion)
            .await
    }

    async fn revoke_delegation(
        &self,
        request: RevokeDelegationCommand,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let id = parse_agent(&request.delegate)
            .map(|(product, role)| agent_access_id(&product, &role))
            .unwrap_or_else(|| deterministic_id(&["agent_access", "invalid", &request.delegate]));
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "RevokeDelegation",
            &request.subject_name,
            &request,
        );
        let result = aggregate.revoke_delegation(
            &command,
            &request.delegate,
            request.topic_kind,
            &request.topic_id,
            &request.topic_product,
        );
        self.complete(id, request.correlation_token, result, warning, completion)
            .await
    }

    async fn set_managers(
        &self,
        request: SetManagersCommand,
    ) -> Result<AccessOperationResult, RepositoryError> {
        let id = agent_access_id(&request.subject_product, &request.subject_role);
        let (aggregate, completion) = self.provider.get_aggregate_with_completion(id).await?;
        let (command, warning) = resolve_command(
            aggregate.model().version,
            "SetManagers",
            &request.subject_name,
            &request,
        );
        let result = aggregate.set_managers(
            &command,
            &request.subject_product,
            &request.subject_role,
            &request.managers,
        );
        self.complete(id, request.correlation_token, result, warning, completion)
            .await
    }

    async fn complete(
        &self,
        id: Uuid,
        correlation_token: Uuid,
        result: AgentAccessResult,
        version_warning: Option<String>,
        completion: access_control_domain_services::AggregateCompletion,
    ) -> Result<AccessOperationResult, RepositoryError> {
        if let Err(error) = completion.wait().await {
            if let Some(existing) = self
                .repository
                .get_by_correlation_token(correlation_token)
                .await?
            {
                return Ok(AccessOperationResult::ok(existing.id, Vec::new()));
            }
            return Err(RepositoryError::Failure(error.to_string()));
        }
        let mut reasons = result.reasons().to_vec();
        if let Some(warning) = version_warning {
            reasons.push(warning);
        }
        Ok(match result.result() {
            DomainOperationResult::Success | DomainOperationResult::WithWarnings => {
                AccessOperationResult::ok(id, reasons)
            }
            DomainOperationResult::Exception => AccessOperationResult::fail(reasons),
        })
    }
}

fn correlation_token(command: &AccessCommand) -> Uuid {
    match command {
        AccessCommand::GrantWrite(request) | AccessCommand::GrantRead(request) => {
            request.correlation_token
        }
        AccessCommand::RevokeWrite(request) | AccessCommand::RevokeRead(request) => {
            request.correlation_token
        }
        AccessCommand::DelegateTopic(request) | AccessCommand::RevokeDelegation(request) => {
            request.correlation_token
        }
        AccessCommand::SetManagers(request) => request.correlation_token,
    }
}

trait CommandMetadata {
    fn token(&self) -> Uuid;
    fn version(&self) -> i64;
}

macro_rules! metadata {
    ($type:ty) => {
        impl CommandMetadata for $type {
            fn token(&self) -> Uuid {
                self.correlation_token
            }
            fn version(&self) -> i64 {
                self.version
            }
        }
    };
}

metadata!(AccessGrantCommand);
metadata!(AccessRevokeCommand);
metadata!(DelegateTopicCommand);
metadata!(SetManagersCommand);

fn resolve_command<T: CommandMetadata>(
    previous: i64,
    name: &str,
    actor: &str,
    request: &T,
) -> (CommandToAggregate, Option<String>) {
    let requested = if request.version() > 0 {
        request.version()
    } else {
        unix_ms()
    };
    let adjusted = requested.max(previous + 1);
    let warning = (adjusted != requested).then(|| {
        format!(
            "version: входная метка {requested} не монотонна; использована {adjusted} (previous+1)"
        )
    });
    (
        CommandToAggregate::commit(request.token(), name, actor, adjusted),
        warning,
    )
}

fn parse_agent(value: &str) -> Option<(String, String)> {
    let (role, product) = value.strip_prefix('@')?.split_once('@')?;
    if product.contains('@') || product.is_empty() || role.is_empty() {
        return None;
    }
    Some((product.to_owned(), format!("@{role}")))
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

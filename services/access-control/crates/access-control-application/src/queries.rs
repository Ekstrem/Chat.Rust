use std::sync::Arc;

use access_control_internal_contracts::{
    AccessTargetView, AgentAccessReadModel, DelegationView, RightsView, ThrottleView, VerdictView,
};
use async_trait::async_trait;
use dtf_seedworks::RepositoryError;

use crate::{evaluate_verdict, AccessControlCommands, VerdictInput};

#[async_trait]
pub trait AccessQueryRepository: Send + Sync {
    async fn by_subject(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<AgentAccessReadModel>, RepositoryError>;
    async fn list(&self) -> Result<Vec<AgentAccessReadModel>, RepositoryError>;
}

#[derive(Clone)]
pub struct AccessControlQueries {
    repository: Arc<dyn AccessQueryRepository>,
}

impl AccessControlQueries {
    pub fn new(repository: Arc<dyn AccessQueryRepository>) -> Self {
        Self { repository }
    }

    pub fn repository(&self) -> &Arc<dyn AccessQueryRepository> {
        &self.repository
    }

    pub async fn rights(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<RightsView>, RepositoryError> {
        let now = unix_ms();
        Ok(self
            .repository
            .by_subject(product, role)
            .await?
            .map(|row| RightsView {
                product: row.product,
                role: row.role,
                write_targets: row
                    .write_targets
                    .into_iter()
                    .filter(|target| target.revoked_at.is_none() && target.expires_at > now)
                    .map(map_target)
                    .collect(),
                read_targets: row
                    .read_targets
                    .into_iter()
                    .filter(|target| target.revoked_at.is_none() && target.expires_at > now)
                    .map(map_target)
                    .collect(),
                managers: row.managers,
            }))
    }

    pub async fn delegations(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Vec<DelegationView>, RepositoryError> {
        let subject = format!("{role}@{product}");
        let now = unix_ms();
        let mut rows = self.repository.list().await?;
        let mut result = Vec::new();
        for row in rows.drain(..) {
            let is_delegate = row.product == product && row.role.eq_ignore_ascii_case(role);
            for delegation in row.delegations {
                if is_delegate || same_agent(&delegation.delegator, &subject) {
                    result.push(DelegationView {
                        delegator: delegation.delegator,
                        delegate: format!("{}@{}", row.role, row.product),
                        topic_kind: delegation.topic_kind,
                        topic_id: delegation.topic_id,
                        topic_product: delegation.topic_product,
                        expires_at: delegation.expires_at,
                        revoked_at: delegation.revoked_at,
                        expired: delegation.expires_at <= now,
                    });
                }
            }
        }
        result.sort_by_key(|item| std::cmp::Reverse(item.expires_at));
        Ok(result)
    }

    pub async fn can_write(&self, input: VerdictInput<'_>) -> Result<VerdictView, RepositoryError> {
        self.verdict(true, input).await
    }

    pub async fn can_read(&self, input: VerdictInput<'_>) -> Result<VerdictView, RepositoryError> {
        self.verdict(false, input).await
    }

    async fn verdict(
        &self,
        write: bool,
        input: VerdictInput<'_>,
    ) -> Result<VerdictView, RepositoryError> {
        let access = self
            .repository
            .by_subject(input.product, input.role)
            .await?;
        let server_now = unix_ms();
        let input = VerdictInput {
            write,
            now: server_now.max(input.now),
            ..input
        };
        let verdict = evaluate_verdict(access.as_ref(), input);
        if input.now > server_now && verdict.allowed {
            // A future time can skip a throttled grant in favor of a longer-lived
            // product grant or delegation. Preserve a current deny on the same MV.
            let current = evaluate_verdict(
                access.as_ref(),
                VerdictInput {
                    now: server_now,
                    ..input
                },
            );
            if !current.allowed {
                return Ok(current);
            }
        }
        Ok(verdict)
    }
}

#[derive(Clone)]
pub struct AccessControlServices {
    pub commands: AccessControlCommands,
    pub queries: AccessControlQueries,
}

impl AccessControlServices {
    pub fn new(
        provider: Arc<access_control_domain_services::AggregateProvider>,
        repository: Arc<
            dyn dtf_seedworks::AnemicModelRepository<
                access_control_domain::AccessControl,
                access_control_domain::AgentAccessAnemicModel,
            >,
        >,
        read: Arc<dyn AccessQueryRepository>,
    ) -> Self {
        let queries = AccessControlQueries::new(read);
        let commands = AccessControlCommands::new(provider, repository, queries.clone());
        Self { commands, queries }
    }
}

fn map_target(
    target: access_control_internal_contracts::AccessTargetReadModel,
) -> AccessTargetView {
    AccessTargetView {
        target: target.target,
        granted_at: target.granted_at,
        expires_at: target.expires_at,
        throttle: target.throttle.map(|value| ThrottleView {
            max_per_hour: value.max_per_hour,
            max_per_window: value.max_per_window,
            window_ms: value.window_ms,
            escalation_role: value.escalation_role,
        }),
    }
}

fn same_agent(left: &str, right: &str) -> bool {
    match (left.rsplit_once('@'), right.rsplit_once('@')) {
        (Some((left_role, left_product)), Some((right_role, right_product))) => {
            left_role.eq_ignore_ascii_case(right_role)
                && left_product.eq_ignore_ascii_case(right_product)
        }
        _ => left.eq_ignore_ascii_case(right),
    }
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

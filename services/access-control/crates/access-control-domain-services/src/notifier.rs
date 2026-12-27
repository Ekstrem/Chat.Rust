use std::sync::Arc;

use access_control_domain::{
    AccessControl, AgentAccessAggregate, AgentAccessAnemicModel, AgentAccessResult, Throttle,
    TopicKind,
};
use dtf_seedworks::{
    Aggregate as AggregateContract, AnemicModel, CommandToAggregate, ValueObjectMap,
};
use uuid::Uuid;

use crate::AggregateObserver;

/// Decorating proxy: delegates every business operation, then notifies observers.
pub struct Notifier {
    aggregate: Arc<dyn AgentAccessAggregate>,
    observers: Vec<Arc<dyn AggregateObserver<AccessControl, AgentAccessAnemicModel>>>,
}

impl Notifier {
    pub fn create(
        aggregate: Arc<dyn AgentAccessAggregate>,
        observers: Vec<Arc<dyn AggregateObserver<AccessControl, AgentAccessAnemicModel>>>,
    ) -> Self {
        Self {
            aggregate,
            observers,
        }
    }

    fn notify(&self, result: AgentAccessResult) -> AgentAccessResult {
        for observer in &self.observers {
            observer.on_next(&result);
        }
        result
    }
}

impl AnemicModel<AccessControl> for Notifier {
    fn id(&self) -> Uuid {
        self.aggregate.id()
    }

    fn version(&self) -> i64 {
        self.aggregate.version()
    }

    fn correlation_token(&self) -> Uuid {
        self.aggregate.correlation_token()
    }

    fn command_name(&self) -> &str {
        self.aggregate.command_name()
    }

    fn subject_name(&self) -> &str {
        self.aggregate.subject_name()
    }

    fn value_objects(&self) -> ValueObjectMap {
        self.aggregate.value_objects()
    }
}

impl AggregateContract<AccessControl> for Notifier {}

impl AgentAccessAggregate for Notifier {
    fn model(&self) -> &AgentAccessAnemicModel {
        self.aggregate.model()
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
        self.notify(self.aggregate.grant_write(
            command,
            subject_product,
            subject_role,
            target,
            expires_at,
            throttle,
        ))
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
        self.notify(self.aggregate.grant_read(
            command,
            subject_product,
            subject_role,
            target,
            expires_at,
            throttle,
        ))
    }

    fn revoke_write(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult {
        self.notify(
            self.aggregate
                .revoke_write(command, subject_product, subject_role, target),
        )
    }

    fn revoke_read(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        target: &str,
    ) -> AgentAccessResult {
        self.notify(
            self.aggregate
                .revoke_read(command, subject_product, subject_role, target),
        )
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
        self.notify(self.aggregate.delegate_topic(
            command,
            delegate,
            topic_kind,
            topic_id,
            topic_product,
            expires_at,
        ))
    }

    fn revoke_delegation(
        &self,
        command: &CommandToAggregate,
        delegate: &str,
        topic_kind: TopicKind,
        topic_id: &str,
        topic_product: &str,
    ) -> AgentAccessResult {
        self.notify(self.aggregate.revoke_delegation(
            command,
            delegate,
            topic_kind,
            topic_id,
            topic_product,
        ))
    }

    fn set_managers(
        &self,
        command: &CommandToAggregate,
        subject_product: &str,
        subject_role: &str,
        managers: &[String],
    ) -> AgentAccessResult {
        self.notify(
            self.aggregate
                .set_managers(command, subject_product, subject_role, managers),
        )
    }
}

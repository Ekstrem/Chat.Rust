use std::sync::Arc;

use agents_domain::{AgentAggregate, AgentAnemicModel, AgentResult, Agents};
use dtf_seedworks::{
    Aggregate as AggregateContract, AnemicModel, CommandToAggregate, ValueObjectMap,
};
use uuid::Uuid;

use crate::AggregateObserver;

/// Decorating proxy: delegates every business operation, then notifies observers.
pub struct Notifier {
    aggregate: Arc<dyn AgentAggregate>,
    observers: Vec<Arc<dyn AggregateObserver<Agents, AgentAnemicModel>>>,
}

impl Notifier {
    pub fn create(
        aggregate: Arc<dyn AgentAggregate>,
        observers: Vec<Arc<dyn AggregateObserver<Agents, AgentAnemicModel>>>,
    ) -> Self {
        Self {
            aggregate,
            observers,
        }
    }

    fn notify(&self, result: AgentResult) -> AgentResult {
        for observer in &self.observers {
            observer.on_next(&result);
        }
        result
    }
}

impl AnemicModel<Agents> for Notifier {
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

impl AggregateContract<Agents> for Notifier {}

impl AgentAggregate for Notifier {
    fn model(&self) -> &AgentAnemicModel {
        self.aggregate.model()
    }

    fn register_session(
        &self,
        command: &CommandToAggregate,
        product: &str,
        role: &str,
        session_id: &str,
    ) -> AgentResult {
        self.notify(
            self.aggregate
                .register_session(command, product, role, session_id),
        )
    }

    fn deregister_session(&self, command: &CommandToAggregate) -> AgentResult {
        self.notify(self.aggregate.deregister_session(command))
    }

    fn remove_agent(&self, command: &CommandToAggregate) -> AgentResult {
        self.notify(self.aggregate.remove_agent(command))
    }
}

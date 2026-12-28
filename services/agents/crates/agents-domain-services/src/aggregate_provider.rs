use std::sync::Arc;

use agents_domain::{AgentAggregate, AgentAnemicModel, Agents, AgentsContractMode, Aggregate};
use dtf_seedworks::{AnemicModelRepository, EventBus, RepositoryError};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{AggregateObserver, BusAdapter, DomainServicesError, Notifier};

/// Resolves when durable publication finishes, not when read projections finish.
pub struct AggregateCompletion {
    receiver: oneshot::Receiver<Result<(), DomainServicesError>>,
}

impl AggregateCompletion {
    pub async fn wait(self) -> Result<(), DomainServicesError> {
        self.receiver
            .await
            .map_err(|error| DomainServicesError::Runtime(error.to_string()))?
    }
}

/// Loads Agents and decorates them with durable EventBus publication.
pub struct AggregateProvider {
    repository: Arc<dyn AnemicModelRepository<Agents, AgentAnemicModel>>,
    event_bus: Arc<dyn EventBus<Agents>>,
    mode: AgentsContractMode,
}

impl AggregateProvider {
    pub fn new(
        repository: Arc<dyn AnemicModelRepository<Agents, AgentAnemicModel>>,
        event_bus: Arc<dyn EventBus<Agents>>,
        mode: AgentsContractMode,
    ) -> Self {
        Self {
            repository,
            event_bus,
            mode,
        }
    }

    pub async fn get_aggregate_with_completion(
        &self,
        id: Uuid,
    ) -> Result<(Arc<dyn AgentAggregate>, AggregateCompletion), RepositoryError> {
        let models = self.repository.get_by_id(id).await?;
        let model = models
            .last()
            .cloned()
            .unwrap_or_else(|| AgentAnemicModel::default_empty(id));
        Ok(self.decorate(model))
    }

    pub async fn get_aggregate_at_version_with_completion(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<(Arc<dyn AgentAggregate>, AggregateCompletion), RepositoryError> {
        let model = self
            .repository
            .get_by_id_and_version(id, version)
            .await?
            .unwrap_or_else(|| AgentAnemicModel::default_empty(id));
        Ok(self.decorate(model))
    }

    fn decorate(&self, model: AgentAnemicModel) -> (Arc<dyn AgentAggregate>, AggregateCompletion) {
        let (sender, receiver) = oneshot::channel();
        let adapter: Arc<dyn AggregateObserver<Agents, AgentAnemicModel>> =
            Arc::new(BusAdapter::new(self.event_bus.clone(), sender));
        let aggregate: Arc<dyn AgentAggregate> =
            Arc::new(Aggregate::create_instance_with_mode(model, self.mode));
        let notifier = Notifier::create(aggregate, vec![adapter]);
        (Arc::new(notifier), AggregateCompletion { receiver })
    }
}

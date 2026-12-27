use std::sync::Arc;

use access_control_domain::{
    AccessControl, AgentAccessAggregate, AgentAccessAnemicModel, Aggregate,
};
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

/// Loads AgentAccess and decorates it with durable EventBus publication.
pub struct AggregateProvider {
    repository: Arc<dyn AnemicModelRepository<AccessControl, AgentAccessAnemicModel>>,
    event_bus: Arc<dyn EventBus<AccessControl>>,
}

impl AggregateProvider {
    pub fn new(
        repository: Arc<dyn AnemicModelRepository<AccessControl, AgentAccessAnemicModel>>,
        event_bus: Arc<dyn EventBus<AccessControl>>,
    ) -> Self {
        Self {
            repository,
            event_bus,
        }
    }

    pub async fn get_aggregate_with_completion(
        &self,
        id: Uuid,
    ) -> Result<(Arc<dyn AgentAccessAggregate>, AggregateCompletion), RepositoryError> {
        let models = self.repository.get_by_id(id).await?;
        let model = models
            .last()
            .cloned()
            .unwrap_or_else(|| AgentAccessAnemicModel::default_empty(id));
        Ok(self.decorate(model))
    }

    pub async fn get_aggregate_at_version_with_completion(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<(Arc<dyn AgentAccessAggregate>, AggregateCompletion), RepositoryError> {
        let model = self
            .repository
            .get_by_id_and_version(id, version)
            .await?
            .unwrap_or_else(|| AgentAccessAnemicModel::default_empty(id));
        Ok(self.decorate(model))
    }

    fn decorate(
        &self,
        model: AgentAccessAnemicModel,
    ) -> (Arc<dyn AgentAccessAggregate>, AggregateCompletion) {
        let (sender, receiver) = oneshot::channel();
        let adapter: Arc<dyn AggregateObserver<AccessControl, AgentAccessAnemicModel>> =
            Arc::new(BusAdapter::new(self.event_bus.clone(), sender));
        let aggregate: Arc<dyn AgentAccessAggregate> = Arc::new(Aggregate::create_instance(model));
        let notifier = Notifier::create(aggregate, vec![adapter]);
        (Arc::new(notifier), AggregateCompletion { receiver })
    }
}

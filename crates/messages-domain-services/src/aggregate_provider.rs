use std::sync::Arc;

use dtf_seedworks::{AnemicModelRepository, EventBus, RepositoryError};
use messages_domain::{Aggregate, Chat, ChatAggregate, ChatAnemicModel, ChatContractMode};
use tokio::sync::oneshot;
use uuid::Uuid;

use crate::{AggregateObserver, BusAdapter, DomainServicesError, Notifier};

/// Resolves when the event is durable-published, not when read projections finish.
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

pub struct AggregateProvider {
    repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>>,
    event_bus: Arc<dyn EventBus<Chat>>,
    contract_mode: Result<ChatContractMode, String>,
}

impl AggregateProvider {
    pub fn new(
        repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>>,
        event_bus: Arc<dyn EventBus<Chat>>,
    ) -> Self {
        Self {
            repository,
            event_bus,
            contract_mode: ChatContractMode::from_env(),
        }
    }

    pub fn with_contract_mode(
        repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>>,
        event_bus: Arc<dyn EventBus<Chat>>,
        contract_mode: ChatContractMode,
    ) -> Self {
        Self {
            repository,
            event_bus,
            contract_mode: Ok(contract_mode),
        }
    }

    fn contract_mode(&self) -> Result<ChatContractMode, RepositoryError> {
        self.contract_mode.clone().map_err(RepositoryError::Failure)
    }

    pub async fn get_aggregate_with_completion(
        &self,
        id: Uuid,
    ) -> Result<(Arc<dyn ChatAggregate>, AggregateCompletion), RepositoryError> {
        let contract_mode = self.contract_mode()?;
        let models = self.repository.get_by_id(id).await?;
        let model = models
            .last()
            .cloned()
            .unwrap_or_else(|| ChatAnemicModel::default_empty(id));
        Ok(self.decorate(model, contract_mode))
    }

    pub async fn get_aggregate_at_version_with_completion(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<(Arc<dyn ChatAggregate>, AggregateCompletion), RepositoryError> {
        let contract_mode = self.contract_mode()?;
        let model = self
            .repository
            .get_by_id_and_version(id, version)
            .await?
            .unwrap_or_else(|| ChatAnemicModel::default_empty(id));
        Ok(self.decorate(model, contract_mode))
    }

    fn decorate(
        &self,
        model: ChatAnemicModel,
        contract_mode: ChatContractMode,
    ) -> (Arc<dyn ChatAggregate>, AggregateCompletion) {
        let (sender, receiver) = oneshot::channel();
        let adapter: Arc<dyn AggregateObserver<Chat, ChatAnemicModel>> =
            Arc::new(BusAdapter::new(self.event_bus.clone(), sender));
        let aggregate: Arc<dyn ChatAggregate> =
            Arc::new(Aggregate::create_instance_with_mode(model, contract_mode));
        let notifier = Notifier::create(aggregate, vec![adapter]);
        (Arc::new(notifier), AggregateCompletion { receiver })
    }
}

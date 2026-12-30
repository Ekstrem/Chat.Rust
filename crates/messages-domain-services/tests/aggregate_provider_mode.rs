use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use async_trait::async_trait;
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{AnemicModelRepository, RepositoryError};
use messages_domain::{Chat, ChatAnemicModel, DomainOperationResult};
use messages_domain_services::AggregateProvider;
use uuid::Uuid;

static ENVIRONMENT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Default)]
struct EmptyRepository {
    reads: AtomicUsize,
}

#[async_trait]
impl AnemicModelRepository<Chat, ChatAnemicModel> for EmptyRepository {
    async fn get_by_id(&self, _id: Uuid) -> Result<Vec<ChatAnemicModel>, RepositoryError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(Vec::new())
    }

    async fn get_by_id_and_version(
        &self,
        _id: Uuid,
        _version: i64,
    ) -> Result<Option<ChatAnemicModel>, RepositoryError> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }

    async fn get_by_correlation_token(
        &self,
        _correlation_token: Uuid,
    ) -> Result<Option<ChatAnemicModel>, RepositoryError> {
        Ok(None)
    }
}

fn build_provider(
    repository: Arc<EmptyRepository>,
) -> (AggregateProvider, Arc<InMemoryEventBus<Chat>>) {
    let bus = Arc::new(InMemoryEventBus::<Chat>::new());
    let provider = AggregateProvider::new(repository, bus.clone());
    (provider, bus)
}

#[tokio::test]
async fn provider_environment_selects_modes_and_fails_closed() {
    let _guard = ENVIRONMENT.lock().await;
    let id = Uuid::new_v4();

    std::env::remove_var("CHAT_CONTRACT_MODE");
    let repository = Arc::new(EmptyRepository::default());
    let (provider, _bus) = build_provider(repository);
    let (aggregate, _completion) = provider.get_aggregate_with_completion(id).await.unwrap();
    let result = aggregate.read_message(
        &dtf_seedworks::CommandToAggregate::commit(Uuid::new_v4(), "ReadMessage", "@BE", 100),
        "@DO",
    );
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert!(result.argument_exception().is_some());

    std::env::set_var("CHAT_CONTRACT_MODE", "split");
    let repository = Arc::new(EmptyRepository::default());
    let (provider, _bus) = build_provider(repository);
    let (aggregate, _completion) = provider.get_aggregate_with_completion(id).await.unwrap();
    let result = aggregate.read_message(
        &dtf_seedworks::CommandToAggregate::commit(Uuid::new_v4(), "ReadMessage", "@BE", 100),
        "@DO",
    );
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert!(result.argument_exception().is_some());

    std::env::set_var("CHAT_CONTRACT_MODE", "legacy");
    let repository = Arc::new(EmptyRepository::default());
    let (provider, _bus) = build_provider(repository);
    let (aggregate, _completion) = provider.get_aggregate_with_completion(id).await.unwrap();
    let result = aggregate.read_message(
        &dtf_seedworks::CommandToAggregate::commit(Uuid::new_v4(), "ReadMessage", "@BE", 100),
        "@DO",
    );
    assert_eq!(result.result(), DomainOperationResult::Exception);
    assert!(result.argument_exception().is_none());

    std::env::set_var("CHAT_CONTRACT_MODE", "invalid");
    let repository = Arc::new(EmptyRepository::default());
    let reads = repository.clone();
    let (provider, _bus) = build_provider(repository);
    std::env::remove_var("CHAT_CONTRACT_MODE");
    let error = provider
        .get_aggregate_with_completion(id)
        .await
        .map(|_| ())
        .expect_err("invalid mode must fail closed");
    assert!(error.to_string().contains("CHAT_CONTRACT_MODE"));
    let error = provider
        .get_aggregate_at_version_with_completion(id, 0)
        .await
        .map(|_| ())
        .expect_err("invalid mode must fail closed for versioned load too");
    assert!(error.to_string().contains("CHAT_CONTRACT_MODE"));
    assert_eq!(reads.reads.load(Ordering::SeqCst), 0);
}

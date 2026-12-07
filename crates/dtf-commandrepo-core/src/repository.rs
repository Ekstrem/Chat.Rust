use std::{marker::PhantomData, sync::Arc};

use async_trait::async_trait;
use dtf_seedworks::{AnemicModel, AnemicModelRepository, BoundedContext, RepositoryError};
use uuid::Uuid;

use crate::DomainEventEntry;

/// Storage port required by the generic full event-sourcing reader.
///
/// Implementations must scope every lookup to `BC`, return stream entries in
/// ascending resulting-version order, and make correlation-token lookup
/// deterministic for legacy data containing duplicates.
#[async_trait]
pub trait EventRecordStore<BC: BoundedContext>: Send + Sync {
    async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, RepositoryError>;

    async fn load_entries_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<DomainEventEntry>, RepositoryError>;

    async fn get_entry_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventEntry>, RepositoryError>;
}

/// Domain-specific fold from persisted records to aggregate states.
///
/// Implementations must return exactly one state per input record, in the same
/// order. Each state is the result of applying that record to the preceding
/// state. Input is ordered by resulting `Version`.
pub trait EventStreamRehydrator<BC, M>: Send + Sync
where
    BC: BoundedContext,
    M: AnemicModel<BC> + 'static,
{
    fn rehydrate(&self, events: &[DomainEventEntry]) -> Result<Vec<M>, RepositoryError>;
}

/// Storage-neutral Full Event Sourcing implementation of the SeedWorks reader.
pub struct EventSourcedAnemicModelRepository<BC, M, S>
where
    BC: BoundedContext,
    M: AnemicModel<BC> + 'static,
    S: EventRecordStore<BC>,
{
    store: S,
    rehydrator: Arc<dyn EventStreamRehydrator<BC, M>>,
    model: PhantomData<fn() -> M>,
    bounded_context: PhantomData<fn() -> BC>,
}

impl<BC, M, S> Clone for EventSourcedAnemicModelRepository<BC, M, S>
where
    BC: BoundedContext,
    M: AnemicModel<BC> + 'static,
    S: EventRecordStore<BC> + Clone,
{
    fn clone(&self) -> Self {
        Self {
            store: self.store.clone(),
            rehydrator: Arc::clone(&self.rehydrator),
            model: PhantomData,
            bounded_context: PhantomData,
        }
    }
}

impl<BC, M, S> EventSourcedAnemicModelRepository<BC, M, S>
where
    BC: BoundedContext,
    M: AnemicModel<BC> + 'static,
    S: EventRecordStore<BC>,
{
    pub fn new(store: S, rehydrator: Arc<dyn EventStreamRehydrator<BC, M>>) -> Self {
        Self {
            store,
            rehydrator,
            model: PhantomData,
            bounded_context: PhantomData,
        }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Replays a complete stream and returns every historical state.
    pub async fn replay(&self, id: Uuid) -> Result<Vec<M>, RepositoryError> {
        let entries = self.store.load_entries(id).await?;
        self.rehydrate(&entries)
    }

    /// Replays through `version` inclusively and returns every historical state.
    /// This is an upper-bound lookup, not an exact-version requirement.
    pub async fn replay_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<M>, RepositoryError> {
        let entries = self.store.load_entries_through_version(id, version).await?;
        self.rehydrate(&entries)
    }

    fn rehydrate(&self, entries: &[DomainEventEntry]) -> Result<Vec<M>, RepositoryError> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let models = self.rehydrator.rehydrate(entries)?;
        if models.len() != entries.len() {
            return Err(RepositoryError::Failure(format!(
                "rehydrator returned {} states for {} events",
                models.len(),
                entries.len()
            )));
        }
        Ok(models)
    }
}

#[async_trait]
impl<BC, M, S> AnemicModelRepository<BC, M> for EventSourcedAnemicModelRepository<BC, M, S>
where
    BC: BoundedContext,
    M: AnemicModel<BC> + 'static,
    S: EventRecordStore<BC>,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Vec<M>, RepositoryError> {
        self.replay(id).await
    }

    async fn get_by_id_and_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Option<M>, RepositoryError> {
        Ok(self.replay_through_version(id, version).await?.pop())
    }

    async fn get_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<M>, RepositoryError> {
        let Some(entry) = self
            .store
            .get_entry_by_correlation_token(correlation_token)
            .await?
        else {
            return Ok(None);
        };
        Ok(self
            .replay_through_version(entry.id, entry.version)
            .await?
            .pop())
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use dtf_seedworks::ValueObjectMap;

    use super::*;

    #[derive(Debug, BoundedContext)]
    #[bounded_context(name = "ReplayTest", version = 1)]
    enum TestContext {}

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct TestModel {
        id: Uuid,
        version: i64,
        correlation_token: Uuid,
    }

    impl AnemicModel<TestContext> for TestModel {
        fn id(&self) -> Uuid {
            self.id
        }

        fn version(&self) -> i64 {
            self.version
        }

        fn correlation_token(&self) -> Uuid {
            self.correlation_token
        }

        fn command_name(&self) -> &str {
            "Test"
        }

        fn subject_name(&self) -> &str {
            "@test"
        }

        fn value_objects(&self) -> ValueObjectMap {
            ValueObjectMap::new()
        }
    }

    struct TestRehydrator;

    impl EventStreamRehydrator<TestContext, TestModel> for TestRehydrator {
        fn rehydrate(
            &self,
            events: &[DomainEventEntry],
        ) -> Result<Vec<TestModel>, RepositoryError> {
            Ok(events
                .iter()
                .map(|entry| TestModel {
                    id: entry.id,
                    version: entry.version,
                    correlation_token: entry.correlation_token,
                })
                .collect())
        }
    }

    struct ShortRehydrator;

    impl EventStreamRehydrator<TestContext, TestModel> for ShortRehydrator {
        fn rehydrate(
            &self,
            _events: &[DomainEventEntry],
        ) -> Result<Vec<TestModel>, RepositoryError> {
            Ok(Vec::new())
        }
    }

    #[derive(Clone)]
    struct MemoryStore {
        entries: Vec<DomainEventEntry>,
    }

    #[async_trait]
    impl EventRecordStore<TestContext> for MemoryStore {
        async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, RepositoryError> {
            Ok(self
                .entries
                .iter()
                .filter(|entry| entry.id == id)
                .cloned()
                .collect())
        }

        async fn load_entries_through_version(
            &self,
            id: Uuid,
            version: i64,
        ) -> Result<Vec<DomainEventEntry>, RepositoryError> {
            Ok(self
                .entries
                .iter()
                .filter(|entry| entry.id == id && entry.version <= version)
                .cloned()
                .collect())
        }

        async fn get_entry_by_correlation_token(
            &self,
            correlation_token: Uuid,
        ) -> Result<Option<DomainEventEntry>, RepositoryError> {
            Ok(self
                .entries
                .iter()
                .find(|entry| entry.correlation_token == correlation_token)
                .cloned())
        }
    }

    fn entry(id: Uuid, version: i64, token: Uuid) -> DomainEventEntry {
        DomainEventEntry {
            id,
            version,
            correlation_token: token,
            bounded_context: "ReplayTest".to_owned(),
            command_name: "Test".to_owned(),
            subject_name: "@test".to_owned(),
            changed_value_objects_json: "[]".to_owned(),
            result: "Success".to_owned(),
            created_at: Utc::now(),
        }
    }

    fn fixture() -> (Uuid, Uuid, Uuid, MemoryStore) {
        let id = Uuid::new_v4();
        let first_token = Uuid::new_v4();
        let second_token = Uuid::new_v4();
        let store = MemoryStore {
            entries: vec![
                entry(id, 10, first_token),
                entry(id, 20, second_token),
                entry(Uuid::new_v4(), 15, Uuid::new_v4()),
            ],
        };
        (id, first_token, second_token, store)
    }

    #[tokio::test]
    async fn replay_returns_history_and_honours_inclusive_upper_bound() {
        let (id, _, _, store) = fixture();
        let repository = EventSourcedAnemicModelRepository::new(store, Arc::new(TestRehydrator));

        let all = repository.replay(id).await.unwrap();
        assert_eq!(
            all.iter().map(TestModel::version).collect::<Vec<_>>(),
            vec![10, 20]
        );
        assert_eq!(repository.get_by_id_and_version(id, 9).await.unwrap(), None);
        assert_eq!(
            repository.get_by_id_and_version(id, 15).await.unwrap(),
            Some(TestModel {
                id,
                version: 10,
                correlation_token: all[0].correlation_token,
            })
        );
        assert_eq!(
            repository.get_by_id_and_version(id, 100).await.unwrap(),
            Some(all[1].clone())
        );
        assert!(repository.replay(Uuid::new_v4()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn correlation_lookup_returns_the_state_produced_by_that_event() {
        let (id, first_token, second_token, store) = fixture();
        let repository = EventSourcedAnemicModelRepository::new(store, Arc::new(TestRehydrator));

        let first = repository
            .get_by_correlation_token(first_token)
            .await
            .unwrap()
            .unwrap();
        let second = repository
            .get_by_correlation_token(second_token)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((first.id, first.version), (id, 10));
        assert_eq!((second.id, second.version), (id, 20));
        assert_eq!(
            repository
                .get_by_correlation_token(Uuid::new_v4())
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn mismatched_rehydrator_output_is_an_explicit_failure() {
        let (id, _, _, store) = fixture();
        let repository = EventSourcedAnemicModelRepository::new(store, Arc::new(ShortRehydrator));

        assert!(matches!(
            repository.replay(id).await,
            Err(RepositoryError::Failure(message))
                if message == "rehydrator returned 0 states for 2 events"
        ));
    }
}

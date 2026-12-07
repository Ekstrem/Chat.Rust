use async_trait::async_trait;
use dtf_commandrepo_core::{DomainEventEntry, EventRecordStore, EventSourcedAnemicModelRepository};
use dtf_seedworks::{BoundedContext, RepositoryError};
use uuid::Uuid;

use crate::PostgresEventStore;

/// PostgreSQL-backed Full Event Sourcing reader using the storage-neutral core.
pub type PostgresAnemicModelRepository<BC, M> =
    EventSourcedAnemicModelRepository<BC, M, PostgresEventStore<BC>>;

#[async_trait]
impl<BC: BoundedContext> EventRecordStore<BC> for PostgresEventStore<BC> {
    async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        PostgresEventStore::load_entries(self, id).await
    }

    async fn load_entries_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        PostgresEventStore::load_entries_through_version(self, id, version).await
    }

    async fn get_entry_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventEntry>, RepositoryError> {
        PostgresEventStore::get_entry_by_correlation_token(self, correlation_token).await
    }
}

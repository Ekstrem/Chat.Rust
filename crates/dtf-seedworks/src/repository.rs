use async_trait::async_trait;
use thiserror::Error;
use uuid::Uuid;

use crate::{AnemicModel, BoundedContext, DomainEventData, ReadModel};

#[derive(Debug, Error)]
pub enum RepositoryError {
    #[error("repository failure: {0}")]
    Failure(String),
    #[error("aggregate {0} was not found")]
    NotFound(Uuid),
    #[error("concurrency conflict for aggregate {aggregate_id}: expected version {expected}, actual {actual}")]
    Concurrency {
        aggregate_id: Uuid,
        expected: i64,
        actual: i64,
    },
}

#[async_trait]
pub trait AnemicModelRepository<BC, M>: Send + Sync
where
    BC: BoundedContext,
    M: AnemicModel<BC>,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Vec<M>, RepositoryError>;
    async fn get_by_id_and_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Option<M>, RepositoryError>;
    async fn get_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<M>, RepositoryError>;
}

#[async_trait]
pub trait CommandRepository<BC: BoundedContext>: Send + Sync {
    async fn save_event(&self, event: &DomainEventData<BC>) -> Result<(), RepositoryError>;
    async fn load_events(&self, id: Uuid) -> Result<Vec<DomainEventData<BC>>, RepositoryError>;
}

#[async_trait]
pub trait ReadRepository<BC, RM>: Send + Sync
where
    BC: BoundedContext,
    RM: ReadModel<BC>,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError>;
}

#[async_trait]
pub trait ReadModelStore<BC, RM>: Send + Sync
where
    BC: BoundedContext,
    RM: ReadModel<BC>,
{
    async fn upsert(&self, model: &RM) -> Result<(), RepositoryError>;
    async fn delete(&self, id: Uuid) -> Result<(), RepositoryError>;
}

#[async_trait]
pub trait RebuildService: Send + Sync {
    async fn rebuild_all(&self) -> Result<u64, RepositoryError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest {
    pub offset: u64,
    pub limit: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagedResult<T> {
    pub items: Vec<T>,
    pub total: u64,
    pub offset: u64,
    pub limit: u64,
}

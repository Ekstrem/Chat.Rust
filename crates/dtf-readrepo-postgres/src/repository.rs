use std::sync::Arc;

use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, ReadModel, ReadModelStore, ReadRepository, RepositoryError};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{adapter::PostgresAdapter, PostgresReadModelMapper};

/// A seedworks read repository backed by an explicit PostgreSQL mapper.
pub struct PostgresReadRepository<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    adapter: PostgresAdapter<BC, RM>,
}

impl<BC, RM> PostgresReadRepository<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Creates a repository without opening a database connection.
    pub fn new<M>(pool: PgPool, mapper: M) -> Self
    where
        M: PostgresReadModelMapper<BC, RM>,
    {
        Self {
            adapter: PostgresAdapter::new(pool, mapper),
        }
    }

    /// Creates a repository from a shared, object-safe mapper.
    pub fn from_shared_mapper(
        pool: PgPool,
        mapper: Arc<dyn PostgresReadModelMapper<BC, RM>>,
    ) -> Self {
        Self {
            adapter: PostgresAdapter::from_shared_mapper(pool, mapper),
        }
    }

    /// Returns the configured pool, primarily for diagnostics and composition.
    pub fn pool(&self) -> &PgPool {
        self.adapter.pool()
    }
}

impl<BC, RM> Clone for PostgresReadRepository<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            adapter: self.adapter.clone(),
        }
    }
}

#[async_trait]
impl<BC, RM> ReadRepository<BC, RM> for PostgresReadRepository<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError> {
        self.adapter.load_by_id(id).await
    }
}

/// A seedworks read model store backed by an explicit PostgreSQL mapper.
pub struct PostgresReadModelStore<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    adapter: PostgresAdapter<BC, RM>,
}

impl<BC, RM> PostgresReadModelStore<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Creates a store without opening a database connection.
    pub fn new<M>(pool: PgPool, mapper: M) -> Self
    where
        M: PostgresReadModelMapper<BC, RM>,
    {
        Self {
            adapter: PostgresAdapter::new(pool, mapper),
        }
    }

    /// Creates a store from a shared, object-safe mapper.
    pub fn from_shared_mapper(
        pool: PgPool,
        mapper: Arc<dyn PostgresReadModelMapper<BC, RM>>,
    ) -> Self {
        Self {
            adapter: PostgresAdapter::from_shared_mapper(pool, mapper),
        }
    }

    /// Returns the configured pool, primarily for diagnostics and composition.
    pub fn pool(&self) -> &PgPool {
        self.adapter.pool()
    }
}

impl<BC, RM> Clone for PostgresReadModelStore<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            adapter: self.adapter.clone(),
        }
    }
}

#[async_trait]
impl<BC, RM> ReadModelStore<BC, RM> for PostgresReadModelStore<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn upsert(&self, model: &RM) -> Result<(), RepositoryError> {
        self.adapter.upsert(model).await
    }

    async fn delete(&self, id: Uuid) -> Result<(), RepositoryError> {
        self.adapter.delete(id).await
    }
}

/// A single PostgreSQL adapter implementing both seedworks read-side traits.
pub struct PostgresReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    adapter: PostgresAdapter<BC, RM>,
}

impl<BC, RM> PostgresReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Creates a unified repository without opening a database connection.
    pub fn new<M>(pool: PgPool, mapper: M) -> Self
    where
        M: PostgresReadModelMapper<BC, RM>,
    {
        Self {
            adapter: PostgresAdapter::new(pool, mapper),
        }
    }

    /// Creates a unified repository from a shared, object-safe mapper.
    pub fn from_shared_mapper(
        pool: PgPool,
        mapper: Arc<dyn PostgresReadModelMapper<BC, RM>>,
    ) -> Self {
        Self {
            adapter: PostgresAdapter::from_shared_mapper(pool, mapper),
        }
    }

    /// Returns the configured pool, primarily for diagnostics and composition.
    pub fn pool(&self) -> &PgPool {
        self.adapter.pool()
    }
}

impl<BC, RM> Clone for PostgresReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            adapter: self.adapter.clone(),
        }
    }
}

#[async_trait]
impl<BC, RM> ReadRepository<BC, RM> for PostgresReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError> {
        self.adapter.load_by_id(id).await
    }
}

#[async_trait]
impl<BC, RM> ReadModelStore<BC, RM> for PostgresReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn upsert(&self, model: &RM) -> Result<(), RepositoryError> {
        self.adapter.upsert(model).await
    }

    async fn delete(&self, id: Uuid) -> Result<(), RepositoryError> {
        self.adapter.delete(id).await
    }
}

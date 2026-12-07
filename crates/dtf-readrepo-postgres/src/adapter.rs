use std::sync::Arc;

use dtf_seedworks::{BoundedContext, ReadModel, RepositoryError};
use sqlx::PgPool;
use uuid::Uuid;

use crate::PostgresReadModelMapper;

pub(crate) struct PostgresAdapter<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    pool: PgPool,
    mapper: Arc<dyn PostgresReadModelMapper<BC, RM>>,
}

impl<BC, RM> PostgresAdapter<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    pub(crate) fn new<M>(pool: PgPool, mapper: M) -> Self
    where
        M: PostgresReadModelMapper<BC, RM>,
    {
        Self::from_shared_mapper(pool, Arc::new(mapper))
    }

    pub(crate) fn from_shared_mapper(
        pool: PgPool,
        mapper: Arc<dyn PostgresReadModelMapper<BC, RM>>,
    ) -> Self {
        Self { pool, mapper }
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub(crate) async fn load_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError> {
        self.mapper.load_by_id(&self.pool, id).await
    }

    pub(crate) async fn upsert(&self, model: &RM) -> Result<(), RepositoryError> {
        self.mapper.upsert(&self.pool, model).await
    }

    pub(crate) async fn delete(&self, id: Uuid) -> Result<(), RepositoryError> {
        self.mapper.delete(&self.pool, id).await
    }
}

impl<BC, RM> Clone for PostgresAdapter<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            pool: self.pool.clone(),
            mapper: Arc::clone(&self.mapper),
        }
    }
}

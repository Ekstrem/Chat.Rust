use std::sync::Arc;

use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, ReadModel, ReadModelStore, ReadRepository, RepositoryError};
use scylla::{client::session::Session, client::session_builder::SessionBuilder};
use uuid::Uuid;

use crate::{map_scylla_connection_error, ScyllaReadModelMapper, ScyllaReadStoreConfig};

/// A single ScyllaDB adapter implementing both seedworks read-side contracts.
///
/// The async constructors establish exactly one session. Clones share its
/// `Arc<Session>` and the object-safe mapper; individual operations do not open
/// new sessions. All CQL remains under the control of the supplied mapper.
pub struct ScyllaReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    config: ScyllaReadStoreConfig,
    session: Arc<Session>,
    mapper: Arc<dyn ScyllaReadModelMapper<BC, RM>>,
}

impl<BC, RM> ScyllaReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Validates the configuration, connects once, and creates a repository.
    ///
    /// The configured keyspace must already exist. Connection failures are
    /// explicit [`RepositoryError::Failure`] values with contact points
    /// redacted; there is no fallback to another server.
    pub async fn new<M>(config: ScyllaReadStoreConfig, mapper: M) -> Result<Self, RepositoryError>
    where
        M: ScyllaReadModelMapper<BC, RM>,
    {
        Self::from_shared_mapper(config, Arc::new(mapper)).await
    }

    /// Connects once using a shared, object-safe mapper.
    pub async fn from_shared_mapper(
        config: ScyllaReadStoreConfig,
        mapper: Arc<dyn ScyllaReadModelMapper<BC, RM>>,
    ) -> Result<Self, RepositoryError> {
        config.validate()?;

        let session = SessionBuilder::new()
            .known_nodes(&config.contact_points)
            .use_keyspace(config.keyspace.clone(), false)
            .build()
            .await
            .map_err(map_scylla_connection_error)?;

        Ok(Self {
            config,
            session: Arc::new(session),
            mapper,
        })
    }

    /// Returns the configuration; its `Debug` implementation redacts nodes.
    pub fn config(&self) -> &ScyllaReadStoreConfig {
        &self.config
    }

    /// Returns the shared session for composition and diagnostics.
    ///
    /// Callers must not change its keyspace while repository operations may be
    /// running. Cloned repositories return the same underlying `Session`.
    pub fn session(&self) -> &Session {
        &self.session
    }
}

impl<BC, RM> Clone for ScyllaReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            session: Arc::clone(&self.session),
            mapper: Arc::clone(&self.mapper),
        }
    }
}

#[async_trait]
impl<BC, RM> ReadRepository<BC, RM> for ScyllaReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError> {
        self.mapper.load_by_id(&self.session, id).await
    }
}

#[async_trait]
impl<BC, RM> ReadModelStore<BC, RM> for ScyllaReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn upsert(&self, model: &RM) -> Result<(), RepositoryError> {
        self.mapper.upsert(&self.session, model).await
    }

    async fn delete(&self, id: Uuid) -> Result<(), RepositoryError> {
        self.mapper.delete(&self.session, id).await
    }
}

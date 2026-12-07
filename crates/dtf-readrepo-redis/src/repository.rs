use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, ReadModel, ReadModelStore, ReadRepository, RepositoryError};
use redis::{aio::MultiplexedConnection, AsyncCommands, Client};
use uuid::Uuid;

use crate::{
    error::{decode_error, invalid_connection_url, serialization_error},
    map_redis_connection_error, map_redis_error, RedisReadModelCodec, RedisReadStoreConfig,
};

/// A single Redis adapter implementing both seedworks read-side contracts.
///
/// Clones share the same multiplexed connection and object-safe codec. The
/// constructor establishes one connection; individual operations clone its
/// cheap handle rather than opening new connections.
pub struct RedisReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    config: RedisReadStoreConfig,
    connection: MultiplexedConnection,
    codec: Arc<dyn RedisReadModelCodec<BC, RM>>,
}

impl<BC, RM> RedisReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Connects to Redis and creates a unified repository.
    ///
    /// URL parsing errors are redacted. Connection failures are returned as
    /// explicit [`RepositoryError::Failure`] values; this constructor never
    /// silently falls back to another server.
    pub async fn new<C>(config: RedisReadStoreConfig, codec: C) -> Result<Self, RepositoryError>
    where
        C: RedisReadModelCodec<BC, RM>,
    {
        Self::from_shared_codec(config, Arc::new(codec)).await
    }

    /// Connects to Redis using a shared, object-safe codec.
    pub async fn from_shared_codec(
        config: RedisReadStoreConfig,
        codec: Arc<dyn RedisReadModelCodec<BC, RM>>,
    ) -> Result<Self, RepositoryError> {
        if let Some(ttl) = config.default_ttl {
            ttl_milliseconds(ttl)?;
        }

        let client =
            Client::open(config.connection_url.as_str()).map_err(invalid_connection_url)?;
        let connection = client
            .get_multiplexed_async_connection()
            .await
            .map_err(|error| map_redis_connection_error("connect", error))?;

        Ok(Self {
            config,
            connection,
            codec,
        })
    }

    /// Returns the configuration. Its `Debug` implementation redacts the URL.
    pub fn config(&self) -> &RedisReadStoreConfig {
        &self.config
    }

    fn key(&self, id: Uuid) -> Result<String, RepositoryError> {
        compose_key(&self.config.key_prefix, &self.codec.key(id))
    }
}

impl<BC, RM> Clone for RedisReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            connection: self.connection.clone(),
            codec: Arc::clone(&self.codec),
        }
    }
}

#[async_trait]
impl<BC, RM> ReadRepository<BC, RM> for RedisReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn get_by_id(&self, id: Uuid) -> Result<Option<RM>, RepositoryError> {
        let key = self.key(id)?;
        let mut connection = self.connection.clone();
        let bytes: Option<Vec<u8>> = connection
            .get(&key)
            .await
            .map_err(|error| map_redis_error("GET", error))?;

        bytes
            .map(|bytes| {
                self.codec
                    .deserialize(&bytes)
                    .map_err(|error| decode_error(&key, error))
            })
            .transpose()
    }
}

#[async_trait]
impl<BC, RM> ReadModelStore<BC, RM> for RedisReadRepositoryUnified<BC, RM>
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    async fn upsert(&self, model: &RM) -> Result<(), RepositoryError> {
        let key = self.key(self.codec.id(model))?;
        let bytes = self.codec.serialize(model).map_err(serialization_error)?;
        let ttl = effective_ttl(self.codec.ttl(model), self.config.default_ttl);
        let command = set_command(&key, &bytes, ttl)?;
        let mut connection = self.connection.clone();

        command
            .query_async::<()>(&mut connection)
            .await
            .map_err(|error| map_redis_error("SET", error))
    }

    async fn delete(&self, id: Uuid) -> Result<(), RepositoryError> {
        let key = self.key(id)?;
        let mut connection = self.connection.clone();
        let _: u64 = connection
            .del(key)
            .await
            .map_err(|error| map_redis_error("DEL", error))?;
        Ok(())
    }
}

pub(crate) fn compose_key(prefix: &str, model_key: &str) -> Result<String, RepositoryError> {
    if model_key.is_empty() {
        return Err(RepositoryError::Failure(
            "Redis read model codec returned an empty key".to_owned(),
        ));
    }

    if prefix.is_empty() {
        Ok(model_key.to_owned())
    } else if prefix.ends_with(':') {
        Ok(format!("{prefix}{model_key}"))
    } else {
        Ok(format!("{prefix}:{model_key}"))
    }
}

pub(crate) fn effective_ttl(
    codec_ttl: Option<Duration>,
    default_ttl: Option<Duration>,
) -> Option<Duration> {
    codec_ttl.or(default_ttl)
}

pub(crate) fn set_command(
    key: &str,
    bytes: &[u8],
    ttl: Option<Duration>,
) -> Result<redis::Cmd, RepositoryError> {
    let mut command = redis::cmd("SET");
    command.arg(key).arg(bytes);

    if let Some(ttl) = ttl {
        command.arg("PX").arg(ttl_milliseconds(ttl)?);
    }

    Ok(command)
}

pub(crate) fn ttl_milliseconds(ttl: Duration) -> Result<u64, RepositoryError> {
    let milliseconds = ttl.as_millis();
    if milliseconds == 0 {
        return Err(RepositoryError::Failure(
            "Redis TTL must be at least one millisecond".to_owned(),
        ));
    }

    u64::try_from(milliseconds).map_err(|_| {
        RepositoryError::Failure(
            "Redis TTL exceeds the unsigned 64-bit millisecond limit for SET PX".to_owned(),
        )
    })
}

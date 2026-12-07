use std::time::Duration;

use dtf_seedworks::{BoundedContext, ReadModel, RepositoryError};
use uuid::Uuid;

/// Context-owned Redis keying and serialization for one read model.
///
/// This trait is object-safe and can be held as
/// `Arc<dyn RedisReadModelCodec<BC, RM>>`. The implementation owns the model
/// key (below the configured namespace) and the payload format; the repository
/// never derives either from type names or fields.
pub trait RedisReadModelCodec<BC, RM>: Send + Sync + 'static
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Extracts the model identifier used by [`ReadModelStore::upsert`](dtf_seedworks::ReadModelStore::upsert).
    ///
    /// Seedworks deliberately does not prescribe an `id` field or method on
    /// `ReadModel`, so the context codec must provide this mapping.
    fn id(&self, model: &RM) -> Uuid;

    /// Returns the context-specific, non-empty key for `id`, without the
    /// configured [`key_prefix`](crate::RedisReadStoreConfig::key_prefix).
    fn key(&self, id: Uuid) -> String;

    /// Serializes a read model into the exact bytes stored in Redis.
    fn serialize(&self, model: &RM) -> Result<Vec<u8>, RepositoryError>;

    /// Deserializes bytes returned by Redis into a read model.
    fn deserialize(&self, bytes: &[u8]) -> Result<RM, RepositoryError>;

    /// Returns a model-specific TTL, or `None` to use the configured default.
    ///
    /// A present TTL is applied atomically with `SET ... PX`. If both this
    /// method and the configured default return `None`, the value has no TTL.
    fn ttl(&self, _model: &RM) -> Option<Duration> {
        None
    }
}

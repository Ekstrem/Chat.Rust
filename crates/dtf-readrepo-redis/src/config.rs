use std::{fmt, time::Duration};

/// Connection and persistence defaults for a Redis read repository.
#[derive(Clone, PartialEq, Eq)]
pub struct RedisReadStoreConfig {
    /// Redis connection URL used to establish the multiplexed connection.
    pub connection_url: String,
    /// Namespace prepended to every context-owned codec key.
    ///
    /// A trailing `:` is respected. Otherwise `:` is inserted between this
    /// prefix and the codec key. An empty prefix leaves codec keys unchanged.
    pub key_prefix: String,
    /// TTL used when the codec does not provide one for a model.
    ///
    /// `None` persists values without an expiration. A present TTL must be at
    /// least one millisecond and fit into Redis' unsigned 64-bit PX argument.
    pub default_ttl: Option<Duration>,
}

impl fmt::Debug for RedisReadStoreConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RedisReadStoreConfig")
            .field("connection_url", &"[redacted]")
            .field("key_prefix", &self.key_prefix)
            .field("default_ttl", &self.default_ttl)
            .finish()
    }
}

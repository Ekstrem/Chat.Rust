# dtf-readrepo-redis

Reusable asynchronous Redis storage for `dtf-seedworks` read-side contracts.
The crate uses `redis` with `tokio-comp`, disables default features, and does
not enable a TLS backend.

There is deliberately **no generated key schema or serialization format**. A
bounded context implements the object-safe `RedisReadModelCodec<BC, RM>` and
owns key construction, bytes, decoding, and optional model-specific TTL.

## API

- `RedisReadStoreConfig { connection_url, key_prefix, default_ttl }` configures
  the connection, namespace, and fallback `Option<Duration>` TTL.
- `RedisReadModelCodec<BC, RM>` provides `id(model)`, `key(id)`,
  `serialize(model)`, `deserialize(bytes)`, and optional `ttl(model)`. The
  explicit `id` mapping is needed because seedworks `ReadModel` has no `id()`
  method while `ReadModelStore::upsert` receives only the model.
- `RedisReadRepositoryUnified<BC, RM>` implements both `ReadRepository` and
  `ReadModelStore`.
- `map_redis_error` and `map_redis_connection_error` preserve operation context
  in `RepositoryError::Failure`.

Create a repository with `RedisReadRepositoryUnified::new(config, codec).await`,
or use `from_shared_codec(config, Arc<dyn RedisReadModelCodec<BC, RM>>).await`.
Clones share the asynchronous multiplexed connection and codec.

`get_by_id` executes `GET`, `upsert` executes `SET`, and `delete` executes `DEL`.
A TTL produces one atomic `SET key value PX milliseconds`; without a TTL, plain
`SET` is used and Redis clears any previous TTL on that key. Codec TTL takes
precedence over `default_ttl`. Zero, sub-millisecond, and overflowing TTLs are
errors rather than silently altered values.

A codec key such as `messages:<uuid>` with prefix `chat` becomes
`chat:messages:<uuid>`. A prefix already ending in `:` is used verbatim; an
empty prefix disables namespacing. Empty codec keys are rejected.

The configuration's `Debug` output always redacts `connection_url`. URL parsing
errors also omit the URL, so credentials are not exposed through those errors.
The crate emits no logs.

## Codec example

```rust
use std::time::Duration;
use dtf_readrepo_redis::RedisReadModelCodec;
use dtf_seedworks::{ReadModel, RepositoryError};
use uuid::Uuid;

# struct Chat;
# impl dtf_seedworks::BoundedContext for Chat {
#     fn description() -> dtf_seedworks::BoundedContextDescription {
#         dtf_seedworks::BoundedContextDescription { context_name: "Chat", microservice_version: 1 }
#     }
# }
# #[derive(Clone, Debug, PartialEq)]
# struct Message { id: Uuid, text: String }
# impl ReadModel<Chat> for Message {}
struct MessageCodec;

impl RedisReadModelCodec<Chat, Message> for MessageCodec {
    fn id(&self, model: &Message) -> Uuid {
        model.id
    }

    fn key(&self, id: Uuid) -> String {
        format!("messages:{id}")
    }

    fn serialize(&self, model: &Message) -> Result<Vec<u8>, RepositoryError> {
        serde_json::to_vec(&(model.id, &model.text))
            .map_err(|error| RepositoryError::Failure(error.to_string()))
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<Message, RepositoryError> {
        let (id, text): (Uuid, String) = serde_json::from_slice(bytes)
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;
        Ok(Message { id, text })
    }

    fn ttl(&self, _model: &Message) -> Option<Duration> {
        Some(Duration::from_secs(300))
    }
}
```

`serde_json` is only an example: applications can choose any encoding. The
context also owns id extraction and key construction; `ReadModel` itself has no
`id` method.

## Tests

Unit tests need no Redis server:

```text
cargo test -p dtf-readrepo-redis --lib
```

`tests/redis.rs` is ignored by default and uses an **existing** Redis server.
Set `DTF_TEST_REDIS` and explicitly run it with:

```powershell
$env:DTF_TEST_REDIS = "redis://127.0.0.1:6379/"
cargo test -p dtf-readrepo-redis --test redis -- --ignored
```

When explicitly requested, a missing variable, unavailable server, or failed
command fails the test; there is no silent skip. The test uses a unique key and
covers absent reads, insert/update, `PTTL`, TTL removal, and deletion.

## Workspace registration

Until the workspace root registers this crate, add this member separately:

```toml
"crates/dtf-readrepo-redis",
```

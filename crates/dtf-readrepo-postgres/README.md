# dtf-readrepo-postgres

Reusable `sqlx` PostgreSQL adapters for `dtf-seedworks` read-side contracts.

The crate intentionally has **no generic SQL generator**. A bounded context
implements `PostgresReadModelMapper<BC, RM>` and owns table names, SQL, row
mapping, not-found behavior, and affected-row checks. Repository constructors
accept an existing `PgPool` and do not connect by themselves.

## API

- `PostgresReadModelMapper<BC, RM>`: object-safe `async_trait` mapper with
  `load_by_id`, `upsert`, and `delete` methods.
- `PostgresReadRepository<BC, RM>`: implements seedworks `ReadRepository`.
- `PostgresReadModelStore<BC, RM>`: implements seedworks `ReadModelStore`.
- `PostgresReadRepositoryUnified<BC, RM>`: implements both contracts.
- `map_sqlx_error(operation, error)`: preserves the operation and sqlx message
  in `RepositoryError::Failure`.

Each repository supports `new(pool, mapper)` and
`from_shared_mapper(pool, Arc<dyn PostgresReadModelMapper<BC, RM>>)`. `PgPool`
and mapper clones are cheap; clones share the same underlying state.

## Context-owned mapping example

```rust
use async_trait::async_trait;
use dtf_readrepo_postgres::{map_sqlx_error, PostgresReadModelMapper};
use dtf_seedworks::{ReadModel, RepositoryError};
use sqlx::PgPool;
use uuid::Uuid;

// `Chat` implements dtf_seedworks::BoundedContext and Message implements
// ReadModel<Chat>; their definitions belong to the context crate.
# struct Chat;
# impl dtf_seedworks::BoundedContext for Chat {
#     fn description() -> dtf_seedworks::BoundedContextDescription {
#         dtf_seedworks::BoundedContextDescription { context_name: "Chat", microservice_version: 1 }
#     }
# }
# struct Message { id: Uuid, text: String }
# impl ReadModel<Chat> for Message {}
struct MessageMapper;

#[async_trait]
impl PostgresReadModelMapper<Chat, Message> for MessageMapper {
    async fn load_by_id(&self, pool: &PgPool, id: Uuid)
        -> Result<Option<Message>, RepositoryError>
    {
        sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, text FROM chat_messages WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .map(|row| row.map(|(id, text)| Message { id, text }))
        .map_err(|error| map_sqlx_error("load chat message", error))
    }

    async fn upsert(&self, pool: &PgPool, model: &Message)
        -> Result<(), RepositoryError>
    {
        sqlx::query(
            "INSERT INTO chat_messages (id, text) VALUES ($1, $2) \
             ON CONFLICT (id) DO UPDATE SET text = EXCLUDED.text",
        )
        .bind(model.id)
        .bind(&model.text)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(|error| map_sqlx_error("upsert chat message", error))
    }

    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM chat_messages WHERE id = $1")
            .bind(id)
            .execute(pool)
            .await
            .map(|_| ())
            .map_err(|error| map_sqlx_error("delete chat message", error))
    }
}
```

Runtime `query`/`query_as` functions are used instead of compile-time macros,
so `DATABASE_URL` and offline sqlx metadata are unnecessary when building.
The crate selects `runtime-tokio` without a TLS backend to avoid imposing a
native C build dependency. An application that requires TLS can enable the
corresponding `sqlx` TLS feature in its own dependency graph.

## Tests

Unit tests use lazy pools and an in-memory fake mapper; they perform no database
I/O:

```text
cargo test -p dtf-readrepo-postgres --lib
```

`tests/postgres.rs` is an ignored integration scaffold for an **existing**
PostgreSQL instance. It uses a temporary table and needs no Docker:

```powershell
$env:DTF_TEST_POSTGRES = "postgres://user:password@localhost/test_database"
cargo test -p dtf-readrepo-postgres --test postgres -- --ignored
```

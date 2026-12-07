# dtf-eventbus-postgres

A `sqlx` PostgreSQL transactional outbox implementing SeedWorks
`EventBusProducer` and `EventBusConsumer`. Its columns and event mapping follow
`.NET EventBus.Postgres`; JSON uses the shared `dtf-eventbus-core` codec.

## API

```rust
use dtf_eventbus_postgres::{PostgresEventBus, PostgresEventBusOptions};
# use dtf_seedworks::JsonEnvelopeValueObjectSerializer;
# use sqlx::PgPool;
# fn example(pool: PgPool, serializer: JsonEnvelopeValueObjectSerializer) -> Result<(), dtf_seedworks::EventBusError> {
# struct Chat;
# impl dtf_seedworks::BoundedContext for Chat {
#     fn description() -> dtf_seedworks::BoundedContextDescription {
#         dtf_seedworks::BoundedContextDescription { context_name: "Chat", microservice_version: 1 }
#     }
# }
let options = PostgresEventBusOptions::default();
let bus = PostgresEventBus::<Chat>::new(pool, options, serializer)?;
// bus.migrate().await?; // explicit migration, or auto_create_table on start
# Ok(())
# }
```

- `PostgresEventBusOptions` fields: `schema_name`, `table_name`,
  `polling_interval`, `batch_size`, and `auto_create_table`. Defaults match .NET:
  `public.domain_events_outbox`, five seconds, 100 rows, automatic creation.
- `PostgresEventBus::new(pool, options, serializer)` validates options without I/O.
- `migrate()` creates the schema, table, and partial unprocessed-event index.
- `EventBusProducer::publish(event)` performs one INSERT through the pool.
- `publish_in_transaction(&mut PgConnection, event)` INSERTs on the caller's
  connection and never commits. Pass `&mut *transaction` together with a business
  write in the same transaction.
- `start_consuming()` is idempotent and starts the polling worker;
  `shutdown()` finishes an in-flight batch and drains projection tasks.
- `pool()`, `options()`, and `PostgresEventBus::<BC>::context_name()` are accessors.
- `DomainEventEnvelope` and `EventMappingError` are re-exported from the shared codec.

Schema and table names must be non-empty ASCII SQL identifiers of at most 63
bytes, beginning with a letter or underscore. Generated SQL quotes them. Zero
polling intervals and zero batch sizes are rejected.

## Delivery semantics

The consumer filters rows by `BC::description().context_name`, not by a CLR or
Rust marker type name. Each batch runs in one transaction and uses
`SELECT ... FOR UPDATE SKIP LOCKED`. Durable handlers run sequentially in
subscription order. `processed_at = NOW()` is written only after all durable
handlers for the row succeed, and the whole batch commits before any projection
is spawned.

A decode/SQL/durable-handler error rolls back the transaction. The worker logs
the error, waits for the polling interval, and retries; delivery is therefore
**at least once**, and durable handlers must be idempotent. A malformed or
repeatedly failing first row can block later rows until it is repaired. Projection
handlers run in tracked Tokio tasks after commit. Their errors are logged but do
not roll back `processed_at` or cause redelivery. Call `shutdown()` for graceful
drain; dropping the bus only signals cancellation because `Drop` cannot await.

`publish()` assumes migration has already run. Automatic creation occurs when
`start_consuming()` is called with `auto_create_table = true`. Producer-only
applications should call `migrate()` explicitly or provision the table in their
normal migrations. Existing tables are not altered.

The sqlx dependency uses runtime query functions and enables `runtime-tokio`,
`postgres`, `uuid`, `chrono`, and `json` without selecting TLS. Applications can
select their own sqlx TLS backend in the final dependency graph.

## Checks

Unit tests need no database:

```text
cargo test -p dtf-eventbus-postgres --lib
```

`tests/postgres.rs` contains ignored tests against an existing database. Set
`DTF_TEST_POSTGRES` in the environment without printing it, then explicitly run:

```text
cargo test -p dtf-eventbus-postgres --test postgres -- --ignored
```

When selected this way, a missing variable, failed connection, or unavailable
server is a **test failure**, not a skip. The tests create uniquely named schemas
and remove them at the end; no Docker or compile-time sqlx metadata is required.

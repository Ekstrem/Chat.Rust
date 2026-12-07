# dtf-commandrepo-postgres

Standalone async PostgreSQL Event Store for `dtf-seedworks`, using dynamic sqlx
queries and the .NET `Commands` PascalCase physical schema.

## Main API

- `PostgresEventStore<BC>::new(PgPool, JsonEnvelopeValueObjectSerializer)`;
  `save`, `load`, raw stream/correlation lookups, and `CommandRepository<BC>`.
- `PostgresAnemicModelRepository<BC, M>` plus the domain
  `EventStreamRehydrator<BC, M>` port. `get_by_id` returns all states;
  version/correlation reads return the state at that point in history.
- `PostgresRebuildService<BC>` and async `EventProjector`, implementing
  `RebuildService` with bounded-context filtering, deterministic keyset batches,
  and strictly sequential projection.
- `migrate(&PgPool)` / `PostgresEventStore::run_migrations`, or the exported
  `MIGRATION_SQL` for an external migration runner.

The crate has its own empty `[workspace]` intentionally: the root workspace does
not need to list it until the integrating application opts in.

## Compatibility limits

- `DomainEventEntry.Version` is the resulting `command.version`. The acted-on
  `DomainEventData.version` is checked optimistically during append but is not a
  .NET column. Loaded events contain the resulting version in both version
  fields; the original acted-on value cannot be recovered.
- .NET `DomainEventEntry` has no `Reason`; loaded events use an empty reason.
  Context name and microservice version come from the current `BC` description.
- Snapshots and aggregate-state tables are created for schema compatibility;
  snapshot/state-only persistence strategies are not implemented by this crate.
- Rebuild does not reset projections or coordinate a global rebuild with live
  writes. Projectors must be idempotent; applications control reset/cutover.
- The baseline migration uses `CREATE ... IF NOT EXISTS` and does not upgrade an
  incompatible existing table. Adding the unique correlation index to legacy
  data requires deduplication first.

## Checks

```powershell
cargo +stable-x86_64-pc-windows-gnu test --manifest-path crates/dtf-commandrepo-postgres/Cargo.toml
cargo +stable-x86_64-pc-windows-gnu clippy --manifest-path crates/dtf-commandrepo-postgres/Cargo.toml --all-targets -- -D warnings
```

The only integration test is `#[ignore]` and starts no Docker container. Set
`DTF_TEST_POSTGRES` externally for a dedicated database, then run:

```powershell
cargo +stable-x86_64-pc-windows-gnu test --manifest-path crates/dtf-commandrepo-postgres/Cargo.toml --test postgres -- --ignored
```

When the ignored test is explicitly selected, a missing `DTF_TEST_POSTGRES` or
an unavailable PostgreSQL fails the test; it is never silently skipped. The test
does not print the connection string or the driver's connection error.

# dtf-commandrepo-mongo

MongoDB Full Event Sourcing for `dtf-seedworks`, using the storage-neutral
`dtf-commandrepo-core` record and replay API.

## API

- `MongoEventStore<BC>`: `ensure_indexes`, `save`, `load`, raw
  `load_entries[_through_version]`, correlation-token lookup, current version,
  and event count.
- `MongoAnemicModelRepository<BC, M>`: generic full-stream replay plus the
  SeedWorks `AnemicModelRepository` implementation.
- `DomainEventDocument`: PascalCase .NET-compatible BSON fields and UUID/UTC
  BSON representations.
- `MongoError`: explicit `Concurrency`, `DuplicateCorrelationToken`,
  `DuplicateKey`, mapping, and driver failures.

Snapshots and state-only storage are **not implemented**.

## Driver and compatibility

`mongodb` is pinned to `=2.8.2` and `bson` to `=2.15.0`. The latest driver
releases require Rust 1.88 (above the workspace MSRV 1.85), while 3.x mandates
a TLS backend at compile time. The 2.x API supports plain Tokio connections with
`default-features = false` and no TLS/OpenSSL feature. `time` is pinned to
`=0.3.45` (MSRV 1.83) because newer releases require Rust 1.88.

Upstream limitation: MongoDB driver 2.8.2 has non-optional `rustls`/`ring`
dependencies even when its TLS feature is not selected. Thus this configuration
avoids enabling TLS but cannot honestly guarantee a ring-free/C-compiler-free
dependency graph. Eliminating that transitive code requires an upstream fix or
a deliberately vendored/patched driver; none is hidden in this crate.

Call `ensure_indexes()` at startup. It creates:

- unique `(Id, Version)`;
- unique global `CorrelationToken` (idempotency);
- unique partial `(Id, ActedOnVersion)` for documents written by this crate;
- non-unique `CreatedAt`.

`ActedOnVersion` is an optional internal extension, absent from legacy .NET
records. It makes concurrent Rust appends safe on a standalone MongoDB server
without transactions. Legacy records remain readable and are excluded from the
partial index. Concurrent writers that do not populate this field (including
unmodified .NET writers) cannot participate in this stronger fence; avoid mixed
concurrent writers or introduce the same fence in those writers.

As in the .NET `DomainEventEntry` contract, `Version` is the resulting command
version. The original acted-on version and reason are not restored by
`DomainEventEntry::to_event`; replay uses resulting-version order.

## Integration test

The integration test is `#[ignore]` by default. Set `DTF_TEST_MONGO` and run it
explicitly with Cargo's ignored-test option. A missing variable, invalid
configuration, or unavailable configured server is a test **FAIL**, never a
silent skip. The test uses a random database and drops it on success. Neither
the URI nor credentials are printed.

## Workspace integration

The root manifest was intentionally not edited. Add both crate paths to root
`workspace.members`, then regenerate the root lockfile with Cargo. No existing
PostgreSQL source or manifest changes are required.

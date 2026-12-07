# dtf-readrepo-scylla

Reusable asynchronous ScyllaDB read-model persistence over `dtf-seedworks`.

## API

- `ScyllaReadStoreConfig { contact_points, keyspace }` validates required settings and redacts contact points from `Debug`.
- Object-safe `ScyllaReadModelMapper<BC, RM>` owns explicit `load_by_id`, `upsert`, and `delete` CQL, taking `&scylla::Session` in every operation.
- `ScyllaReadRepositoryUnified::new(config, mapper).await` and `from_shared_mapper(...).await` establish one session and select the existing keyspace.
- The unified repository implements both `ReadRepository` and `ReadModelStore`; clones share `Arc<Session>` and `Arc` mapper handles.

No CQL is inferred from type names. The official `scylla` crate is pinned to 1.2.0 for the workspace MSRV and built with `default-features = false`; TLS and credentials are not configured.

## Checks

```powershell
cargo +stable-x86_64-pc-windows-gnu test --manifest-path crates/dtf-readrepo-scylla/Cargo.toml
cargo +stable-x86_64-pc-windows-gnu clippy --manifest-path crates/dtf-readrepo-scylla/Cargo.toml --all-targets -- -D warnings
```

The integration test is ignored by default and requires an existing ScyllaDB node with permission to create/drop a temporary keyspace. Set `DTF_TEST_SCYLLA` to one contact point or a comma-separated list, then run:

```powershell
$env:DTF_TEST_SCYLLA = "127.0.0.1:9042"
cargo +stable-x86_64-pc-windows-gnu test --manifest-path crates/dtf-readrepo-scylla/Cargo.toml --test scylla -- --ignored
```

When explicitly selected, missing configuration, an unavailable server, and query failures all fail the test; none are silently skipped. Contact points and connection details are not printed.

## Workspace integration

Add `"crates/dtf-readrepo-scylla",` to root `workspace.members`. No new workspace dependency is required because `scylla` is declared directly by this crate.

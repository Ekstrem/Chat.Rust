# Final verification — 2026-12-07

## Whole Rust workspace

Executed on the final integrated sources with local stable Rust GNU 1.100.1:

```text
cargo fmt --all -- --check                                      PASS
cargo clippy --workspace --all-targets --locked -- -D warnings PASS
cargo build --workspace --all-targets --locked                 PASS
cargo test --workspace --locked                                PASS
```

Coverage includes the Message domain, derive macros, InMemory dispatch, command/query services,
InMemory and PostgreSQL persistence, Axum HTTP, Kafka codec/transport, PostgreSQL Outbox,
Redis/Scylla read adapters, MongoDB Event Store, CrossCutting, DAL and testing helpers.

## Real PostgreSQL runs

A disposable local PostgreSQL 17 cluster was initialized inside ignored `.tools/` on port 55432;
the existing server and its configuration were not changed.

| Explicit test | Result |
|---|---|
| Event Store append/replay/correlation/exact retry/concurrency | PASS |
| Reusable Read Store upsert/load/delete | PASS |
| Outbox business-transaction rollback/commit | PASS |
| Outbox durable retry and post-commit projection | PASS |
| Chat PostgreSQL full lifecycle + Rebuild | PASS |
| .NET Event Store golden row → Rust replay/projection | PASS |
| PostgreSQL-backed HTTP send → search | PASS |

## .NET interoperability

- EventBus.Kafka and EventBus.Postgres projects build with **0 warnings / 0 errors** after the
  runtime-VO payload fix.
- `NetChatGolden` generates the Event Store fixture using the actual .NET serializer.
- `NetKafkaGolden` asserts non-empty payload for both .NET transports.
- `produce_dotnet_envelope` writes the envelope in Rust; the actual .NET Kafka deserializer
  accepts it and preserves aggregate ID and VO payload.
- The .NET fixture is also restored into concrete Chat Rust types in `messages-tests`.

## `edm-rust`

- `build.py --check` passes for C#, Go, Kotlin and Rust.
- `build.py rust` produces `output/edm-rust.md`, `output/skills/edm-rust.zip` and
  `output/plugins/edm-rust-plugin.zip`.
- Bundle ZIP has 16 entries including `edm-rust/SKILL.md`; plugin ZIP has 19 entries including
  the manifest, Cordis wrapper and `assets/edm-rust/SKILL.md`.
- The ignored smoke microservice was rebuilt by the integrator: fmt/clippy/build/test PASS,
  **4/4 tests**. It is not committed.

## Explicit limitations

- No live Kafka, Redis, ScyllaDB or MongoDB server was available; their explicit integration
  tests are compiled and remain `#[ignore]` locally. They were not reported as live PASS.
- Docker CLI/daemon is unavailable locally. The release executable passed an actual HTTP smoke
  test; Docker image/compose execution is delegated to the configured CI, not claimed as run.
- No crates, NuGet packages, GitHub releases or remote CI runs were published by this work.
- Kafka uses real per-partition produce/fetch plus `KafkaOffsetStore`; rskafka 0.6 does not
  provide consumer-group membership or broker-side commits.
- MongoDB driver 2.8.2 is pinned for MSRV 1.85 and still pulls rustls/ring transitively; local
  compilation required the ignored `.tools/` GCC installation. Live Mongo and snapshot/state-only
  strategies are not marked ready.
- .NET writers must deploy the runtime-VO serializer fix before cross-language production use.
- Agents, AccessControl, ScanSecrets and SSE are outside the current Message-aggregate spec.

The existing unrelated `Docs/qg/01-domain.md`, `.obsidian/` and Go-skill changes in other
worktrees were preserved and are not part of this implementation.

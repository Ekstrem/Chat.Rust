# Chat.Rust

Event-driven Chat microservice on Rust, built around DigiTFactory DDD/Event Sourcing/CEQRS
primitives. The reference behavior is the current .NET Chat implementation; the Journal
fluent `AggregateOperation` style is used for business-operation validation.

## Workspace

- `dtf-seedworks` + `dtf-seedworks-derive` — reusable DDD/CEQRS kernel.
- `chat-domain` — Message aggregate, immutable VOs, invariants and state transitions.
- `chat-domain-services` — AggregateProvider, Notifier, BusAdapter and VO registry.
- `chat-application` — command/query services and read-side ports.
- `chat-storage` — InMemory/PostgreSQL Event Store, replay, transactional projections and Rebuild.
- `dtf-commandrepo-postgres`, `dtf-readrepo-postgres` — reusable persistence adapters.
- `dtf-commandrepo-core`, `dtf-commandrepo-mongo` — storage-neutral replay and MongoDB Event Store.
- `dtf-eventbus-inmemory` — durable-first async event dispatch.
- `dtf-eventbus-core`, `dtf-eventbus-kafka`, `dtf-eventbus-postgres` — shared envelope,
  Kafka transport and transactional PostgreSQL Outbox.
- `dtf-readrepo-redis`, `dtf-readrepo-scylla`, `dtf-crosscutting`, `dtf-dal`,
  `dtf-testing` — supporting libraries.
- `chat-api` — Axum HTTP host (Single profile).
- `chat-tests` — end-to-end executable scenarios.

## Verify

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

## Run

```bash
cargo run -p chat-api
# GET http://127.0.0.1:8080/health
```

Environment: `CHAT_LISTEN_ADDR` (default `127.0.0.1:8080`) and
`CHAT_ALLOW_ANONYMOUS` (default `true` for local development).
Set `CHAT_POSTGRES_URL` to use PostgreSQL Event Store + Read Store; migrations run at startup.
Without it the process uses the transactional InMemory backend.

```bash
docker compose -f docker-compose.single.yml up --build
```

Explicit integration tests use `DTF_TEST_POSTGRES`; when selected with `--ignored`, missing or
unavailable PostgreSQL fails instead of silently skipping.

See [architecture](docs/architecture.md), [.NET compatibility](docs/dotnet-compatibility.md)
and [implementation status](docs/implementation-status.md).
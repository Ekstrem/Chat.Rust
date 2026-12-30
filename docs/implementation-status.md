# Implementation status

Updated: 2026-12-07.

## Implemented and exercised

- `dtf-seedworks`: BoundedContext/ValueObject/AnemicModel/AggregateRoot/ReadModel derives,
  BusinessOperationData diff, command/state validation builder, AggregateResult,
  DomainEventData, EventBus and repository ports, JSON-envelope registry/serializer.
- `messages-domain`: all seven Message VOs, exact text/addressee/secret rules,
  SendMessage/AddAttachment/ReadMessage, monotonic versions and warnings.
- `dtf-eventbus-inmemory`: ordered durable dispatch, asynchronous projections,
  failure isolation and `wait_for_idle`.
- `messages-domain-services`: explicit VO registry, per-operation AggregateProvider completion,
  Notifier and BusAdapter.
- `messages-application`: idempotent commands and read-only query services.
- `messages-storage`: transactional InMemory Event Store and projections, replay, deterministic
  audit timestamps and full Rebuild.
- `messages-tests`: command → event → projection → query, idempotency, failures and
  `incremental == rebuild`.
- Actual .NET `NetChatGolden` output is consumed by the Rust serialization test.
- `DeterministicId` is checked against a .NET Guid golden.
- `dtf-commandrepo-postgres` + `dtf-readrepo-postgres`: migrations, optimistic append,
  replay, query mappers, transactional projections and bounded-context Rebuild.
- `messages-api`: Single InMemory and Single PostgreSQL backends, identity/self/product checks,
  health endpoint and HTTP integration tests.
- Real PostgreSQL verification passed for Event Store retry/concurrency, full lifecycle,
  deterministic Rebuild and .NET Event Store row replay.
- .NET Kafka/Postgres serializers received a runtime-VO payload fix; `NetKafkaGolden` asserts
  both and produces the raw-dictionary transport fixture.
- `dtf-eventbus-core` + `dtf-eventbus-kafka`: shared wire codec, real per-partition produce/fetch,
  durable-first offset-store commit, projections and graceful shutdown. The exact rskafka
  consumer-group limitation is documented.
- `dtf-readrepo-redis`: multiplexed async GET/SET/DEL, context codecs and atomic TTL.
- `dtf-dal`: paging and transaction/unit-of-work contracts.
- `dtf-eventbus-postgres`: real transactional Outbox, caller-transaction publication,
  `FOR UPDATE SKIP LOCKED`, durable retry and post-commit projections. Both explicit
  PostgreSQL integration tests passed.
- `dtf-readrepo-scylla`: shared async Session and explicit context-owned CQL mappers.
- `dtf-crosscutting`: health 200/503, async retry/backoff, shared HTTP client and profiles.
- `dtf-testing`: explicit coverage manifests and rebuild/idempotency assertions.
- `dtf-commandrepo-core` + `dtf-commandrepo-mongo`: storage-neutral records/replay, BSON UUID
  subtype 4 and UTC mapping, idempotency and optimistic fences. Core 6/6 and Mongo 10/10
  unit tests plus strict clippy passed.
- `edm-rust` in `edm-skills`: 15-stage skill, markdown/bundle/DSH-plugin builds, and a
  separately verified smoke microservice with four passing tests.

## In progress

- Final whole-workspace verification and evidence collection.

## Not yet marked ready

Live Kafka/Redis/Scylla/Mongo integration; dylint remains optional and is not required by CI.
Crates and the .NET transport fix are not published by this local implementation. The .NET fix
must be deployed before cross-language production use.

## Explicitly outside the current Message-aggregate spec

Agents, AccessControl, ScanSecrets and SSE/integration notifications are not silently claimed
as ported. They require their own canvases and compatibility specs before implementation.

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --all-targets --locked
cargo test --workspace --locked
```

The local `.tools/` directory is ignored. It contains the Windows GNU toolchain, MinGW and
a loopback crates mirror required only by this sandbox; it is not part of the product or CI.

# Chat.Rust

Event-driven Chat microservice on Rust, built around **DigiTFactory** DDD /
Event Sourcing / CEQRS primitives. The reference behavior is the current .NET
Chat implementation; the Journal fluent `AggregateOperation` style is used for
business-operation validation.

[![ci](https://github.com/Ekstrem/Chat.Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/Ekstrem/Chat.Rust/actions/workflows/ci.yml)

## Quick start

```bash
# InMemory (no database needed)
cargo run -p chat-api
curl http://127.0.0.1:8080/health

# With PostgreSQL Event Store + Read Store
env CHAT_POSTGRES_URL=postgres://localhost:5432/chat \
  cargo run -p chat-api

# Docker Compose (app + PostgreSQL)
docker compose -f docker-compose.single.yml up --build
```

## Messages Budget CQRS (isolated benchmark)

Use a disposable PostgreSQL database and explicitly select the Budget CQRS host:

```bash
DEPLOYMENT_PROFILE=BudgetCqrs CHAT_ALLOW_ANONYMOUS=true \
  CHAT_POSTGRES_URL="$COMMAND_DSN" CHAT_READ_POSTGRES_URL="$READ_DSN" \
  cargo run --release --locked -p chat-api
# Or run both the service and PostgreSQL 16 locally with Docker Compose 2.17+ and BuildKit:
docker compose -f docker-compose.budget-cqrs.yml up --build
```

This profile runs one process, separate Command/Read pools, Full Event Sourcing,
DTF InMemory dispatch, and a durable notification journal. Both DSNs may point to
one dedicated database (the `Commands` and `ReadModel` schemas are separate).
A fresh successful `SendMessage` persists in Event Store and appends the journal
before returning; materialized views update asynchronously. Allow for read lag.
`GET /hc` is on `127.0.0.1:8090` by default. `GET /notifications/stream?product=Chat`
supports live delivery and `Last-Event-ID` replay. `CHAT_SSE_HEARTBEAT_MS` defaults
to `15000` and `CHAT_SSE_MAX_STREAMS` to `128`.

For authenticated Budget CQRS, omit `CHAT_ALLOW_ANONYMOUS=true` or set
`AuthMode=required`. Provide the HS256 signing key via `CHAT_JWT_SIGNING_KEY`
(or `Jwt__SigningKey`), the machine bearer via `CHAT_ACCESS_CONTROL_TOKEN`
(or `Services__AccessControlToken`), and the upstream URL via
`CHAT_ACCESS_CONTROL_URL` (or `Services__AccessControl`, default
`http://127.0.0.1:8092/`). `AuthMode=optional` has the same behavior for Messages:
only the health routes are anonymous; registration belongs to another service.
Untrusted `x-chat-*` identity headers are ignored in Budget CQRS. Use a separate
bypass run to compare against the original bypass benchmark.

Authenticated `send`/retry, SSE live/replay, and cross-product inbox can be
compared locally against the original .NET Messages and AccessControl with
[`tools/compare_messages.py`](tools/compare_messages.py). It launches three
loopback processes with fresh PostgreSQL databases; it does not use a stand.
The script needs a disposable loopback PostgreSQL instance that allows its local
fixture user to create databases without a password, Python 3, .NET 8 Release
builds of `Messages.Api` and `AccessControl.Api`, and a Cargo release build:

```bash
cargo build --release --locked -p chat-api
python tools/compare_messages.py --chat ../Chat --rust target/release/chat-api \
  --pg-port 56438 --pg-user fixture --out .tools/messages-compare
```

On Windows pass `target/release/chat-api.exe` and, if needed, `--createdb` with the
path to PostgreSQL's `createdb.exe`. The script saves per-case responses in
`wire.json`; `--strict` also fails on the original-only `scan-secrets` route,
which the accepted Query API excludes.

This is not a production replacement. OpenAPI and the runtime/canvas differences
(`Inbox` without `product`, `ScanSecrets`, `ALL` notification expansion) still
need resolution. SSE reads the journal in bounded PostgreSQL pages rather than
using the .NET channel hub. Do not mix .NET and Rust writers in the same journal.

## HTTP API (Single profile)

| Method | URI | Description |
|--------|-----|-------------|
| `POST` | `/messages/send` | Create a message |
| `POST` | `/messages/{id}/attachments` | Add an attachment |
| `POST` | `/messages/{id}/read` | Mark a message read |
| `GET` | `/messages/inbox?role=…&product=…` | Read inbox |
| `GET` | `/messages/read-cursor?role=…&product=…` | Read cursor |
| `GET` | `/messages/recent?since=…&limit=…&product=…` | Recent messages |
| `GET` | `/messages/search?text=…&to=…&from=…&product=…&limit=…` | Search messages |
| `GET` | `/messages/last-timestamp` | Last timestamp |
| `GET` | `/health` | Health check |

All request/response fields use **camelCase**. Command results return 200 (success),
400 (failure) or 404 (not found). Authorization is header-based (`x-chat-product`,
`x-chat-role`); set `CHAT_ALLOW_ANONYMOUS=true` for local development.

Example send → inbox:

```bash
curl -s -XPOST http://127.0.0.1:8080/messages/send \
  -H 'Content-Type: application/json' \
  -d '{"correlationToken":"'"$(uuidgen)"'","product":"Chat","role":"@BE","to":"@DO","text":"hello"}'

curl -s http://127.0.0.1:8080/messages/inbox?role=%40DO\&product=Chat
```

## Verify

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --all-targets --locked
cargo test --workspace --locked
```

Explicit PostgreSQL integration tests use `DTF_TEST_POSTGRES`; when run with
`--ignored`, missing or unavailable PostgreSQL **fails** instead of silently
skipping:

```bash
env DTF_TEST_POSTGRES=postgres://localhost:5432/postgres?sslmode=disable \
  cargo test -p dtf-commandrepo-postgres --test postgres -- --ignored
```

## Workspace

| Crate | Purpose | Readiness |
|-------|---------|-----------|
| `dtf-seedworks` + `derive` | DDD/CEQRS kernel — derives, invariants, events, repos | ✅ production |
| `chat-domain` | Message aggregate, immutable VOs, invariants, state machine | ✅ production |
| `chat-domain-services` | AggregateProvider, Notifier, BusAdapter, VO registry | ✅ production |
| `chat-application` | Command/query services, read-side ports | ✅ production |
| `chat-storage` | InMemory + PostgreSQL Event Store, replay, projections, Rebuild | ✅ production |
| `dtf-commandrepo-postgres` | PostgreSQL Event Store | ✅ production |
| `dtf-readrepo-postgres` | PostgreSQL Read Store | ✅ production |
| `dtf-commandrepo-core` | Storage-neutral records, replay, repository | ✅ production |
| `dtf-commandrepo-mongo` | MongoDB Event Store | ⚠️ experimental |
| `dtf-eventbus-inmemory` | Durable-first async event dispatch | ✅ production |
| `dtf-eventbus-core` | Shared .NET-compatible wire envelope | ✅ production |
| `dtf-eventbus-kafka` | Kafka transport (rskafka, per-partition) | ⚠️ experimental |
| `dtf-eventbus-postgres` | PostgreSQL Outbox (`FOR UPDATE SKIP LOCKED`) | ✅ production |
| `dtf-readrepo-redis` | Redis Read Store | ⚠️ experimental |
| `dtf-readrepo-scylla` | ScyllaDB Read Store | ⚠️ experimental |
| `dtf-crosscutting` | Health checks, async retry/backoff, HTTP client, config | ✅ production |
| `dtf-dal` | Paging, transaction/unit-of-work contracts | ✅ production |
| `dtf-testing` | Coverage manifests, rebuild/idempotency assertions | ✅ production |
| `chat-api` | Axum HTTP host (Single profile) | ✅ production |
| `chat-tests` | Executable end-to-end scenarios | ✅ production |

## Environment variables

| Variable | Default | Description |
|----------|---------|-------------|
| `CHAT_LISTEN_ADDR` | `127.0.0.1:8080` | HTTP listen address |
| `CHAT_ALLOW_ANONYMOUS` | `true` | Bypass header identity checks |
| `CHAT_POSTGRES_URL` | *(none)* | PostgreSQL connection; omit for InMemory backend |

Integration test variables (explicit `--ignored` runs):

| Variable | Crate |
|----------|-------|
| `DTF_TEST_POSTGRES` | `dtf-commandrepo-postgres`, `dtf-readrepo-postgres`, `dtf-eventbus-postgres`, `chat-tests`, `chat-api` |
| `DTF_TEST_KAFKA` | `dtf-eventbus-kafka` |
| `DTF_TEST_REDIS` | `dtf-readrepo-redis` |
| `DTF_TEST_SCYLLA` | `dtf-readrepo-scylla` |
| `DTF_TEST_MONGO` | `dtf-commandrepo-mongo` |

## .NET compatibility

- Event Store envelope: `[{key,type,payload}]` with stable VO aliases.
- Kafka/Postgres transport: flat camelCase DTO with raw dictionary
  `changedValueObjectsJson`.
- Both .NET→Rust and Rust→.NET envelope probes pass against the actual
  .NET serializers. See [docs/dotnet-compatibility.md](docs/dotnet-compatibility.md).
- A runtime-VO payload fix in .NET `EventBus.Kafka` and `EventBus.Postgres`
  is required for production; see the `.NET Libraries` commit `e41d773`.

## Contributing

- Every spec task uses `Spec → Design → Implementation → Review → Done`.
- Issue template: `.github/ISSUE_TEMPLATE/spec-flow.yml`.
- Pull request template: `.github/pull_request_template.md`.
- CI runs `fmt`, `clippy -D warnings`, `build`, `test`, and PostgreSQL
  integration on every commit.

Report experimental adapter status truthfully: don't claim a live run
you haven't executed.

## License

MIT — see [LICENSE](LICENSE).
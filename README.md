# Chat.Rust

Event-driven Chat microservice on Rust, built around **DigiTFactory** DDD /
Event Sourcing / CEQRS primitives. The reference behavior is the current .NET
Chat implementation; the Journal fluent `AggregateOperation` style is used for
business-operation validation.

[![ci](https://github.com/Ekstrem/Chat.Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/Ekstrem/Chat.Rust/actions/workflows/ci.yml)

## Quick start

```bash
# InMemory (no database needed)
cargo run -p messages-api
curl http://127.0.0.1:8080/health

# With PostgreSQL Event Store + Read Store
env CHAT_POSTGRES_URL=postgres://localhost:5432/chat \
  cargo run -p messages-api

# Docker Compose (app + PostgreSQL)
docker compose -f docker-compose.single.yml up --build
```

## Messages Budget CQRS (isolated benchmark)

Use a disposable PostgreSQL database and explicitly select the Budget CQRS host:

```bash
DEPLOYMENT_PROFILE=BudgetCqrs CHAT_ALLOW_ANONYMOUS=true \
  CHAT_POSTGRES_URL="$COMMAND_DSN" CHAT_READ_POSTGRES_URL="$READ_DSN" \
  cargo run --release --locked -p messages-api
# Or run both the service and PostgreSQL 16 locally with Docker Compose 2.17+ and BuildKit:
docker compose -f docker-compose.budget-cqrs.yml up --build
```

This profile runs one process, separate Command/Read pools, Full Event Sourcing,
DTF InMemory dispatch, and a durable notification journal. Both DSNs may point to
one dedicated database (the `Commands` and `ReadModel` schemas are separate).
In the normal path, a fresh `SendMessage` commits Event Store and the journal
before returning; materialized views update asynchronously. As in .NET, if the
journal write fails after the domain commit, correlation-token recovery can
still return success for the committed message. The journal repair pass backfills
the missing notification. HTTP 200 counts alone do not prove that the journal
work completed in a benchmark.
`GET /hc` is on `127.0.0.1:8090` by default. `GET /notifications/stream?product=Chat`
supports live delivery and `Last-Event-ID` replay. `CHAT_SSE_HEARTBEAT_MS` defaults
to `15000` and `CHAT_SSE_MAX_STREAMS` to `128`. The anonymous `/metrics` scrape
exports `messages_service_info`, `messages_sse_events_sent_total`, and the Prometheus
histogram `http_server_request_duration_seconds`. SSE counts outgoing events
(live or replay), not journal writes or heartbeats. HTTP duration ends when
the handler returns response headers; for SSE it measures opening the stream,
not the time a subscriber remains connected. Only registered route templates
are used, with no request paths, query strings, user identifiers or bodies in
labels. .NET runtime, process and Npgsql-specific series are not emulated.

For MRD-001 dev acceptance, choose a **distinct Rust scrape target** and preserve
the deployment's `service`, `env`, `product` and `pod` labels via Prometheus;
the application does not synthesize these deployment labels on request metrics.
Take a pre/post scrape around an authorized synthetic `POST /messages/send`,
then verify the Rust target and the active Grafana panel. For example, the
panel's route/method filter matches
`http_server_request_duration_seconds_count{http_route="messages/send",http_request_method="POST",http_response_status_code="200"}`.
Latency panels use `_bucket` (seconds; includes `le="0.1"` and `le="0.5"`).
Local verification: run `budget_auth` explicitly against a disposable PostgreSQL
database with `DTF_TEST_POSTGRES`; this is not a dev scrape/Grafana receipt.

Operators can run `tools/smoke_budget_metrics.py` against one isolated Rust dev
pod (e.g. via an authorized loopback port-forward), not a load-balanced service.
Supply the synthetic agent JWT as `CHAT_METRICS_SMOKE_JWT` through the operator's
secure environment, not as a CLI argument:

```bash
python tools/smoke_budget_metrics.py --origin http://127.0.0.1:8090 \
  --product <fixture-product> --role @BE --recipient @DO --confirm-fixture
```

The probe checks anonymous rejection, writes one synthetic message, and emits
JSON with before/after histogram samples. It does not retry the write. A positive
counter delta verifies direct exposition, not the pod's image digest, Prometheus
ingestion or the Grafana panel. Verify those separately on the same dev target.

For authenticated Budget CQRS, omit `CHAT_ALLOW_ANONYMOUS=true` or set
`AuthMode=required`. Provide the HS256 signing key via `CHAT_JWT_SIGNING_KEY`
(or `Jwt__SigningKey`), the machine bearer via `CHAT_ACCESS_CONTROL_TOKEN`
(or `Services__AccessControlToken`), and the upstream URL via
`CHAT_ACCESS_CONTROL_URL` (or `Services__AccessControl`, default
`http://127.0.0.1:8080/`). `AuthMode=optional` has the same behavior for Messages:
only health and metrics routes are anonymous; registration belongs to another service.
Untrusted `x-chat-*` identity headers are ignored in Budget CQRS. Use a separate
bypass run to compare against the original bypass benchmark.

#### Opt-in gRPC AccessControl preview (MRD-001)

HTTP remains the default. Set `CHAT_ACCESS_CONTROL_TRANSPORT=grpc` and
`CHAT_ACCESS_CONTROL_GRPC_URL` to the verified AccessControl HTTP/2 origin in
authenticated `BudgetCqrs`. Use `https://` with a trusted server certificate;
cleartext HTTP/2 is for isolated dev/test only. The existing
`CHAT_ACCESS_CONTROL_TOKEN` remains the machine bearer. The gRPC path never
calls the HTTP adapter on a per-request failure. Only an explicit `allowed=true`
allows the operation: a policy denial, bad/missing answer, non-OK status or
deadline fails closed. Logs distinguish policy denial from RPC failure without
recording credentials, request addresses, or free-form remote error messages.

`crates/messages-storage/proto/access-verdict-v1.proto` is the exact draft from
`Chat@15889ded769b25acb8ca930bdcf6c92db2ca94dd` (Git blob
`6ab8f3c64a3dde53f9f8128e136004b8502f9a9b`). The existing Messages verdict port
does not supply trusted topic or quota metadata; those optional fields stay
absent and scalar parameters use server defaults as with the HTTP adapter.
Local RPC and PostgreSQL tests are not evidence of parity with a deployed server.
Use the [dev acceptance matrix](https://github.com/Ekstrem/Chat/blob/af43baf2ba3de0123067eb587a239f5b8fd3f37f/04-architecture/contracts/access-verdict-dev-acceptance.md)
once the server SHA and endpoint are confirmed. Keep the diagnostics-first
deployment on HTTP until that separate verification.

For a local black-box check, install `grpcio==1.76.0`, `grpcio-tools==1.76.0`
and `protobuf==6.33.5` in an isolated Python environment. Build `messages-api` and
run the following; the Command database is disposable, and no credentials or
server endpoints are required:

```bash
python tools/with_cqrs_postgres.py --pg-bin /path/to/pg/bin --work-dir .tools/grpc-pg \
  --command-port 56450 --read-port 56451 --query-port 56452 -- \
  python tools/check_grpc_failclosed.py --binary target/debug/messages-api --psql /path/to/psql \
  --out .tools/grpc-receipt
```

This compares an explicitly allowed write with policy denial, missing `allowed`,
deadline, caller errors and server failure. It checks both RPC routes and counts
Event Store and notification rows on PostgreSQL, while an unused HTTP control
would grant access if a fallback accidentally happened. The JSON output is a
local fixture receipt only, not a server compatibility declaration.

Authenticated `send`/retry, attachment and read-receipt projections, Search,
Recent, SSE live/replay, and cross-product inbox and cursor can be compared
locally against the original .NET Messages and AccessControl with
[`tools/compare_messages.py`](tools/compare_messages.py). It launches three
loopback processes with fresh PostgreSQL databases; it does not use a stand.
The script needs a disposable loopback PostgreSQL instance that allows its local
fixture user to create databases without a password, Python 3, .NET 8 Release
builds of `Messages.Api` and `AccessControl.Api`, and a Cargo release build:

```bash
cargo build --release --locked -p messages-api
python tools/compare_messages.py --chat ../Chat --rust target/release/messages-api \
  --pg-port 56438 --pg-user fixture --out .tools/messages-compare
```

On Windows pass `target/release/messages-api.exe` and, if needed, `--createdb` with the
path to PostgreSQL's `createdb.exe`. The script saves per-case responses in
`wire.json`. By default the comparison reports, but does not fail on, two
known differences from the accepted canvases: the original-only `scan-secrets`
route and the missing `X-Correlation-Id` on an original Event Store failure.
Rust retains the correlation header required by Command API rule [7]. `--strict`
fails on any difference. Pass `--psql /path/to/psql` to verify parallel retries,
recovery after a journal append failure, and safe retry after a rejected Event
Store commit. It also checks one durable SSE pointer per distinct explicit
recipient and verifies that the current .NET and Rust runtimes both emit a
single `ALL@product` pointer instead of expanding a broadcast. Fault injection
adds and removes a constraint only in newly created fixture databases, never
in a stand.
The same option verifies table placement in `topology.json`. Without
`--split-stores`, Command and Read use separate schemas within each service's
fixture database (the benchmark layout). Add `--split-stores` to verify both
implementations with physically separate Command and Read databases instead.
Add `--restart-repair` (also requires `--psql`) to kill the local fixture processes
while the rejected journal entry is still missing, restart them against the same
fixture databases, and check autonomous repair plus SSE resume from the old ID.
The Rust `budget_cqrs` integration suite also supports the split layout: set
`DTF_TEST_POSTGRES` and `DTF_TEST_POSTGRES_READ` to distinct clean databases
and pass `--ignored --test-threads=1`.

This is not a production replacement. The original OpenAPI generated by
Swashbuckle is useful for DTO shapes, but advertises only `200` and omits the
runtime JWT requirements and SSE cursor/framing. It is not a substitute for the
accepted canvas or the wire comparison. Open contract decisions are separate
from the benchmark setup:

| Scenario | Accepted Messages canvas | Original .NET | Rust Budget CQRS |
|---|---|---|---|
| `ALL@product` notification | Expand to individual roles before publication | One marker in journal and SSE | Same marker, verified against .NET |
| Inbox without `product` | Cross-product read | `400` | `400` |
| `ScanSecrets` | Out of contract | `200` with report | `404` |
| AddAttachment request | Nested `attachment.id` | Flat `attachmentId` | Flat `attachmentId` |
| Event Store rejects a command commit | `500` with command `X-Correlation-Id` | `500` without header | `500` with header |

SSE reads the journal in bounded PostgreSQL pages rather than using the .NET
channel hub. Do not mix .NET and Rust writers in the same journal.

## CQRS split profile — Full Event Sourcing, no Outbox

Two Messages deployments using the same binary. Command owns the PostgreSQL Full
Event Sourcing store (`Commands.DomainEvents`, changed value objects in `jsonb`)
and a projector writing to a **different** PostgreSQL primary. Aggregate state is
rehydrated from the Event Store. The DTF InMemory bus dispatches to the projector
inside Command; on restart DTF Rebuild replays committed events idempotently
without clearing inbox cursors. There is no Outbox and no additional durable
transport. The existing SSE journal is a derived Read Store table, not a queue
for projecting messages. Query only accesses the Read Store via an asynchronous
physical hot standby. Command response does not wait for projections or WAL replay.

The read models are eventually consistent. If an async projection fails, the
Command startup replay repairs it from the Event Store; the profile does not
perform automatic periodic full replay. Run one active Command replica for this
fixture. Startup must finish replay before exposing Command HTTP, so exclude
startup/replay from benchmark measurement. `BudgetCqrs` retains its existing
composition.

| Endpoint | Split placement |
|---|---|
| `POST /messages/send`, `POST /messages/{id}/attachments`, `POST /messages/{id}/read` | Command |
| `GET /messages/inbox` | Command only: the legacy GET advances a cursor and requires a writable Read Store. |
| `GET /messages/recent`, `/messages/search`, `/messages/read-cursor`, `/messages/last-timestamp`, `/notifications/stream` | Query, only the standby |

Set `DEPLOYMENT_PROFILE=Cqrs` on both hosts. `CHAT_CQRS_ROLE=command` accepts
`CHAT_POSTGRES_URL` and `CHAT_READ_POSTGRES_URL`, and migrates both primaries.
`CHAT_CQRS_ROLE=query` accepts `CHAT_QUERY_POSTGRES_URL` alone. It rejects a
writable primary and never migrates: start it after the Read Store schema has
replayed on the standby. JWT/AccessControl is required by default; use
`CHAT_ALLOW_ANONYMOUS=true` only on isolated fixtures. `/hc` is liveness; Query
`/health` returns `503` if the required Read Store is unavailable as a standby.

The Kubernetes source base is `deploy/cqrs` (render with `kubectl kustomize deploy/cqrs`).
It defines two Deployments and two internal Services; it does not provision databases
or alter gateway routing. Replace `chat-messages:cqrs-local` in the environment overlay
with the built image. The environment supplies three existing Secrets:

- `messages-command-postgres`: `CHAT_POSTGRES_URL`, `CHAT_READ_POSTGRES_URL`.
- `messages-query-postgres`: `CHAT_QUERY_POSTGRES_URL` only, with read-only privileges.
- `messages-auth`: `CHAT_JWT_SIGNING_KEY`, `CHAT_ACCESS_CONTROL_URL`, `CHAT_ACCESS_CONTROL_TOKEN`.

### Local PostgreSQL component acceptance

```sh
python tools/with_cqrs_postgres.py --pg-bin /path/to/pg/bin --work-dir .tools/cqrs-local-01 \
  --command-port 56450 --read-port 56451 --query-port 56452 -- \
  cargo test -p messages-api --test replica_query --locked -- --ignored --test-threads=1
```

Run as a local non-root user with `initdb`, `pg_ctl`, `pg_basebackup`, and `psql`.
The launcher creates fresh loopback-only PG instances, injects fixture DSNs into
its child, stops its own clusters on exit, and keeps logs/PGDATA for inspection.
The test pauses WAL replay, writes through the Command router, asserts success
and a primary projection while Query is stale, then resumes replay and verifies
Query. The end-to-end runner below exercises two actual HTTP processes.

### Handoff gate for `@TE`

To start both HTTP processes against a fresh local topology:

```sh
cargo build --locked -p messages-api
python tools/with_cqrs_postgres.py --pg-bin /path/to/pg/bin --work-dir .tools/cqrs-local-02 \
  --command-port 56450 --read-port 56451 --query-port 56452 -- \
  python tools/run_cqrs_fixture.py --binary target/debug/messages-api --psql /path/to/pg/bin/psql \
  --out .tools/cqrs-process-logs
```

On Windows use `messages-api.exe` and `psql.exe`. The PostgreSQL fixture root and the
process log directory must be new for each run. To test two already running
loopback deployments, use the smaller smoke directly:

```sh
python tools/smoke_cqrs.py --command-url "$COMMAND_URL" --query-url "$QUERY_URL" \
  --command-dsn "$COMMAND_DSN" --read-primary-dsn "$READ_PRIMARY_DSN" \
  --replica-admin-dsn "$REPLICA_FIXTURE_ADMIN_DSN" --psql /path/to/psql --confirm-fixture
```

This gate verifies route isolation, JSONB Event Store, physical async WAL,
Query lag and token retries. It must fail on an all-in-one writer. The local
end-to-end runner also rejects a projection write, kills Command and verifies
recovery from the Event Store on process restart before retrying HTTP.

Compare steady-state send, recent and 50/50 with Budget CQRS under identical
inputs; report HTTP acknowledgement, primary projection delay and replica
visibility delay separately. Do not pause replay or enable tracing during a
measured interval. No stand rollout or load test is part of this acceptance.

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
| `messages-domain` | Message aggregate, immutable VOs, invariants, state machine | ✅ production |
| `messages-domain-services` | AggregateProvider, Notifier, BusAdapter, VO registry | ✅ production |
| `messages-application` | Command/query services, read-side ports | ✅ production |
| `messages-storage` | InMemory + PostgreSQL Event Store, replay, projections, Rebuild | ✅ production |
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
| `messages-api` | Axum HTTP host (Single profile) | ✅ production |
| `messages-tests` | Executable end-to-end scenarios | ✅ production |

## Environment variables

| Variable | Default | Description |
|----------|---------|-------------|
| `CHAT_LISTEN_ADDR` | `127.0.0.1:8080` | HTTP listen address |
| `CHAT_ALLOW_ANONYMOUS` | `true` | Bypass header identity checks |
| `CHAT_POSTGRES_URL` | *(none)* | PostgreSQL connection; omit for InMemory backend |

Integration test variables (explicit `--ignored` runs):

| Variable | Crate |
|----------|-------|
| `DTF_TEST_POSTGRES` | `dtf-commandrepo-postgres`, `dtf-readrepo-postgres`, `dtf-eventbus-postgres`, `messages-tests`, `messages-api` |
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

# Dry-run: service renaming (docs/service-naming-plan.md)

The working tree was modified.

## Rules

| Rule | Files | Replacements |
|---|---|---|
| `crate snake chat_domain_services -> messages_domain_services` | 11 | 12 |
| `crate snake chat_domain -> messages_domain` | 29 | 39 |
| `crate snake chat_internal_contracts -> messages_internal_contracts` | 12 | 13 |
| `crate snake chat_application -> messages_application` | 21 | 21 |
| `crate snake chat_storage -> messages_storage` | 17 | 17 |
| `crate snake chat_api -> messages_api` | 16 | 18 |
| `crate snake chat_tests -> messages_tests` | 1 | 1 |
| `crate kebab chat-domain-services -> messages-domain-services` | 17 | 38 |
| `crate kebab chat-domain -> messages-domain` | 17 | 50 |
| `crate kebab chat-internal-contracts -> messages-internal-contracts` | 10 | 19 |
| `crate kebab chat-application -> messages-application` | 14 | 27 |
| `crate kebab chat-storage -> messages-storage` | 17 | 33 |
| `crate kebab chat-api -> messages-api` | 19 | 71 |
| `crate kebab chat-tests -> messages-tests` | 11 | 30 |
| `identity "chat-messages"` | 5 | 8 |
| `identity "chat-agents"` | 8 | 14 |
| `identity "chat-access"` | 3 | 5 |
| `identity "chat-board"` | 1 | 2 |
| `identity (?m)^name:\s*chat-messages\s*$` | 1 | 1 |
| `identity (?m)^name:\s*chat-agents\s*$` | 1 | 1 |
| `identity (?m)^name:\s*chat-accesscontrol\s*$` | 1 | 1 |
| `identity (?m)^name:\s*chat-board\s*$` | 1 | 1 |
| `identity service:\s*chat-messages,\s*job:\s*chat\b` | 1 | 1 |
| `identity service:\s*chat-agents,\s*job:\s*chat\b` | 1 | 1 |
| `identity service:\s*chat-accesscontrol,\s*job:\s*chat\b` | 1 | 1 |
| `identity service:\s*chat-board,\s*job:\s*chat\b` | 1 | 1 |
| `identity http://chat-accesscontrol:8092/` | 3 | 3 |
| `metric chat_sse_events_sent_total` | 7 | 10 |
| `metric chat_process_cpu_time_seconds_total` | 3 | 4 |
| `metric chat_process_memory_working_set_bytes` | 3 | 4 |
| `metric chat_service_info (per service: messages/agents/access_control)` | 7 | 8 |
| `bare service names in docs and tools (exinfra roles, deploy, compose, plan excluded)` | 8 | 9 |

## Files that would change (102)

- `.github/workflows/ci.yml` — 5 line(s)
- `Cargo.lock` — 25 line(s)
- `Cargo.toml` — 7 line(s)
- `DOTNET_TO_RUST_MIGRATION.md` — 1 line(s)
- `Dockerfile` — 3 line(s)
- `README.md` — 22 line(s)
- `crates/messages-api/Cargo.toml` — 5 line(s)
- `crates/messages-api/src/budget_cqrs.rs` — 4 line(s)
- `crates/messages-api/src/controllers/messages.rs` — 2 line(s)
- `crates/messages-api/src/controllers/mod.rs` — 1 line(s)
- `crates/messages-api/src/lib.rs` — 4 line(s)
- `crates/messages-api/src/main.rs` — 4 line(s)
- `crates/messages-api/src/metrics.rs` — 7 line(s)
- `crates/messages-api/src/notifications.rs` — 1 line(s)
- `crates/messages-api/src/replica_query.rs` — 2 line(s)
- `crates/messages-api/tests/auth_parity.rs` — 2 line(s)
- `crates/messages-api/tests/budget_auth.rs` — 2 line(s)
- `crates/messages-api/tests/budget_cqrs.rs` — 5 line(s)
- `crates/messages-api/tests/correlation.rs` — 1 line(s)
- `crates/messages-api/tests/health_routes.rs` — 1 line(s)
- `crates/messages-api/tests/http_api.rs` — 1 line(s)
- `crates/messages-api/tests/metrics_parity.rs` — 6 line(s)
- `crates/messages-api/tests/notifications.rs` — 2 line(s)
- `crates/messages-api/tests/projection_parity.rs` — 1 line(s)
- `crates/messages-api/tests/replica_query.rs` — 1 line(s)
- `crates/messages-api/tests/scan_secrets.rs` — 1 line(s)
- `crates/messages-api/tests/text_integrity.rs` — 1 line(s)
- `crates/messages-application/Cargo.toml` — 4 line(s)
- `crates/messages-application/src/authorize.rs` — 1 line(s)
- `crates/messages-application/src/commands.rs` — 5 line(s)
- `crates/messages-application/src/queries.rs` — 1 line(s)
- `crates/messages-application/src/scan_secrets.rs` — 1 line(s)
- `crates/messages-domain-services/Cargo.toml` — 2 line(s)
- `crates/messages-domain-services/src/aggregate_provider.rs` — 1 line(s)
- `crates/messages-domain-services/src/bus_adapter.rs` — 3 line(s)
- `crates/messages-domain-services/src/notifier.rs` — 1 line(s)
- `crates/messages-domain-services/src/registry.rs` — 1 line(s)
- `crates/messages-domain-services/tests/aggregate_provider_mode.rs` — 2 line(s)
- `crates/messages-domain-services/tests/serialization_compat.rs` — 2 line(s)
- `crates/messages-domain/Cargo.toml` — 1 line(s)
- `crates/messages-domain/tests/architecture.rs` — 4 line(s)
- `crates/messages-domain/tests/domain_lifecycle.rs` — 1 line(s)
- `crates/messages-domain/tests/message_validation.rs` — 2 line(s)
- `crates/messages-domain/tests/parity_contract.rs` — 1 line(s)
- `crates/messages-domain/tests/versioning.rs` — 1 line(s)
- `crates/messages-internal-contracts/Cargo.toml` — 2 line(s)
- `crates/messages-internal-contracts/src/lib.rs` — 3 line(s)
- `crates/messages-internal-contracts/tests/deterministic_id.rs` — 1 line(s)
- `crates/messages-storage/Cargo.toml` — 5 line(s)
- `crates/messages-storage/src/access_grpc.rs` — 1 line(s)
- `crates/messages-storage/src/access_http.rs` — 2 line(s)
- `crates/messages-storage/src/in_memory.rs` — 3 line(s)
- `crates/messages-storage/src/integration_log.rs` — 4 line(s)
- `crates/messages-storage/src/postgres_diagnostics.rs` — 1 line(s)
- `crates/messages-storage/src/postgres_event_store.rs` — 2 line(s)
- `crates/messages-storage/src/postgres_projection.rs` — 3 line(s)
- `crates/messages-storage/src/postgres_read.rs` — 3 line(s)
- `crates/messages-storage/src/projection.rs` — 3 line(s)
- `crates/messages-tests/Cargo.toml` — 6 line(s)
- `crates/messages-tests/tests/dotnet_event_store_compat.rs` — 3 line(s)
- `crates/messages-tests/tests/dotnet_kafka_compat.rs` — 2 line(s)
- `crates/messages-tests/tests/full_lifecycle.rs` — 4 line(s)
- `crates/messages-tests/tests/inbox_cursor.rs` — 3 line(s)
- `crates/messages-tests/tests/migrations.rs` — 9 line(s)
- `crates/messages-tests/tests/postgres_lifecycle.rs` — 4 line(s)
- `crates/messages-tests/tests/projection_order.rs` — 4 line(s)
- `crates/messages-tests/tests/projection_parity.rs` — 4 line(s)
- `docs/Discovery/AccessControl/04-query-api.md` — 1 line(s)
- `docs/Discovery/AccessControl/implementation-status.md` — 1 line(s)
- `docs/Discovery/Agents/04-query-api.md` — 1 line(s)
- `docs/Discovery/Agents/DEPLOYMENT.md` — 1 line(s)
- `docs/Discovery/Agents/ROLLBACK.md` — 1 line(s)
- `docs/Discovery/Agents/golden/differential-results.json` — 2 line(s)
- `docs/Discovery/Agents/golden/test-parity-differential.json` — 2 line(s)
- `docs/Discovery/Agents/implementation-status.md` — 2 line(s)
- `docs/Discovery/Agents/test-case-parity.md` — 1 line(s)
- `docs/Discovery/Agents/traceability.md` — 1 line(s)
- `docs/Discovery/Messages/auth-parity-production-bugs.md` — 1 line(s)
- `docs/Discovery/Messages/test-case-parity-domain.md` — 29 line(s)
- `docs/Discovery/Messages/test-case-parity-legacy.md` — 22 line(s)
- `docs/Discovery/legacy-consumer-inventory.md` — 9 line(s)
- `docs/architecture.md` — 8 line(s)
- `docs/dotnet-compatibility.md` — 2 line(s)
- `docs/final-verification.md` — 1 line(s)
- `docs/implementation-status.md` — 6 line(s)
- `services/access-control/Cargo.lock` — 21 line(s)
- `services/access-control/crates/access-control-api/src/metrics.rs` — 3 line(s)
- `services/access-control/crates/access-control-tests/Cargo.toml` — 2 line(s)
- `services/access-control/crates/access-control-tests/tests/http_api.rs` — 1 line(s)
- `services/access-control/crates/access-control-tests/tests/legacy_authorization_parity.rs` — 2 line(s)
- `services/access-control/exinfra.yaml` — 2 line(s)
- `services/agents/crates/agents-api/src/metrics.rs` — 3 line(s)
- `services/agents/crates/agents-tests/tests/http_api.rs` — 3 line(s)
- `services/agents/exinfra.yaml` — 2 line(s)
- `services/board/exinfra.yaml` — 2 line(s)
- `services/messages/Dockerfile` — 3 line(s)
- `services/messages/exinfra.yaml` — 3 line(s)
- `tools/check_grpc_failclosed.py` — 1 line(s)
- `tools/compare_agents.py` — 3 line(s)
- `tools/compare_messages.py` — 3 line(s)
- `tools/run_cqrs_fixture.py` — 3 line(s)
- `tools/service_rename_dry_run.py` — 31 line(s)

## Directory renames (manual, 7)

- `crates/chat-domain` -> `crates/messages-domain`
- `crates/chat-domain-services` -> `crates/messages-domain-services`
- `crates/chat-internal-contracts` -> `crates/messages-internal-contracts`
- `crates/chat-application` -> `crates/messages-application`
- `crates/chat-storage` -> `crates/messages-storage`
- `crates/chat-api` -> `crates/messages-api`
- `crates/chat-tests` -> `crates/messages-tests`

## Remaining `chat-`/`chat_` tokens not covered by rules (stay unchanged by decision)

- `.github/workflows/access-control.yml`: `chat_dev`
- `.github/workflows/agents.yml`: `chat-agents`, `chat_dev`
- `.github/workflows/board.yml`: `chat-board`, `chat_dev`
- `.github/workflows/ci.yml`: `chat-cqrs-pg`, `chat-messages`, `chat-rust`, `chat_dev`
- `README.md`: `chat-product`, `chat-role`
- `crates/messages-api/src/controllers/messages.rs`: `chat_perf`
- `crates/messages-api/src/identity.rs`: `chat-product`, `chat-role`
- `crates/messages-api/src/metrics.rs`: `chat_service_info`
- `crates/messages-api/tests/auth_parity.rs`: `chat-msg`, `chat_inbox`, `chat_service_info`, `chat_view`
- `crates/messages-api/tests/budget_auth.rs`: `chat-product`, `chat-role`
- `crates/messages-api/tests/budget_cqrs.rs`: `chat_service_info`
- `crates/messages-api/tests/http_api.rs`: `chat-product`, `chat-role`, `chat_perf`
- `crates/messages-api/tests/metrics_parity.rs`: `chat_service_info`
- `crates/messages-api/tests/projection_parity.rs`: `chat_inbox`
- `crates/messages-domain-services/src/lib.rs`: `chat_value_object_registry`, `chat_value_object_serializer`
- `crates/messages-domain-services/src/registry.rs`: `chat_value_object_registry`, `chat_value_object_serializer`
- `crates/messages-domain-services/tests/serialization_compat.rs`: `chat-vo-envelope`, `chat_value_object_serializer`
- `crates/messages-storage/src/integration_log.rs`: `chat_value_object_serializer`
- `crates/messages-storage/src/postgres_diagnostics.rs`: `chat_perf`
- `crates/messages-storage/src/postgres_event_store.rs`: `chat_value_object_serializer`
- `crates/messages-tests/tests/dotnet_event_store_compat.rs`: `chat-vo-envelope`
- `crates/messages-tests/tests/dotnet_kafka_compat.rs`: `chat_value_object_serializer`
- `crates/messages-tests/tests/migrations.rs`: `chat_migration_`
- `crates/messages-tests/tests/projection_parity.rs`: `chat_do`, `chat_id`, `chat_message_does_not_appear_in_xdiary_scenario`, `chat_only`, `chat_product`, `chat_read`
- `deploy/cqrs/command.yaml`: `chat-messages`
- `deploy/cqrs/query.yaml`: `chat-messages`
- `docker-compose.budget-cqrs.yml`: `chat-bcqrs-pg`, `chat_dev`, `chat_messages`
- `docker-compose.single.yml`: `chat-rust-pg`, `chat_dev`
- `docs/Discovery/Agents/golden/differential-results.json`: `chat-agents-label`
- `docs/Discovery/Agents/golden/http-results.json`: `chat-agents`
- `docs/Discovery/Agents/golden/test-parity-differential.json`: `chat-agents-label`
- `docs/Discovery/Agents/golden/test-parity-results.json`: `chat-agents`, `chat_service_info`
- `docs/Discovery/Messages/test-case-parity-legacy.md`: `chat-msg`
- `docs/Discovery/legacy-consumer-inventory.md`: `chat-api`, `chat-app`, `chat-cqrs-app`, `chat-cqrs-db`, `chat-delivery`, `chat-rust-bcqrs-k3s`, `chat-rust-k3s`, `chat_access`, `chat_agents`, `chat_messages`
- `docs/architecture.md`: `chat_value_object_registry`
- `docs/dotnet-compatibility.md`: `chat-vo-envelope`
- `services/access-control/crates/access-control-api/src/grpc.rs`: `chat_access_v1`
- `services/access-control/crates/access-control-tests/tests/grpc_api.rs`: `chat_access_v1`
- `services/access-control/exinfra.yaml`: `chat-accesscontrol`, `chat-accesscontrol-read`, `chat-connections`
- `services/agents/crates/agents-api/src/grpc.rs`: `chat_agents_v1`
- `services/agents/crates/agents-tests/tests/grpc_api.rs`: `chat_agents_v1`
- `services/agents/crates/agents-tests/tests/http_api.rs`: `chat-session`, `chat_service`
- `services/agents/crates/agents-tests/tests/legacy_authorization_parity.rs`: `chat-session`, `chat_role`
- `services/agents/exinfra.yaml`: `chat-agents`, `chat-agents-read`, `chat-connections`
- `services/board/crates/board-tests/tests/http_api.rs`: `chat_token`
- `services/board/exinfra.yaml`: `chat-board`, `chat-connections`
- `services/messages/exinfra.yaml`: `chat-connections`, `chat-messages`, `chat-messages-read`
- `tools/check_paths.py`: `chat-delivery`
- `tools/compare_agents.py`: `chat-agents`, `chat-agents-label`, `chat_service_info`
- `tools/compare_messages.py`: `chat-product`, `chat-role`
- `tools/service_rename_dry_run.py`: `chat-accesscontrol`, `chat-agents`, `chat-board`, `chat-messages`, `chat_service_info`


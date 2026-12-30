# Dry-run: Rust service names

Identifier candidates only. No source files were changed by this scan.
Historical receipts, legacy comparisons and local deployment image tags are outside the automatic rules.

| Before | After | Occurrences |
|---|---|---:|
| `chat-access` | `access-control` | 5 |
| `chat-accesscontrol` | `access-control` | 3 |
| `chat-agents` | `agents` | 13 |
| `chat-api` | `messages-api` | 85 |
| `chat-application` | `messages-application` | 32 |
| `chat-board` | `board` | 4 |
| `chat-domain` | `messages-domain` | 55 |
| `chat-domain-services` | `messages-domain-services` | 45 |
| `chat-internal-contracts` | `messages-internal-contracts` | 22 |
| `chat-messages` | `messages` | 10 |
| `chat-storage` | `messages-storage` | 42 |
| `chat-tests` | `messages-tests` | 39 |
| `chat_api` | `messages_api` | 18 |
| `chat_application` | `messages_application` | 21 |
| `chat_domain` | `messages_domain` | 38 |
| `chat_domain_services` | `messages_domain_services` | 11 |
| `chat_internal_contracts` | `messages_internal_contracts` | 13 |
| `chat_process_cpu_time_seconds_total` | `messages_process_cpu_time_seconds_total` | 3 |
| `chat_process_memory_working_set_bytes` | `messages_process_memory_working_set_bytes` | 3 |
| `chat_service_info` | `access_control_service_info` | 1 |
| `chat_service_info` | `agents_service_info` | 4 |
| `chat_service_info` | `messages_service_info` | 9 |
| `chat_sse_events_sent_total` | `messages_sse_events_sent_total` | 6 |
| `chat_storage` | `messages_storage` | 17 |
| `http://chat-accesscontrol:8092/` | `http://access-control:8092/` | 1 |
| `name: chat-accesscontrol` | `name: access-control` | 1 |
| `name: chat-agents` | `name: agents` | 1 |
| `name: chat-board` | `name: board` | 1 |
| `name: chat-messages` | `name: messages` | 1 |
| `service: chat-accesscontrol, job: chat` | `service: access-control, job: agents-communication` | 1 |
| `service: chat-agents, job: chat` | `service: agents, job: agents-communication` | 1 |
| `service: chat-board, job: chat` | `service: board, job: agents-communication` | 1 |
| `service: chat-messages, job: chat` | `service: messages, job: agents-communication` | 1 |

## Directory renames (7)

- `crates/chat-domain` -> `crates/messages-domain`
- `crates/chat-domain-services` -> `crates/messages-domain-services`
- `crates/chat-internal-contracts` -> `crates/messages-internal-contracts`
- `crates/chat-application` -> `crates/messages-application`
- `crates/chat-storage` -> `crates/messages-storage`
- `crates/chat-api` -> `crates/messages-api`
- `crates/chat-tests` -> `crates/messages-tests`

## Files with candidate replacements (97)

- `.github/workflows/agents.yml`: 211
- `.github/workflows/board.yml`: 186
- `.github/workflows/ci.yml`: 63, 65, 68, 72, 83, 152
- `Cargo.lock`: 190, 195, 196, 197, 198, 219, 223, 224, 225, 234, 244, 248, 258, 261, 270, 275, 276, 277, 278, 300, 303, 304, 305, 306, 307
- `Cargo.toml`: 4, 5, 6, 7, 8, 9, 10
- `DOTNET_TO_RUST_MIGRATION.md`: 14
- `Dockerfile`: 9, 16, 22
- `README.md`: 14, 19, 32, 49, 105, 116, 123, 143, 144, 148, 236, 251, 254, 258, 329, 330, 331, 332, 346, 347, 361
- `baseline.md`: 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 43, 44, 45, 46, 47, 48, 49, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121
- `crates/chat-api/Cargo.toml`: 2, 13, 14, 15, 16
- `crates/chat-api/src/budget_cqrs.rs`: 5, 6, 7, 8
- `crates/chat-api/src/controllers/messages.rs`: 12, 16
- `crates/chat-api/src/controllers/mod.rs`: 95
- `crates/chat-api/src/lib.rs`: 17, 18, 19, 20
- `crates/chat-api/src/main.rs`: 3, 7, 8, 16
- `crates/chat-api/src/metrics.rs`: 16, 17, 56, 60, 61, 68, 91, 96
- `crates/chat-api/src/notifications.rs`: 21
- `crates/chat-api/src/replica_query.rs`: 6, 7
- `crates/chat-api/tests/auth_parity.rs`: 12, 13, 285
- `crates/chat-api/tests/budget_auth.rs`: 18, 19
- `crates/chat-api/tests/budget_cqrs.rs`: 8, 508, 509, 512, 515, 516, 520
- `crates/chat-api/tests/correlation.rs`: 8
- `crates/chat-api/tests/health_routes.rs`: 5
- `crates/chat-api/tests/http_api.rs`: 11
- `crates/chat-api/tests/metrics_parity.rs`: 13, 14, 157, 163, 276, 279
- `crates/chat-api/tests/notifications.rs`: 6, 32
- `crates/chat-api/tests/projection_parity.rs`: 8
- `crates/chat-api/tests/replica_query.rs`: 10
- `crates/chat-api/tests/scan_secrets.rs`: 6
- `crates/chat-api/tests/text_integrity.rs`: 8
- `crates/chat-application/Cargo.toml`: 2, 11, 12, 13
- `crates/chat-application/src/authorize.rs`: 1
- `crates/chat-application/src/commands.rs`: 7, 8, 209, 258, 278
- `crates/chat-application/src/queries.rs`: 4
- `crates/chat-application/src/scan_secrets.rs`: 3
- `crates/chat-domain-services/Cargo.toml`: 2, 11
- `crates/chat-domain-services/src/aggregate_provider.rs`: 3
- `crates/chat-domain-services/src/bus_adapter.rs`: 3, 91, 149
- `crates/chat-domain-services/src/notifier.rs`: 3
- `crates/chat-domain-services/src/registry.rs`: 1
- `crates/chat-domain-services/tests/aggregate_provider_mode.rs`: 7, 8
- `crates/chat-domain-services/tests/serialization_compat.rs`: 1, 5
- `crates/chat-domain/Cargo.toml`: 2
- `crates/chat-domain/tests/architecture.rs`: 30, 31, 32, 33
- `crates/chat-domain/tests/domain_lifecycle.rs`: 1
- `crates/chat-domain/tests/message_validation.rs`: 1, 11
- `crates/chat-domain/tests/parity_contract.rs`: 1
- `crates/chat-domain/tests/versioning.rs`: 1
- `crates/chat-internal-contracts/Cargo.toml`: 2, 10
- `crates/chat-internal-contracts/src/lib.rs`: 37, 56, 72
- `crates/chat-internal-contracts/tests/deterministic_id.rs`: 1
- `crates/chat-storage/Cargo.toml`: 2, 11, 12, 13, 14
- `crates/chat-storage/src/access_grpc.rs`: 4
- `crates/chat-storage/src/access_http.rs`: 4, 62
- `crates/chat-storage/src/in_memory.rs`: 7, 8, 9
- `crates/chat-storage/src/integration_log.rs`: 15, 16, 376, 434
- `crates/chat-storage/src/postgres_diagnostics.rs`: 3
- `crates/chat-storage/src/postgres_event_store.rs`: 4, 5
- `crates/chat-storage/src/postgres_projection.rs`: 4, 5, 276
- `crates/chat-storage/src/postgres_read.rs`: 4, 5, 6
- `crates/chat-storage/src/projection.rs`: 1, 2, 6
- `crates/chat-tests/Cargo.toml`: 2, 10, 11, 12, 13, 14
- `crates/chat-tests/tests/dotnet_event_store_compat.rs`: 6, 7, 12
- `crates/chat-tests/tests/dotnet_kafka_compat.rs`: 1, 2
- `crates/chat-tests/tests/full_lifecycle.rs`: 3, 7, 8, 9
- `crates/chat-tests/tests/inbox_cursor.rs`: 1, 2, 3
- `crates/chat-tests/tests/migrations.rs`: 1, 2, 31, 50, 56, 62, 156, 165, 171
- `crates/chat-tests/tests/postgres_lifecycle.rs`: 3, 7, 8, 9
- `crates/chat-tests/tests/projection_order.rs`: 3, 4, 5, 6
- `crates/chat-tests/tests/projection_parity.rs`: 7, 8, 11, 12
- `docs/Discovery/AccessControl/04-query-api.md`: 22
- `docs/Discovery/Agents/04-query-api.md`: 59
- `docs/Discovery/Agents/DEPLOYMENT.md`: 14
- `docs/Discovery/Agents/ROLLBACK.md`: 18
- `docs/Discovery/Agents/test-case-parity.md`: 63
- `docs/Discovery/Agents/traceability.md`: 16
- `docs/Discovery/Messages/auth-parity-production-bugs.md`: 12
- `docs/Discovery/Messages/test-case-parity-domain.md`: 6, 7, 18, 292, 293, 294, 295, 296, 297, 298, 299, 300, 301, 302, 303, 304, 305, 306, 307, 317, 318, 319, 320, 321, 322, 324, 325, 327, 336
- `docs/Discovery/Messages/test-case-parity-legacy.md`: 7, 13, 15, 17, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 68, 353
- `docs/architecture.md`: 6, 7, 8, 9, 10, 11, 12, 15
- `docs/dotnet-compatibility.md`: 44, 47
- `docs/final-verification.md`: 41
- `docs/implementation-status.md`: 10, 14, 16, 17, 19, 25
- `services/access-control/Cargo.lock`: 108, 109, 310, 315, 316, 317, 318, 337, 341, 342, 343, 352, 362, 365, 373, 376, 384, 388, 389, 390, 391
- `services/access-control/crates/access-control-api/src/metrics.rs`: 21, 23, 24
- `services/access-control/crates/access-control-tests/Cargo.toml`: 16, 17
- `services/access-control/crates/access-control-tests/tests/http_api.rs`: 226
- `services/access-control/crates/access-control-tests/tests/legacy_authorization_parity.rs`: 16, 17
- `services/access-control/exinfra.yaml`: 4, 26
- `services/agents/crates/agents-api/src/metrics.rs`: 32, 34, 35
- `services/agents/crates/agents-tests/tests/http_api.rs`: 471, 476, 477
- `services/agents/exinfra.yaml`: 3, 24
- `services/board/exinfra.yaml`: 4, 23
- `services/messages/Dockerfile`: 13, 20, 26
- `services/messages/exinfra.yaml`: 5, 30, 32
- `tools/check_grpc_failclosed.py`: 36
- `tools/run_cqrs_fixture.py`: 60, 195, 196

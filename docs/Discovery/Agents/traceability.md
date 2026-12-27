# Agents — трассировка routes → application → aggregate/MV → tests

Источник — `Chat@af970ae`. В этой работе standalone `Agents.Domain.Tests` выполнен **21/21 PASS**, `Agents.IntegrationTests` выполнен **12/12 PASS** через прямой runner на PostgreSQL; обычный VSTest отдельно завершился до тестов с `Win32Exception(5)`. Это фактический baseline, не доказательство готовности Rust. «Rust acceptance» — planned identifiers, не существующие тесты. Legacy `Chat.Agents.Domain.Tests` имеет отличающийся missing-deregister oracle и не заменяет standalone suite.

| Route / binding | Application / aggregate | Persistence / read surface | Существующий oracle | Будущий Rust acceptance |
|---|---|---|---|---|
| `POST /agents/register` | `RegisterSessionHandler` → reservation → `Aggregate.RegisterSession` | DomainEvents → agents + registry_events/SSE; reservation | `AgentApiTests.Register_List_Resolve_Current_Deregister`, `CompositeRole_IsRejected_ByDomain`, `Session_BoundToAnotherIdentity_IsRejected_AndReservationReleased`; domain lifecycle; `RegistryEventsTests` | `register_open_status_reservation_pg` |
| `POST /agents/deregister` | `DeregisterSessionHandler` → `Aggregate.DeregisterSession` → Release | DomainEvents → agents + registry_events; reservation release | `AgentApiTests.Register_List_Resolve_Current_Deregister`; `Agents.Domain.Tests` Bound/Unbound/missing/Removed; `RegistryEventsTests` | `deregister_missing_unbound_removed_pg` |
| `POST /agents/remove` | `RemoveAgentHandler` → `Aggregate.RemoveAgent` → Release | DomainEvents → agents Removed; reservation release; **no registry event** | Domain `RemoveAgent_WhenBound...`, `AgentCommands_WhenRemoved...`; standalone HTTP auth matrix не покрыт | `remove_auth_removed_no_registry_pg` |
| `GET /agents/resolve` | `ResolveHandler` → `AgentViewMapper(includeSession=true)` | agents only; Removed filtered | `AgentApiTests` async WaitFor | `resolve_auth_async_removed_pg` |
| `GET /agents/current-session` | `CurrentSessionHandler` → `ToSessionView` | agents only; Bound required | `AgentApiTests`; REST часть `GrpcCurrentSessionTests` | `current_session_rest_auth_pg` |
| `GET /agents` | `ListByProductHandler` → mapper(includeSession=false) | agents non-Removed, Role order | `AgentApiTests`; public-list assertion `SessionBindingsTests` | `list_product_scope_without_access_manager_pg` |
| `GET /agents/session-bindings` | `SessionBindingsHandler` | agents Bound only | `SessionBindingsTests` required-auth/product/dev-bypass matrix | `session_bindings_exact_service_product_pg` |
| `GET /notifications/stream` | `RegistryEventLog.ReplayAfterAsync` + `RegistryEventHub` | registry_events → SSE | `RegistryStreamTests` live register; `RegistryEventsTests` log/no-op/rebind | `registry_sse_replay_live_dedup_recovery_pg` |
| `GET /hc` | Нет Application/aggregate | Нет DB readiness | `MetricsTests` health EnsureSuccess | `health_contract` |
| `GET /metrics` | OTel/Prometheus | Scrape, service=`chat-agents` | `MetricsTests` | `metrics_service_contract` |
| gRPC `AgentsQueryService/CurrentSession` | Тот же `CurrentSessionHandler`, что REST | agents only | `GrpcCurrentSessionTests`: REST parity, wire statuses, disabled/prod/fail-closed | `grpc_current_session_dev_only_auth` |

## Сквозные обязательные acceptance-цепочки

| Поток | Что должно быть доказано фактическим запуском на выделенной PostgreSQL |
|---|---|
| Register → durable → async query | 200 после DomainEvents; delayed 404/stale допустим; после catch-up Resolve/List/CurrentSession/SessionBindings согласованы; `incremental == clean Rebuild` |
| Reservation race | Два concurrent register одного SessionId на разные identity → ровно один success, другой 400 `session bound to another identity`; rollback восстанавливает PreviousSessionId; deregister/remove release |
| Correlation/Version | Persisted retry → тот же id без второй записи; token reuse с другим request следует baseline early lookup; Guid.Empty accepted; no-op token не persisted; Unix-ms/Previous+1/int64 golden |
| Deterministic identity/replay | `agent|Chat|@BE` → `76d34eb4-1cff-966e-26d1-01791c1a5258`; .NET Guid little-endian layout; .NET→Rust и Rust→.NET VO/Event Store replay |
| Registry crash-gap | Остановка после DomainEvents до registry append оставляет подтверждённый gap; correlation retry его сам не закрывает; отдельный recovery/resync не выдаётся за существующий механизм |
| SSE reconnect | No-cursor live-only, known/unknown cursor, 409→SessionBindings resync, replay+live duplicate по EventId, overflow, disconnect и отсутствие cross-process live fanout |
| Remove | `@EX`/non-`@EX`/anonymous/bypass statuses; Removed повторно 400 для всех commands; MV/reservation обновлены; registry removed event отсутствует |

## Явные пробелы существующих oracle

Нет standalone HTTP tests для Remove, Removed/deregister status matrix, Guid.Empty/token fingerprint/no-op token, SSE replay/live dedup/crash-gap/overflow, open anonymous/cross-role registry Role, gRPC product mismatch и deterministic Guid golden. Их нельзя считать покрытыми по аналогии; они вынесены в planned acceptance выше.

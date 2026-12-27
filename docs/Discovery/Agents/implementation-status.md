# Agents — статус AG-03/AG-04/AG-05

Реализован отдельный workspace `services/agents`: domain, domain-services, internal-contracts и tests. PostgreSQL/HTTP/gRPC ещё не реализованы.

- VO `AgentRoot`, `SessionBinding`, string-valued `AgentState`; persisted BC alias `IAgents`.
- `AgentAnemicModel` использует пустой SessionBinding для DTF diff и `binding() -> Option`, как фактический .NET null/Empty split.
- Register/rebind/same-session no-op, Deregister/missing/Unbound и terminal Removed перенесены с исходными reasons и Exception semantics.
- Strict role/product, case-sensitive identity, monotonic Version, i64::MAX failure и допуск Guid.Empty покрыты тестами.
- `agents-domain-services` содержит typed VO registry/serializer и storage-independent replay; PostgreSQL adapter будет добавлен в AG-04.
- `agents-internal-contracts` содержит точный .NET Guid(MD5) byte layout и API DTO с null omission.

## Доказательства

- 8 Domain tests + 4 golden/compat tests = **12 PASS**.
- .NET VO envelope round-trip и unknown alias rejection PASS.
- .NET full lifecycle replay → Rust Removed/null binding PASS.
- Rust Register/Deregister/Remove ChangedVO envelopes совпали с тремя .NET golden events.
- `agent|Chat|@BE` = `76d34eb4-1cff-966e-26d1-01791c1a5258`.
- Полные `fmt`, `clippy -D warnings`, `build`, `test` прошли для Agents, AccessControl и Messages.

Это Domain slice, не заявление storage/HTTP/SSE/gRPC или dev/prod готовности.

## PostgreSQL Storage AG-04

- Добавлен `agents-storage`: DTF Full Event Store repository/durable handler, `IAgents` replay и exact .NET Guid/VO JSON.
- `ReadModel.agents` повторяет фактические колонки, unique(Product,Role) и partial unique SessionId только Bound.
- Projection использует advisory lock, durable history через нужную Version и `existing.Version >= event.Version` no-op. Duplicate/out-of-order и `incremental == clean Rebuild` проверены.
- `agent_session_reservations` реализует baseline try_reserve/no-op/rebind/unique conflict/rollback/release; concurrent race даёт ровно одного владельца SessionId.
- `registry_events` имеет deterministic EventId, identity Sequence, idempotent append и product-filtered replay. Remove не создаёт registry event.
- Rebuild очищает только agents. Он не очищает reservations и не восстанавливает намеренно созданный DomainEvents→registry crash-gap.

## Доказательства AG-04

- 4 explicit PostgreSQL suites PASS: .NET rows/replay/Rebuild/stale versions, reservation race/rollback/release, registry idempotency/crash-gap и Rust durable write.
- Rust event сохранён в `golden/rust-event.json`; настоящий .NET `AgentEventSerializer.Rehydrate` восстановил `IAgents Bound session-a version=1000`.
- Unit/golden suites проверяют projection Bound/Unbound/Removed, non-bound session cleanup, registry factory subject/product rules и deterministic ids.
- Квитанция — `golden/storage-results.json`. HTTP/SSE/gRPC и внешняя приёмка ещё не реализованы.

## Application и HTTP AG-05

- Добавлены durable-first AggregateProvider, commands и queries; command completion включает Event Store + registry durable handler, но не ждёт async MV.
- Register использует ReadModel precheck + reservation, rollback на domain/infrastructure failure и correlation recovery. Deregister/Remove release reservation только после success.
- Реализованы register/deregister/remove, resolve/current-session/list/session-bindings, `/hc`, `/health`, `/metrics` и `agents-api` executable с портом 8080.
- JWT auth соответствует фактической route matrix; register/deregister остаются открытыми даже при invalid bearer.
- `DEPLOYMENT.md` фиксирует env, health, privacy и async consistency. SSE и gRPC пока отсутствуют намеренно.

## Доказательства AG-05

- 2 standalone PostgreSQL HTTP suites PASS; 4 storage suites повторно PASS после подключения durable registry append.
- Проверены retry/no-op token, concurrent session race, open commands, service product scopes, EX/bypass rules, Remove без registry event и chat-agents metrics.
- Квитанция — `golden/http-results.json`. Это не dev/prod приёмка.

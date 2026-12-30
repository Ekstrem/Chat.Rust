# Agents — статус AG-03/AG-04/AG-05/AG-06/AG-07/AG-08/AG-09

Реализован отдельный workspace `services/agents`: domain, domain-services, storage, application, HTTP/SSE/gRPC и tests. Ниже сохранены исторические этапы; актуальный итог — AG-TC и legacy parity в конце документа.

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
- Проверены retry/no-op token, concurrent session race, open commands, service product scopes, EX/bypass rules, Remove без registry event и метрики Agents.
- Квитанция — `golden/http-results.json`. Это не dev/prod приёмка.

## Registry Events и SSE AG-06

- Durable registry append публикует только новые записи в per-process bounded hub; idempotent retry не создаёт повторный live event.
- `/notifications/stream` реализует live/replay, GUID Last-Event-ID, global Sequence + product filter, unknown/malformed 409, no-cursor live-only и heartbeat.
- Подписка создаётся до replay, поэтому replay/live duplicate сохранён. Lagged receiver завершает поток; cross-hub/cross-process fanout отсутствует.
- SSE nullable поля и заголовки Content-Type/Cache-Control/Pragma соответствуют .NET. Remove не создаёт event.

## Доказательства AG-06

- 3 HTTP suites + 5 storage PostgreSQL suites PASS, включая фактическое чтение SSE Body frames.
- Отдельно доказаны replay/live duplicate и отсутствие publish при idempotent retry; hub unit проверяет lag и отсутствие меж-hub доставки.
- Квитанция — `golden/events-results.json`. gRPC и внешняя приёмка ещё не реализованы.

## Dev-only gRPC AG-07

- Точный `agents_query_v1.proto` скопирован без изменений; SHA-256 `d88e6990cbbba1f7e0010b8dd3eb7a61832fd7c29ac7a9bf832fda2988a31434`.
- Tonic `AgentsQueryService/CurrentSession` использует общий application query и int64 Unix ms.
- Отдельный localhost h2c listener включается только Development+GrpcPilot с required JWT и ключом. Небезопасный запуск fail-closed, Production/disabled endpoint отсутствует.
- Service bearer обязателен; agent=PermissionDenied, missing/invalid=Unauthenticated, missing session=NotFound. Product match не добавляется.

## Доказательства AG-07

- Реальный Tonic loopback test PASS: HTTP/gRPC SessionView parity, коды 0/5/16/7 и disabled 404 без grpc-status.
- 3 HTTP + 5 storage regression suites повторно PASS. Config unit проверяет Development-only и fail-closed auth.
- Квитанция — `golden/grpc-results.json`. Это не production gRPC и не внешняя приёмка.

## Resilience AG-08

- Четыре concurrent retry одного correlation token создают одну durable запись; concurrent rebind после retry сходится к одной активной session и совпадающей reservation.
- Parallel deregister/remove завершается терминальным Removed, без duplicate `(Id,Version)` и без активной reservation.
- Restart/Rebuild сохраняет Event Store, registry и reservation consistency. Closed pool не оставляет phantom rows, повтор после восстановления создаёт ровно одну запись.
- Сбой registry после durable save восстанавливается correlation lookup; retry/Rebuild не закрывают crash-gap автоматически.

## Доказательства AG-08

- 3 новых resilience PG tests PASS; полный regression — **12/12 PASS**: 3 resilience + 1 gRPC + 3 HTTP + 5 storage.
- Квитанция — `golden/resilience-results.json`. Локальные restart/failure injection не являются dev/prod испытанием.

## Parity и delivery AG-09

- Двухпроцессный .NET↔Rust differential — **42/42 cases PASS** по HTTP, SSE и gRPC; counts `DomainEvents|agents|reservations|registry_events = 6|3|2|5` совпали.
- CI run `52105571965`: Cargo/PG verify, differential и AMD64 OCI — все PASS.
- OCI независимо скачан и проверен: manifest `sha256:76a061e0723dd8d4707a50f3cf537b8864caae77cf5ba5f8d780170f15707673`, 20 слоёв, source `c088e1d998784f07cf58d376b36025d34010b1a7`.
- Dockerfile, env/rollback docs и single-writer runbook готовы. В квитанции AG-09 метка сервиса — `chat-agents`; после переименования — `agents`. HTTP port 8080, `/hc` + `/health`.
- Поимённый test audit: Domain **21/21 cases Mapped**, Missing=0; Integration **3/12 Mapped**, 9 Unreviewed с конкретными пробелами. TC-FULL не заявляется.

Квитанции: `golden/differential-results.json`, `golden/artifact-results.json`, `test-case-parity.md`. Dev/prod не менялся.

## Полный перенос исходных test cases AG-TC

- Поимённая матрица завершена: **33/33 covered** (21 Domain + 12 Integration) = 32 Mapped + 1 owner-approved exclusion.
- Missing = Unreviewed = Unexecuted = **0**. Exclusion относится только к .NET CLR `process_runtime_dotnet_gc`; фиктивная Rust GC metric не создаётся.
- Service/CPU/memory/HTTP metrics перенесены с реальными OS process values; CPU — counter, memory — gauge.
- Перенесены все HTTP/list/reservation/registry/SSE/SessionBindings и gRPC raw-wire/disabled/Production assertions, включая actual HTTP/2 trailers и grpc-status 0/5/16/7.
- Standalone regression расширен до **23/23 PG tests** (7 HTTP + 1 gRPC + 5 storage + 6 legacy authorization + 3 resilience + 1 session uniqueness), **42/42 differential**, полные Cargo gates Agents/AccessControl/Messages/Board PASS.

Машинные доказательства: `golden/test-parity-results.json`, `golden/test-parity-differential.json`, `test-case-parity.md`. Это Agents TC parity, не глобальный TC-FULL остальных сервисов.

## Legacy Chat.Agents.Domain TC-FULL

- Legacy .NET baseline **21/21 PASS**; поимённая матрица **21/21 Covered = 19 Mapped + 2 owner-approved CLR Assert.Same exclusions**, Missing/Unreviewed/Unexecuted=0.
- Owner decision: `CHAT_CONTRACT_MODE=split` по умолчанию сохраняет missing deregister 400/Exception; `legacy` возвращает 200/Success без DomainEvent и любых DomainEvents/registry/reservations/agents записей. Invalid/non-Unicode mode fail-closed.
- Два `Assert.Same` не эмулируются; Success/empty diff/Version/correlation assertions фактически выполнены. Domain **11/11**, targeted split+legacy PG **1/1**, общий regression **105/105 PASS**.
- Матрица и receipt: `legacy-test-case-parity.md`, `golden/legacy-test-parity-results.json`. Dev/prod и consumer cutover не выполнялись.

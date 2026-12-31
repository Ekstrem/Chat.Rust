# Agents — Query API, SSE, infrastructure и dev gRPC

DTO запросов строятся из `ReadModel.agents`, SSE — из `registry_events`. Запросы не воспроизводят Event Store. Проекция асинхронна: у отдельных запросов возможны временные 404 или прежние значения. Для полного снимка Rust проверяет согласованность с резервами.

## Три query routes `AgentsController`

| Route | Handler / response | Авторизация и статусы |
|---|---|---|
| `GET /agents/resolve?product&role` | `ResolveQuery/Handler` → `AgentView` | Bypass, service, LM или `@EX`; остальные authenticated — 403, без валидной identity — 401. 404 missing/Removed; 200 Unbound допустим |
| `GET /agents/current-session?product&role` | `CurrentSessionQuery/Handler` → `SessionView` | Только bypass/service; другие authenticated — 403, без валидной identity — 401. 404 missing/Unbound/Removed/неполная Bound row |
| `GET /agents?product=` | `ListByProductQuery/Handler` → `AgentView[]` | `Identity.CanUseProduct`; нет AccessManager/ReadAccess. 401 без валидной identity, 403 при product mismatch; пустой результат — 200 `[]`, не 404 |

Для non-nullable query parameters действует automatic `[ApiController]` model binding 400. Это не `AgentOperationResult`.

### DTO и фильтры

`AgentView`: `product`, `role`, `registered`, optional `sessionId`, optional `registeredAt`. Null-поля опускаются JSON serializer.

- Resolve включает sessionId только для Bound; Unbound имеет `registered=false`, без sessionId/registeredAt.
- List исключает Removed, сортирует по Role, скрывает sessionId, но **registeredAt у Bound остаётся**. Product filter применяется только для non-blank значения.
- CurrentSession/SessionView: `product`, `role`, `sessionId`, `registeredAt` (int64 Unix ms). Mapper требует `State=Bound`, non-blank SessionId и non-null RegisteredAt.
- Resolve и CurrentSession не проверяют target product против service/LM/`@EX` identity. List: service и LM могут любой/все products; обычный agent — только exact-case собственный product; `@EX` здесь специального права не имеет; bypass может всё. Blank product у service/LM/bypass означает список всех non-Removed products.

## `GET /agents/session-bindings?product=`

Service-only batch seed/resync активных привязок; handler возвращает `SessionView[]` только для Bound rows, без гарантированного порядка.

| Условие | Status |
|---|---|
| Нет/невалидный JWT, **даже при dev bypass** | 401 |
| Valid JWT, но не service; service без non-blank product claim | 403 |
| Service product claim != query product (Ordinal) | 403 |
| Missing/blank query product после valid service identity | 400 `product обязателен` |
| Совпадающий service product, согласованный снимок | 200, включая `[]` |
| Rust: снимок пока не подтверждён или хранилище недоступно | 503 без привязок; повторить GET, не выполнять регистрацию |

Это более строгое product rule, чем CurrentSession/gRPC/SSE. Публичный List sessionId не раскрывает; SessionBindings раскрывает только одну product scope.

После рестарта первый успешный ответ уже учитывает подтверждённые назначения, смены и снятия. В режиме одного писателя Rust ждёт согласованного снимка до 750 мс, не подменяя его частичным ответом. При 503 не очищать клиентский кэш по пустому телу. Роль в уведомлении v1 может обозначать инициатора, а не изменённую роль: обновлять привязки полным снимком продукта.

Если команда записана, но уведомление или освобождение резерва не подтверждено, снимок затронутого продукта возвращает **503 с пустым телом**, а не `200 []` и не прежнюю сессию. Даже успешный повтор POST с тем же токеном не подтверждает согласованность. При устойчивом 503 нужна [сверка перед запуском](ROLLBACK.md), а не перерегистрация.

## `GET /notifications/stream?product=`

Headers: optional `Last-Event-ID`; response 200 — `text/event-stream; charset=utf-8`, `Cache-Control: no-cache, no-store`, heartbeat `: heartbeat\n\n` каждые `Sse:HeartbeatMs` (default 15000).

| Условие | Status |
|---|---|
| Missing/blank product после допуска к route | 400 `product: обязателен` |
| Нет/невалидный JWT на защищённом route | Обычно 401 от общего middleware до endpoint |
| Authenticated agent с чужим product | 403; service и LM допускаются к любому product, bypass — ко всем |
| Malformed или неизвестный GUID `Last-Event-ID` | 409 `Last-Event-ID: resync required` |
| Успех | 200 long-lived SSE |

Frame: `id: <RegistryEventEntry.Id Guid>`, `event: chat.agent-registered.v1|chat.agent-deregistered.v1`, одна строка `data: <camelCase AgentRegistryEvent>`. Payload: `eventId`, `eventType`, `occurredAt`, `version`, `product`, `role`, optional `sessionId`, `registeredAt`, `correlationId`.

Без Last-Event-ID replay пуст — это live-only подключение, не snapshot. Для seed нужен SessionBindings. Cursor ищется глобально по Guid, внутренний порядок — `Sequence`; последующие rows фильтруются по product.

**Baseline gaps:** subscription создаётся до replay, поэтому одно событие может прийти в replay и live; endpoint не дедуплицирует. Hub in-process, bounded 256, переполнение закрывает subscriber. Remove не публикуется. Crash/recovery gaps описаны в [05-materialized-views.md](05-materialized-views.md).

## Проверки состояния и `/metrics`

- `GET /hc` → 200 body `ok`; anonymous допускается. Это liveness без PostgreSQL readiness check.
- В Rust `GET /health` → 200 `{"status":"ok"}` без обращения к БД. `GET /health/deep` проверяет `postgres_command` и `postgres_read` без токена: 200 `ok` или 503 `degraded`. Это доступность пулов, не проверка полноты SSE. При [отказе до открытия HTTP](STARTUP.md) недоступны оба маршрута.
- `GET /metrics` → анонимный Prometheus scrape. Rust отдаёт `agents_service_info{service="agents",service_name="agents"}`, длительность HTTP-запросов, процессорное время и память процесса. Метрики среды выполнения исходного сервиса и счётчик SSE сервиса Messages в этот набор не входят.

## Dev-only gRPC CurrentSession

Proto: package `chat.agents.v1`, service `AgentsQueryService`, unary `CurrentSession(CurrentSessionRequest) returns (SessionView)`; request `product`, `role`, response `product`, `role`, `session_id`, `registered_at`.

Endpoint существует только при `Environment=Development` + `GrpcPilot:Enabled=true`. Старт fail-closed, если `AuthMode != required` или signing key пуст. Defaults pilot listener: HTTP/1 `:8091`, isolated h2c loopback `:18091`. В Production/disabled route отсутствует; это не production API.

| Ситуация | gRPC status |
|---|---|
| Bound row найдена | `OK` (0), DTO совпадает с REST CurrentSession |
| Нет/невалидный JWT или identity без обязательных claims | `Unauthenticated` (16), `service JWT required` |
| Valid non-service identity | `PermissionDenied` (7), `kind=service required` |
| Missing/Unbound/Removed/incomplete Bound, включая пустые request strings после service auth | `NotFound` (5), `session not found` |

Service product claim с request product **не сравнивается**. Нет отдельного `InvalidArgument`. Endpoint вручную вызывает JWT authenticate и помечен `EndpointAuthenticationHandledMetadata`, поэтому выдаёт настоящий `grpc-status`, а не HTTP 401/403 вместо него.

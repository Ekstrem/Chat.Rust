# Agents — Bounded Context Canvas

> **Discovery baseline:** фактический standalone .NET `Chat@af970aeb3aaa2ea550213a4a21487460711341fb` (`main`, кратко `af970ae`). Источники: `src/Agents.Api`, `Agents.Application`, `Agents.Domain`, `Agents.Storage`, `Agents.InternalContracts`; для фактического auth-middleware также использован `Chat.Shared/Security`. `03-ddd/BC-Agents` — **draft**, при конфликте здесь и в [drift-register.md](drift-register.md) приоритет у кода. Это не статус готовности Rust.

## Назначение и граница

Agents хранит роль `(product, role)` и её текущую DSH-сессию: первый `RegisterSession` создаёт агента, повторная регистрация заменяет привязку, `DeregisterSession` оставляет роль без сессии, `RemoveAgent` делает роль терминально `Removed`. Контекст обслуживает resolve маршрутизации и выдачу session-id адаптеру push/wake.

Вне границы baseline: каталог/создание products, проверка существования DSH-сессии, JWT issuance, bootstrap/owner confirmation, права AccessControl, доставка сообщений и история всех прошлых привязок. Отдельной сущности «Команда» нет: product — внешний строковый ключ.

## Inbound — фактический инвентарь

| Группа | Routes / binding |
|---|---|
| `AgentsController`, ровно 6 | `POST /agents/register`, `POST /agents/deregister`, `POST /agents/remove`; `GET /agents/resolve`, `GET /agents/current-session`, `GET /agents?product=` |
| Дополнительный query | `GET /agents/session-bindings?product=` — service-only batch seed/resync |
| Durable notification stream | `GET /notifications/stream?product=` с optional `Last-Event-ID` |
| Инфраструктура | `GET /hc`, `GET /metrics` |
| Dev-only pilot | `chat.agents.v1.AgentsQueryService/CurrentSession` по `Agents.Api/Protos/agents_query_v1.proto`; отсутствует в Production и при выключенном `GrpcPilot:Enabled` |

Детали DTO/status: [03-command-api.md](03-command-api.md), [04-query-api.md](04-query-api.md). Других command/query routes, включая `ConfirmAgent`, в baseline нет.

## Auth и доверие

- JWT: HS256, `issuer=audience=chat`, lifetime с clock skew 30 секунд; claims `product`, `role`, `kind` (`agent` по умолчанию, `service` для machine caller).
- `POST /agents/register` и `/agents/deregister` открыты middleware даже при `AuthMode=required`: JWT не требуется; переданный bearer не служит доказательством self-registration. Остальные REST routes защищены; обычный отказ до controller — 401.
- Dev bypass существует, но не является production auth. Session-bindings специально не принимает bypass; gRPC pilot принудительно требует `AuthMode=required` и signing key.
- Нет обращения к AccessManager/ReadAccess. Product rules различаются по routes и зафиксированы в Query API и drift register.

## Outbound и данные

- PostgreSQL Full Event Sourcing: схема `Commands`, доменные записи `DomainEvents`; Read Store: схема `ReadModel`.
- InMemory EventBus внутри процесса: сначала durable Event Store + registry log, затем асинхронная MV-проекция. Command completion не ждёт MV.
- `registry_events` и SSE поставляют только `chat.agent-registered.v1` и `chat.agent-deregistered.v1`. Remove не имеет registry-события.
- Внешние потребители читают Resolve/CurrentSession/SessionBindings/SSE; standalone Agents сам не вызывает AccessControl для авторизации своих queries.

## Ubiquitous Language

| Термин | Фактический смысл |
|---|---|
| Agent / `AgentRoot` | Неизменная пара `Product`, `Role`; deterministic id от `"agent|Product|Role"` |
| `SessionBinding` | `SessionId` + `RegisteredAt` (Unix ms, равен resulting command Version) |
| `Unbound` | Нет активной привязки; либо пустой агрегат до первой регистрации, либо существующая роль после deregister |
| `Bound` | Ровно одна непустая активная sessionId |
| `Removed` | Терминальное состояние; все три операции над ним отклоняются |
| Reservation | Command-side строка в `agent_session_reservations`, не MV и не публичный DTO |
| Registry event | Отдельная durable запись для register/deregister и SSE, не то же самое, что DomainEvent |

`PendingBound`, `ConfirmAgent`, `bootstrapToken`, `binding` и JWT в response относятся только к draft `06-auth-requirements.md`, не к baseline.

## Версии и технология baseline

.NET 8; `AgentsBoundedContextDescription.MicroserviceVersion = 1`; SeedWorks `0.10.0`, CommandRepository.Postgres `0.4.0`, ReadRepository.Postgres `0.2.2`, EventBus.InMemory `0.2.0`. Registry event types и gRPC proto имеют самостоятельный суффикс `v1`. Command/event/projection Version — `int64` Unix ms по policy из [02-aggregate-design-canvas.md](02-aggregate-design-canvas.md), не порядковый номер `previous+1` в обычном случае.

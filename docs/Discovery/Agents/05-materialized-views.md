# Agents — Materialized Views и persistence

## Command Event Store

PostgreSQL schema `Commands`, Full Event Sourcing. `DomainEvents`: PK `(Id,Version)`, `CorrelationToken`, `BoundedContext`, `CommandName`, `SubjectName`, `ChangedValueObjectsJson jsonb`, `Result`, `CreatedAt`; миграция `20261201120000` делает `IX_DomainEvents_CorrelationToken` UNIQUE. `Snapshots` и `AggregateStates` созданы общей миграцией, но profile — FullEventSourcing.

`AgentDomainEventEntryFactory` сохраняет **resulting** `domainEvent.Command.Version`. VO aliases: `AgentRoot`, `SessionBinding`, `AgentState`. Replay упорядочивает по Version и применяет только присутствующие changed keys. `.NET DomainEvents` не содержит отдельного acted-on Version; при переносе в Rust нельзя выдумать его из stored row.

## ReadModel.agents — единственная query MV

| Колонка | Тип / назначение |
|---|---|
| `Id uuid` | PK; deterministic agent id |
| `Product varchar(64)`, `Role varchar(64)` | UNIQUE `(Product,Role)`; identity |
| `SessionId text null` | Только Bound; null для Unbound/Removed |
| `RegisteredAt bigint null` | Resulting command Version активной привязки |
| `State varchar(16)` | `Unbound`, `Bound`, `Removed` |
| `Version bigint` | Последняя применённая resulting event Version |

Indexes: PK Id, unique Product+Role, partial unique SessionId для non-null Bound. Draft-полей `registered bool` и `removed bool` физически нет: оба выводятся из State; Version добавлена для идемпотентности.

| Domain change | `AgentProjectionWriter.Build` |
|---|---|
| Register, новый/смена session | Root из diff или previous; State=Bound; SessionId/RegisteredAt из SessionBinding |
| Deregister | State=Unbound; SessionId/RegisteredAt=null |
| Remove | State=Removed; SessionId/RegisteredAt=null |
| Отсутствует Root/SessionBinding в diff | Сохранить previous, если State остаётся Bound; non-Bound всегда очищает binding |
| Duplicate/stale `existing.Version >= event.Version` | Skip |
| Новый агрегат с пустым diff | Skip |

Incremental `AgentEventHandler` и `AgentEventProjector` используют общий `Build`. Async ошибки projection логируются и проглатываются после durable success. Skip старого события не лечит пропущенный промежуточный Version; Rebuild projector зарегистрирован библиотеке, HTTP Rebuild route в Agents.Api не exposed. Для Rust acceptance нужен явный clean reset/cutover и deep equality всех rows, а не только count.

## ReadModel.agent_session_reservations — не MV

Command-side таблица с PK `(Product,Role)`, UNIQUE `(SessionId)`, `RegisteredAt bigint`. Обеспечивает атомарную глобальную уникальность активной session до aggregate/publish. Query handlers её не читают; DTO из неё не собираются. Подробный rollback/release protocol — [02-aggregate-design-canvas.md](02-aggregate-design-canvas.md).

## ReadModel.registry_events — durable SSE log

| Колонка | Правило |
|---|---|
| `Id uuid` | PK, детерминированный `AgentRegistryEvent.EventId`; SSE `id:` |
| `Sequence bigint identity` | UNIQUE; только порядок replay, не передаётся как SSE id |
| `Payload jsonb` | Новые записи — PascalCase для Npgsql; в SSE v1 остаётся camelCase |

`RegistryEventLog.get` (включая `Last-Event-ID` и повторный append) и `replay_after` читают и PascalCase .NET, и camelCase прежнего Rust. Курсор задаёт позицию в общем журнале. Из следующих записей SQL выбирает только точное совпадение `COALESCE("Payload"->>'Product', "Payload"->>'product')` с запрошенным продуктом, в порядке `Sequence`. Два написания одного поля в одной записи считаются ошибкой при десериализации.

Отдельное представление JSONB не меняет [SSE v1](04-query-api.md): и live, и replay используют тот же DTO из девяти полей. Конфликт по `Id` возвращает исходную запись без изменения `Payload` и `Sequence` и без повторной публикации. Миграции истории нет; [ограничение при откате](ROLLBACK.md) относится к уже существующим записям старого Rust.

Поддержаны только:

- `chat.agent-registered.v1`: SessionId/RegisteredAt заполнены; Version=OccurredAt=resulting command Version.
- `chat.agent-deregistered.v1`: SessionId/RegisteredAt=null; Role берётся из `Command.SubjectName`.

`AgentRemoved` в этот log не пишется. Повтор no-op не создаёт записей. `AppendAsync` сначала проверяет EventId, затем отдельно сохраняет row и публикует в локальный `RegistryEventHub`.

## Реальный durable/async порядок и crash-gaps

```text
Aggregate success with diff
  → AgentEventStoreHandler:
      1. save Commands.DomainEvents
      2. определить product и append ReadModel.registry_events
      3. publish в in-process Hub
  → completion может завершиться
  → AgentEventHandler запускает async agents projection
```

1. **Crash после (1), до (2):** DomainEvent есть, registry event отсутствует. Retry по CorrelationToken завершается ранним success и не вызывает handler, поэтому gap сам не чинится. Rebuild MV не перестраивает registry log.
2. **Crash после (2), до (3):** durable row есть, live subscriber событие пропускает; reconnect с последним известным Last-Event-ID может replay-нуть row.
3. **Deregister product lookup:** durable handler ищет product в async `agents` MV. Если предыдущая projection ещё не видна, registry deregister пропускается с warning; DomainEvent остаётся сохранённым.
4. **Open actor drift:** при повторном register Root отсутствует в diff; Role может быть взята из SubjectName actor, а не target. Anonymous/cross-role open command поэтому может дать пустую/чужую Role в registry payload. Existing tests bypass-actor этого не покрывают.
5. **Remove:** reservation освобождается и MV позже станет Removed, но SSE/registry tombstone отсутствует; только batch resync показывает исчезновение активной привязки.

## Replay/live dedup и delivery limits

- `ReplayAfterAsync(null/blank)` возвращает пустой список. Нет автоматического initial snapshot.
- Hub subscription создаётся до DB replay; пересечение replay/live не отфильтровывается по EventId. Клиентский dedup обязателен как acceptance-правило, но в baseline endpoint его нет.
- Slow subscriber: bounded channel 256 + `TryWrite`; при переполнении writer завершается. Восстановление — reconnect по Last-Event-ID и resync при 409.
- Hub локален процессу; нет меж-instance live fanout. Durable log не превращён в transactional outbox с DomainEvents.
- Известный cursor другого product технически принимается, затем replay фильтруется по requested product; отдельной cursor-product проверки нет.

## Обязательные будущие Rust checks (не существующий статус)

Golden .NET Guid/VO/JSONB, real-PG reservation races, token reuse/Guid.Empty/no-op token, duplicate/stale/out-of-order events, delayed/failed projection, clean incremental↔Rebuild, crash между DomainEvents/registry append, replay/live duplicate, overflow/reconnect, Remove без tombstone и двунаправленный .NET↔Rust replay на выделенной PostgreSQL.

# Agents — Aggregate Design Canvas

Baseline и ограничения источников — см. [01-bounded-context-canvas.md](01-bounded-context-canvas.md).

## Идентичность и состояние

Application вычисляет aggregate id как `DeterministicId.For("agent", product, role)`. Provider передаёт этот id в пустую модель; `Root` после создания неизменен и сравнивается `StringComparison.Ordinal`.

| Элемент | Содержимое / правило |
|---|---|
| `Root: AgentRoot` | `Product`, `Role`; оба non-blank; role соответствует `^@[A-Za-z][A-Za-z0-9_]*$` |
| `SessionBinding` | `SessionId`, `RegisteredAt`; присутствует только в `Bound` |
| `State: AgentState` | Строго `Unbound`, `Bound`, `Removed`; других состояний serializer не принимает |
| Metadata | `Id`, `Version`, `CommandName`, `SubjectName`, `CorrelationToken` |
| Changed VO aliases | `AgentRoot`, `SessionBinding`, `AgentState`; diff-ключи `Root`, `SessionBinding`, `State` |

Первый register, смена session и deregister/remove порождают diff, а не полный снимок: отсутствие ключа при replay означает «сохранить предыдущее значение».

## Lifecycle — фактические переходы

| Из | Операция | Результат | Domain event / version |
|---|---|---|---|
| Пустой `Unbound`, нет identity | валидный Register | `Bound` | Есть; первая запись |
| `Bound`, тот же sessionId | Register | `Bound`, no-op success | Нет; Version не меняется |
| `Bound`, другой sessionId | Register | `Bound`, старая связь заменена | Есть; изменён `SessionBinding` |
| Существующий `Unbound` | Register | `Bound` | Есть |
| `Bound` | Deregister | `Unbound`, binding=null | Есть |
| Существующий `Unbound` | Deregister | `Unbound`, no-op success | Нет; Version не меняется |
| Пустой агрегат без identity | Deregister | Domain Exception | Нет; HTTP 400, не no-op success |
| `Bound` или существующий `Unbound` | Remove | `Removed`, binding=null | Есть |
| Пустой агрегат без identity | Remove | Domain Exception (`Root` невалиден) | Нет; HTTP 400 |
| `Removed` | Register / Deregister / Remove | Domain Exception | Нет; HTTP 400 для каждого route |

Таким образом, draft-код 403 для register поверх Removed не соответствует факту: controller получает `Success=false` и возвращает 400. `PendingBound` и `ConfirmAgent` не реализованы.

## Операции и фактические события

| CommandName / метод | Логическое событие | Изменения для ES/projection/registry |
|---|---|---|
| `RegisterSession` → `Aggregate.RegisterSession` | SessionRegistered | `Root`/`SessionBinding`/`State` по diff; registry `chat.agent-registered.v1`, если удалось получить product |
| `DeregisterSession` → `Aggregate.DeregisterSession` | SessionDeregistered | `SessionBinding` empty VO + `State=Unbound`; registry `chat.agent-deregistered.v1`, если product найден в MV |
| `RemoveAgent` → `Aggregate.RemoveAgent` | AgentRemoved | `State=Removed`, binding очищен; DomainEvent и MV есть, registry event отсутствует |

В PostgreSQL нет отдельных CLR/event-name записей `SessionRegistered`: фактические поля — `CommandName`, `SubjectName`, `Version`, `CorrelationToken`, `ChangedValueObjectsJson`, `Result`.

## Инварианты

- **Identity:** Product/Role обязательны и неизменны; composite role (`@DO@DigiTFactory`), роль без `@`, whitespace и не-ASCII формат отклоняются общей причиной `product/role: обязательны; composite role not allowed`.
- **Binding:** `Bound` требует non-blank SessionId; `Unbound`/`Removed` требуют `SessionBinding=null`.
- **Terminal:** `NotRemovedValidator` запрещает все операции из `Removed`.
- **Глобальная уникальность session:** один SessionId нельзя активно связать с другой `(product, role)`, в том числе в другом product. Гарантия — reservation + PostgreSQL unique, не async ReadModel.

## Session reservation — command-side протокол

`RegisterSessionHandler` до aggregate operation:

1. Делает только быстрый precheck по `agents`: Bound row с тем же SessionId и другим id → failure `session bound to another identity`.
2. Вызывает `IAgentSessionRegistry.TryReserveAsync(product, role, sessionId)` в `ReadModel.agent_session_reservations`.
3. Таблица имеет **PK `(Product,Role)`** и **глобальный UNIQUE(SessionId)**. Новая пара вставляется; при смене session существующая row обновляется; тот же session — успешная reservation без update. SQLSTATE `23505` превращается в отказ 400.
4. Domain failure откатывает reservation: восстанавливает `PreviousSessionId` либо удаляет новую row. Completion exception сначала проверяет сохранённый CorrelationToken; если событие сохранено — success, иначе rollback + rethrow.
5. Успешные Deregister/Remove вызывают `ReleaseAsync`; Remove не публикует registry event.

`RegisteredAt` reservation — отдельный `UtcNow` операционный timestamp, он не заменяет доменный `SessionBinding.RegisteredAt`. Partial unique index `agents(SessionId) WHERE SessionId IS NOT NULL AND State='Bound'` — дополнительная страховка проекции.

## Deterministic Guid — обязательный .NET byte layout

`DeterministicId.For(parts)` = UTF-8 байты `string.Join("|", parts)` → MD5 (16 bytes) → **`new Guid(hash)`**. Это не RFC UUIDv3/v5 и не big-endian parse MD5 hex. .NET читает первые три поля little-endian:

```text
Data1 = little_endian(hash[ 0.. 4])
Data2 = little_endian(hash[ 4.. 6])
Data3 = little_endian(hash[ 6.. 8])
Data4 = hash[8..16] без перестановки
```

Golden:

| Payload | MD5 hex | .NET Guid `D` |
|---|---|---|
| `agent|Chat|@BE` | `b44ed376ff1c6e9626d101791c1a5258` | `76d34eb4-1cff-966e-26d1-01791c1a5258` |
| `agent|XDiary|@DO` | `f09ab40699d2881257c835c8d2bfdd04` | `06b49af0-d299-1288-57c8-35c8d2bfdd04` |

Регистрационные EventId используют тот же алгоритм над `eventType|agentId.ToString("N")|command.Version`. Case/Unicode product и role не нормализуются.

## Correlation idempotency и Version

- Handler сначала ищет `DomainEvents` по CorrelationToken. Найденная запись возвращает `Ok(existing.Id)` **без проверки route, Product/Role/SessionId fingerprint**. UNIQUE(CorrelationToken) глобален для Agents Event Store; повтор после completion failure использует тот же lookup.
- Отсутствующий JSON `correlationToken` десериализуется в `Guid.Empty`; отдельной 400-валидации нет. Empty token тоже участвует в lookup/unique index.
- No-op с пустым ChangedVO не публикуется и **не сохраняет token**. Поэтому повтор no-op успешен, но token не резервирует операцию и позднее может быть использован другой командой.
- HTTP DTO Version не принимает. Application ставит `requested=UtcNow Unix ms`; `resulting=max(requested, previous+1)`. При ручной внутренней подаче non-monotonic Version добавляется warning. `RegisteredAt`, DomainEvents.Version, MV.Version и registry Version/OccurredAt получают resulting Version.
- Обычная Version не равна event count. При `previous=long.MaxValue` aggregate не может вычислить `previous+1` и бросает `InvalidOperationException`; это не business 400.

## Асинхронная граница

No-op и Domain Exception завершаются без публикации. Success с diff ждёт durable Event Store/registry handler, но projection `AgentEventHandler.OnNext` запускается fire-and-forget. Следовательно, HTTP 200 не гарантирует свежие Resolve/List/CurrentSession/SessionBindings. Rust acceptance обязан проверить задержку, recovery и `incremental == clean Rebuild`, а не скрыть её синхронным ответом.

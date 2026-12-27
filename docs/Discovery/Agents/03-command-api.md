# Agents — Command API baseline

Все три command routes принадлежат `AgentsController`; JSON — camelCase. Отдельного `/api/command` prefix в baseline нет.

## Routes и статусы

| Route | Request | Успех | Фактические отказы |
|---|---|---|---|
| `POST /agents/register` | `correlationToken`, `product`, `role`, `sessionId` | 200 `AgentOperationResult`; первый/новый/no-op register | 400 malformed/model binding или domain/application failure, включая Removed и session conflict |
| `POST /agents/deregister` | `correlationToken`, `product`, `role` | 200 после Bound→Unbound и для уже Unbound | 400 malformed/model binding, пустой/несуществующий агент, невалидная identity, Removed |
| `POST /agents/remove` | `correlationToken`, `product`, `role` | 200 Bound/Unbound→Removed | 401 без/с невалидным JWT в required; 403 валидный не-`@EX`; 400 domain failure, включая missing и повторный Remove |

Открытые register/deregister не возвращают 401 только из-за отсутствия или невалидности bearer: middleware явно пропускает эти два path. Они также не проверяют `claim == target`. Valid JWT может указать actor, отличный от target; anonymous actor имеет пустую роль. Это осознанно зафиксировано как baseline, а не рекомендация по безопасности.

## DTO

```json
{"correlationToken":"uuid","product":"Chat","role":"@BE","sessionId":"session-1"}
```

`sessionId` есть только у register. `Version` в HTTP request отсутствует. Пустые strings доходят до domain validators; `correlationToken` optional на практике: omitted/null JSON Guid → `Guid.Empty`, специальной ошибки нет.

Ответ:

```json
{"success":true,"agentId":"76d34eb4-1cff-966e-26d1-01791c1a5258","reasons":[]}
```

При business failure: `success=false`, `agentId=00000000-0000-0000-0000-000000000000`, непустые `reasons`; controller маппит его в 400. `AgentOperationResult` не содержит `token`, `tokenExpiresAt` или `binding`.

## RegisterSession

Цепочка: `RegisterSessionHandler` → correlation lookup → deterministic id → ReadModel precheck → reservation → replay aggregate → `CommandVersion.Resolve` → `Aggregate.RegisterSession` → durable completion → `AgentOperationResult`.

- 200 включает повтор той же `(agent, sessionId)` без нового события/version.
- 400 включает blank product/role/sessionId, нарушение role regex, изменение immutable identity, `session bound to another identity` и `agent: роль снята владельцем; состояние Removed терминально`.
- **Removed → 400, не 403.** Нет 201/PendingBound, ConfirmAgent, bootstrapToken или автоматической выдачи JWT.

## DeregisterSession

Цепочка использует тот же aggregate/provider и после успеха освобождает reservation.

- Bound→Unbound: 200 + DomainEvent + registry event, если durable handler смог определить product.
- Уже существующий Unbound: 200 no-op, reservation release вызывается, нового DomainEvent/registry event/token записи нет.
- Несуществующий `(product,role)`: **400**, поскольку standalone `Agents.Domain` валидирует пустой Root. Название unit-test `DeregisterSession_WhenAgentDoesNotExist_ShouldReturnNoOpSuccess` не меняет его assertion `DomainOperationResultEnum.Exception`.
- Removed: **400**, не 200/403/404.

## RemoveAgent

Доступ: trusted dev bypass либо authenticated role `@EX` (`OrdinalIgnoreCase`); product claim не сравнивается с target product. В required anonymous/invalid bearer отсекается middleware с 401; другой authenticated actor получает 403 до handler.

Успешная операция сохраняет DomainEvent, освобождает reservation и асинхронно переводит MV в Removed. Повторный Remove, Remove несуществующего агента и blank identity → 400. Registry `chat.agent-removed.*` не существует и не создаётся.

## Идемпотентность и версии

- Success retry по сохранённому CorrelationToken возвращает id уже существующего aggregate до проверки нового request. Это не request-fingerprint idempotency: reuse token с другими параметрами не различается.
- `Guid.Empty` принят baseline; первая реальная запись с ним занимает глобальный unique token. Последующая команда может вернуть success для ранее связанного aggregate.
- No-op token не сохраняется. Нельзя обещать exactly-once по одному HTTP 200 или по наличию unique index.
- Version серверная: Unix ms, повышенная до `previous+1` при необходимости. Warning попадает в `reasons` для внутренне запрошенной non-monotonic версии; HTTP caller её задать не может.
- 200 означает durable completion для изменяющей операции, не async MV freshness. Ошибка durable до сохранения токена не превращается в business 400.

Полный список drift — [drift-register.md](drift-register.md); связь с tests — [traceability.md](traceability.md).

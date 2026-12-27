# AccessControl — Bounded Context Canvas

**Baseline:** `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`. Это описание фактического standalone `AccessControl.Api`, а не утверждение, что draft-канвасы Chat полностью реализованы.

## Назначение и граница

AccessControl хранит права субъекта `(product, role)` и вычисляет verdict до записи/чтения Messages. Отвечает за grant/revoke на запись и чтение, временные делегации темы, менеджеров и throttle. Не отвечает за JWT issuance, сессии агентов, существование темы/агента или хранение сообщений.

## Inbound

- 7 командных HTTP routes: grant/revoke write/read, delegate/revoke topic, set managers.
- 4 query routes: rights, delegations, can-write, can-read.
- `/hc` и `/metrics`.
- Новый server binding `chat.access.v1.AccessVerdicts` — только по отдельно закреплённому proto; исходный standalone .NET его не предоставляет.

## Outbound и зависимости

- PostgreSQL Event Store и Read Store; InMemory EventBus внутри процесса.
- `Messages.Api` вызывает HTTP `can-read`/`can-write` со static service token и timeout 10 секунд; ошибка/non-2xx/JSON error становится deny в Messages.
- Штатный Messages передаёт только `product`, `role`, `target`; topic/counters/now проверяются прямыми доверенными вызовами AccessControl.
- Standalone AccessControl не вызывает Agents и не проверяет существование агента или topic. Плановая связь `AccessControl → Agents` в коде baseline отсутствует.
- JWT проверяется локально: HS256, `iss=aud=chat`, claims `product`, `role`, `kind`.

## Ubiquitous Language

- **AgentAccess** — все права одного субъекта; identity неизменна case-insensitive.
- **AccessTarget** — `@роль@product` либо product-feed, с GrantedAt/ExpiresAt/RevokedAt/Throttle.
- **TopicDelegation** — временное право делегата на тему исходного делегатора.
- **Manager** — `@EX`, LM продукта субъекта или явная запись manager.
- **Verdict** — `allowed`, `reason`, optional `escalationRole`; policy deny — HTTP 200 после авторизации.

## Что не входит в перенос без отдельного решения

`/access/audit`, ExpireRight/ExpireDelegation, audit `expired`/`used`, реакция на AgentRemoved, PendingBound/ConfirmAgent, автоматический JWT issuance и новые Agents existence checks. Эти элементы нельзя добавить молча по draft-канвасу.

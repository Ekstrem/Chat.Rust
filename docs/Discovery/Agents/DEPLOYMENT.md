# Agents — локальный запуск и env-контракт

Текущий slice: Domain, PostgreSQL Storage, Application, HTTP и registry SSE. gRPC CurrentSession является следующим этапом и здесь не заявляется.

## Env

- `CHAT_POSTGRES_URL` — обязательный Command/Event Store DSN.
- `CHAT_READ_POSTGRES_URL` — Read Store DSN; без него используется Command DSN.
- `AuthMode=required|optional|bypass`; для required/optional нужен HS256 key минимум 32 UTF-8 bytes в `CHAT_JWT_SIGNING_KEY` или `Jwt__SigningKey`.
- `PORT=8080` по умолчанию.
- `Sse__HeartbeatMs` — heartbeat SSE, default 15000 ms.

`/hc` возвращает `ok`; `/health` возвращает `{"status":"ok"}`; `/metrics` содержит `service=chat-agents` и normalized route labels.

## Сохраняемые auth-особенности

- `register` и `deregister` открыты без JWT даже в required и не сверяют self-claim.
- `remove` — только @EX или trusted bypass.
- `resolve` — service/LM/@EX/bypass; `current-session` — любой service/bypass без product match.
- Обычный агент в list ограничен exact own product. SessionBindings требует service и exact product claim; bypass запрещён.

200 команды означает durable Event Store completion, но не мгновенную async projection. Registry append выполняется после Event Store save; crash-gap остаётся явным recovery-сценарием.

`/notifications/stream?product=...` использует GUID `Last-Event-ID`. Неизвестный/malformed cursor возвращает 409 и требует resync через SessionBindings. Без cursor история не replay-ится. Hub per-process и bounded: replay/live duplicates и отсутствие cross-replica live fanout сохранены как baseline, exactly-once не обещается.

Локальные тесты не являются dev/prod выкладкой. Для поставки также требуются AG-06…AG-09, OCI digest и rollback runbook.

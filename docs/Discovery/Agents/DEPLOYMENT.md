# Agents — локальный запуск и env-контракт

Текущий slice: Domain, PostgreSQL Storage, Application и HTTP. Registry SSE и gRPC CurrentSession являются следующими этапами и здесь не заявляются.

## Env

- `CHAT_POSTGRES_URL` — обязательный Command/Event Store DSN.
- `CHAT_READ_POSTGRES_URL` — Read Store DSN; без него используется Command DSN.
- `AuthMode=required|optional|bypass`; для required/optional нужен HS256 key минимум 32 UTF-8 bytes в `CHAT_JWT_SIGNING_KEY` или `Jwt__SigningKey`.
- `PORT=8080` по умолчанию.

`/hc` возвращает `ok`; `/health` возвращает `{"status":"ok"}`; `/metrics` содержит `service=chat-agents` и normalized route labels.

## Сохраняемые auth-особенности

- `register` и `deregister` открыты без JWT даже в required и не сверяют self-claim.
- `remove` — только @EX или trusted bypass.
- `resolve` — service/LM/@EX/bypass; `current-session` — любой service/bypass без product match.
- Обычный агент в list ограничен exact own product. SessionBindings требует service и exact product claim; bypass запрещён.

200 команды означает durable Event Store completion, но не мгновенную async projection. Registry append выполняется после Event Store save; crash-gap остаётся явным recovery-сценарием.

Локальные тесты не являются dev/prod выкладкой. Для поставки также требуются AG-06…AG-09, OCI digest и rollback runbook.

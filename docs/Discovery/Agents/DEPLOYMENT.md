# Agents — локальный запуск и env-контракт

Текущий slice: Domain, PostgreSQL Storage, Application, HTTP, registry SSE и dev-only gRPC CurrentSession.

## Env

- `CHAT_POSTGRES_URL` — обязательный Command/Event Store DSN.
- `CHAT_READ_POSTGRES_URL` — Read Store DSN; без него используется Command DSN.
- `AuthMode=required|optional|bypass`; для required/optional нужен HS256 key минимум 32 UTF-8 bytes в `CHAT_JWT_SIGNING_KEY` или `Jwt__SigningKey`.
- `PORT=8080` по умолчанию.
- `Sse__HeartbeatMs` — heartbeat SSE, default 15000 ms.
- `CHAT_CONTRACT_MODE=split|legacy` — default `split`: deregister несуществующего агента возвращает 400/Exception. `legacy` возвращает 200/Success без события и storage writes. Значение case-sensitive; отсутствующее = split, invalid/non-Unicode = fail-closed startup.

`/hc` возвращает `ok`; `/health` возвращает `{"status":"ok"}`; `/metrics` содержит `service=chat-agents` и normalized route labels.

## Сохраняемые auth-особенности

- `register` и `deregister` открыты без JWT даже в required и не сверяют self-claim.
- `remove` — только @EX или trusted bypass.
- `resolve` — service/LM/@EX/bypass; `current-session` — любой service/bypass без product match.
- Обычный агент в list ограничен exact own product. SessionBindings требует service и exact product claim; dev bypass без JWT возвращает 401.

200 команды означает durable Event Store completion, но не мгновенную async projection. Registry append выполняется после Event Store save; crash-gap остаётся явным recovery-сценарием.

`/notifications/stream?product=...` использует GUID `Last-Event-ID`. Неизвестный/malformed cursor возвращает 409 и требует resync через SessionBindings. Без cursor история не replay-ится. Hub per-process и bounded: replay/live duplicates и отсутствие cross-replica live fanout сохранены как baseline, exactly-once не обещается.

## Dev-only gRPC pilot

Для opt-in listener требуются `CHAT_ENVIRONMENT=Development` (или `ASPNETCORE_ENVIRONMENT`), `GrpcPilot__Enabled=true`, `AuthMode=required` и signing key. `GrpcPilot__Port=18091` по умолчанию, listener только `127.0.0.1` h2c. Небезопасный pilot не стартует. Production/disabled не создаёт endpoint; HTTP остаётся на порту 8080.

`chat.agents.v1.AgentsQueryService/CurrentSession` принимает только service JWT и использует тот же Read Model query, что REST. Product claim service не сравнивается с target product — это baseline scope, не production рекомендация.

## AMD64 OCI без выкладки

Из корня Chat.Rust с соседним pinned checkout DTF:

```bash
docker buildx build --platform linux/amd64 \
  --build-context dtf-libs=../DigiTFactory.Rust.Libraries \
  --file services/agents/Dockerfile \
  --label org.opencontainers.image.revision=<CHAT_RUST_SHA> \
  --label io.digitfactory.libraries.revision=53c806b236cda8874f72b644e75410f6c986dc13 \
  --output type=oci,dest=artifacts/agents-amd64.oci.tar .
python3 tools/verify_oci_image.py artifacts/agents-amd64.oci.tar \
  --revision <CHAT_RUST_SHA> \
  --dtf-revision 53c806b236cda8874f72b644e75410f6c986dc13 \
  --out artifacts/oci-receipt.json
```

Manifest/config/layout digest не заменяют registry digest или фактическую выкладку. Single-writer switching и rollback описаны в [ROLLBACK.md](ROLLBACK.md).

Локальные тесты не являются dev/prod выкладкой. Для поставки также требуются AG-06…AG-09, OCI digest и rollback runbook.

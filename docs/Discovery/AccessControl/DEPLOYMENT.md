# AccessControl — сборка и границы приёмки

## Воспроизводимые входы

- Chat.Rust: текущий reviewed Git SHA.
- DTF: `53c806b236cda8874f72b644e75410f6c986dc13`, опубликованный ref `mrd/dtf-53c806b-pinned`.
- Профиль: `AuthMode=required`, PostgreSQL Command/Read DSNs, HS256 signing key. Секреты не входят в образ или квитанции.

## AMD64 OCI без выкладки

Из корня Chat.Rust с соседним checkout DTF:

```bash
docker buildx build --platform linux/amd64 \
  --build-context dtf-libs=../DigiTFactory.Rust.Libraries \
  --file services/access-control/Dockerfile \
  --label org.opencontainers.image.revision=<CHAT_RUST_SHA> \
  --label io.digitfactory.libraries.revision=53c806b236cda8874f72b644e75410f6c986dc13 \
  --output type=oci,dest=artifacts/access-control-amd64.oci.tar .
python3 tools/verify_oci_image.py artifacts/access-control-amd64.oci.tar \
  --revision <CHAT_RUST_SHA> \
  --dtf-revision 53c806b236cda8874f72b644e75410f6c986dc13 \
  --out artifacts/oci-receipt.json
```

`manifestDigest` относится к image manifest, `configDigest` — к config/imageID, `layoutIndexDigest` — к OCI index. Ни один из них не заменяет digest загруженного registry-объекта или tar SHA.

## Запуск

Обязательны `CHAT_POSTGRES_URL`, `CHAT_READ_POSTGRES_URL` (может совпадать), `CHAT_JWT_SIGNING_KEY` и `AuthMode=required`. HTTP слушает `PORT=8080` по умолчанию. `/hc` и `/health` доступны для liveness. gRPC включается только отдельным `CHAT_ACCESS_CONTROL_GRPC_PORT` и принимает machine bearer `kind=service`.

Локальная smoke-последовательность:

1. `/hc` = 200; anonymous `/access/rights` = 401.
2. Через owner/LM выдать синтетический grant; повтор correlation token не создаёт дубль.
3. `can-write` совпадает по HTTP и gRPC. Deny/недоступный AccessControl не создаёт записей Messages.
4. Prometheus содержит нормализованные `http_route`, method, status, но не raw query, токены или payload.

## Границы rollback

Только single-writer, никакого dual-write в общий Event Store. Зафиксировать backup, drain in-flight, high-watermarks Version/Sequence/CorrelationToken и доказать `.NET ↔ Rust` replay до переключения. Schema только additive/backward-compatible; деструктивные EF `Down` запрещены. Любой auth/verdict diff, correlation conflict, duplicate/lost registry event или rebuild mismatch — rollback trigger.

CI-артефакт и локальные differential/E2E не являются dev/prod выкладкой. Внешняя приёмка требует отдельного полномочия и non-secret квитанции.

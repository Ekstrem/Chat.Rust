# AccessControl — статус AC-03/AC-04/AC-05/AC-06/AC-07/AC-08/AC-09/AC-10

## Проверено на текущем дереве

- Независимый bounded-context workspace: `services/access-control/Cargo.toml` с семью crates. Корневой Messages workspace не содержит AccessControl packages.
- Domain: 34 behavior tests и 5 serialization/marker tests. Application verdict: 4 tests. Integration golden/replay/projection: 6 tests. **Всего 49 новых tests, все PASS.**
- `.NET VO envelope → Rust deserialize → serialize` совпадает по ключам и JSON payload; numeric TopicKind сохраняется.
- Полный .NET DomainEvents `GrantWriteAccess → DelegateTopic → GrantReadAccess` восстановлен в AgentAccessAnemicModel. Incremental projection и clean rebuild совпадают; один DelegateTopic создаёт один audit row; пустой первый event не создаёт MV.
- Полные гейты для `services/access-control`: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo build --workspace --all-targets --locked --offline`, `cargo test --workspace --locked --offline` — PASS.
- Те же четыре команды для корневого Messages workspace — PASS; фактических изменений его manifest/lockfile нет.

## PostgreSQL AC-05

- Добавлены `PostgresAccessControlStore`, DTF Full Event Store, Read Store migrations и context-owned mappings `agent_access`/`delegation_audit`.
- Persisted context alias `IAccessControl` совпадает с фактическим .NET DomainEvent; Rust marker/package остаётся AccessControl.
- Проекция выполняется в одной транзакции с advisory lock per aggregate и `Version >=` идемпотентностью. Duplicate/out-of-order не откатывает Read Model. Audit-only loss восстанавливается из префикса durable Event Store без изменения более новой проекции.
- Три explicit PostgreSQL suites PASS: .NET rows rehydrate/project/Rebuild, duplicate/out-of-order + audit recovery, Rust write + stale-version conflict.
- Обратная проверка PASS: экспортированный Rust `DomainEventEntry` прочитан штатным .NET `AccessEventSerializer` (`@BE@Chat`, version=1000, target=@TE@Chat). Файл и воспроизводимый runner сохранены в `golden/` и `tools/AccessControlDotNetRead`.

## Осознанные ограничения и отличия

- `dtf-lints` в pinned DTF не имеет bin target, поэтому запуск workspace linter не заявлен. Структура проверена манифестами, отдельным workspace и Cargo gates.
- Reason strings записаны нормальным UTF-8 вместо воспроизведения mojibake исходного .NET. Это отдельная строка drift register, не скрытая parity-правка.
- Version i64::MAX возвращает непublishable domain Exception, а не .NET InvalidOperationException. Unicode lowercase против OrdinalIgnoreCase требует отдельных экзотических identity tests.

## Ещё не готово

## HTTP AC-06

- Application provider/commands/queries используют DTF repository и `AggregateCompletion`; durable EventStore handler подписан до Projection handler. Command success не выдаётся за завершённую проекцию.
- Реализованы все 11 HTTP routes, DTO/defaults/errors, numeric TopicKind, JWT self/service/LM/EX/manager, `/hc` и нормализованные метрики без субъектов и query в labels.
- Два standalone PostgreSQL HTTP suites PASS: auth/grant/revoke/correlation retry/throttle/read-write и delegation/managers/AC2. Async Read Model проверяется ожиданием конкретного результата, не предположением мгновенной проекции.
- `access-control-api` собран как executable. Проверка использует in-process Axum Router; отдельный TCP process smoke пока не заявляется.

## Ещё не готово

## gRPC AC-07

- Добавлен Tonic `chat.access.v1.AccessVerdicts` по точному proto; Git blob `6ab8f3c64a3dde53f9f8128e136004b8502f9a9b` подтверждён.
- Один `AccessControlServices` используется HTTP и gRPC. Machine bearer обязателен и ограничен `kind=service`; non-service/missing identity — UNAUTHENTICATED, unknown/unspecified optional enum — INVALID_ARGUMENT, storage failure — UNAVAILABLE без деталей.
- Decoding limit 16 KiB и server timeout 10s. gRPC listener opt-in через `CHAT_ACCESS_CONTROL_GRPC_PORT`, HTTP не изменён.
- Реальный loopback Tonic client/server test на PostgreSQL PASS: HTTP/gRPC allow/reason parity, missing/non-service identity и invalid enum.

## Ещё не готово

## Двухпроцессный .NET↔Rust differential AC-08

- Реальные `AccessControl.Api.dll` и `access-control-api.exe` запущены на разных loopback ports и изолированных PostgreSQL fixtures.
- Все 22 HTTP scenarios совпали: 11 routes, 401/403/404, grant/revoke read/write, correlation retry, throttle, delegation/AC2, managers и async revoke.
- Итоговые счётчики совпали: `DomainEvents=8`, `agent_access=1`, `delegation_audit=2` у обеих реализаций.
- Во время сверки исправлены реальные HTTP-отличия Rust: добавлены RFC 9110 ProblemDetails для 403/404 с `application/problem+json` и динамическим traceId.
- `tools/compare_access_control.py` сохраняет машинную квитанцию и завершается ненулевым кодом при первом расхождении. `golden/differential-results.json` содержит PASS.
- .NET gRPC endpoint в baseline отсутствует, поэтому квитанция не утверждает .NET gRPC server parity; Rust gRPC↔HTTP parity уже проверен отдельно в AC-07.

## Ещё не готово

## Rust Messages E2E AC-09

- Реальные Rust Messages и Rust AccessControl запущены с разными PostgreSQL stores и machine bearer.
- HTTP: allow — 200 и ровно одна запись Event Store + одна journal; deny — 403 и ноль обеих записей.
- gRPC: те же результаты allow/deny. После остановки AccessControl send вернул 403 и оставил обе таблицы без новых строк.
- HTTP control, который намеренно разрешил бы fallback, получил 0 вызовов. Квитанция — `golden/messages-e2e-results.json`, воспроизведение — `tools/check_access_messages_e2e.py` поверх `with_cqrs_postgres.py`.

## CI и OCI AC-10

- CI run `52088412237`: verify, .NET↔Rust differential и AMD64 OCI build — все PASS.
- Артефакт `access-control-amd64-oci` независимо скачан и повторно проверен: manifest `sha256:2a62d1d3b0b7e2c82806a6dcf59d35b48d0756b52096083a1f58cae6f4fc3ee1`, config `sha256:44cf85d906d9ca264f0441c9315aeed72a9a358c13dab893b371c09e34501adf`, layout index `sha256:28f80d0b9eb195fe43f2ba81fe326dae4258c9db03bee6649fbee80f05762773`, 20 слоёв.
- `verify_oci_image.py` подтвердил platform `linux/amd64`, source `a1cd9c1f750a1ec1ce05f3bf6593fd2231a629ab` и DTF `53c806b236cda8874f72b644e75410f6c986dc13`.
- HTTP differential artifact — PASS; async delegation projection учитывается bounded wait, а не случайный retry.
- `/hc` и `/health` реализованы; default HTTP port — 8080. В AC-10 метка сервиса — `chat-access`; после переименования — `access-control`. Маршруты не изменены. `DEPLOYMENT.md` содержит env и rollback contract.

## Полный перенос исходных test cases AC-TC

- Поимённая матрица включает split **33 methods / 41 cases**, legacy **32 methods / 40 cases** и итог **65 methods / 81 cases**.
- **65/65 methods и 81/81 cases Mapped**; Missing = Unreviewed = Unexecuted = 0, exclusions = 0.
- Split и legacy Domain baselines по 40/40 PASS, API Fact 1/1 PASS; source identity legacy подтверждена namespace normalization.
- Добавлены same-target read/write, cross-product owner GrantRead и service Rights HTTP Fact; exact Single/count/manager/revoked assertions закрыты.
- Фактический Rust Domain **36/36 PASS**, **2 HTTP + 1 gRPC + 3 storage = 6/6 PG PASS**, полные AccessControl и regression gates Agents/Board/Messages PASS.

Квитанции: `test-case-parity.md`, `golden/test-parity-baseline.json`, `golden/test-parity-results.json`. Остаток общей цели — Messages TC-FULL и legacy consumers/external acceptance.

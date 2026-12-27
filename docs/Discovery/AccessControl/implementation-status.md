# AccessControl — статус AC-03/AC-04

## Проверено на текущем дереве

- Независимый bounded-context workspace: `services/access-control/Cargo.toml` с семью crates. Корневой Messages workspace не содержит AccessControl packages.
- Domain: 34 behavior tests и 5 serialization/marker tests. Application verdict: 4 tests. Integration golden/replay/projection: 6 tests. **Всего 49 новых tests, все PASS.**
- `.NET VO envelope → Rust deserialize → serialize` совпадает по ключам и JSON payload; numeric TopicKind сохраняется.
- Полный .NET DomainEvents `GrantWriteAccess → DelegateTopic → GrantReadAccess` восстановлен в AgentAccessAnemicModel. Incremental projection и clean rebuild совпадают; один DelegateTopic создаёт один audit row; пустой первый event не создаёт MV.
- Полные гейты для `services/access-control`: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked --offline -- -D warnings`, `cargo build --workspace --all-targets --locked --offline`, `cargo test --workspace --locked --offline` — PASS.
- Те же четыре команды для корневого Messages workspace — PASS; фактических изменений его manifest/lockfile нет.

## Осознанные ограничения и отличия

- `dtf-lints` в pinned DTF не имеет bin target, поэтому запуск workspace linter не заявлен. Структура проверена манифестами, отдельным workspace и Cargo gates.
- Reason strings записаны нормальным UTF-8 вместо воспроизведения mojibake исходного .NET. Это отдельная строка drift register, не скрытая parity-правка.
- Version i64::MAX возвращает непublishable domain Exception, а не .NET InvalidOperationException. Unicode lowercase против OrdinalIgnoreCase требует отдельных экзотических identity tests.

## Ещё не готово

PostgreSQL runtime/migrations/repositories, durable async handlers, HTTP API/auth, gRPC server, standalone real-PG parity, CI/OCI и любая dev/prod приёмка. Текущий результат — domain/application/storage mapping + golden replay, не работающий микросервис.

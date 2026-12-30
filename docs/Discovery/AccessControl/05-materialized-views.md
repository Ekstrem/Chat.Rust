# AccessControl — Materialized Views и persistence

## Event Store

PostgreSQL Full Event Sourcing, схема `Commands`: `DomainEvents` (включая unique CorrelationToken), `Snapshots`, `AggregateStates`. Каждая команда имеет CommandName, SubjectName, Version и ChangedValueObjects. VO aliases: `AgentAccessRoot`, `WriteAccess`, `ReadAccess`, `AccessTarget`, `Throttle`, `TopicDelegationList`, `TopicDelegation`, `AccessManagerList`, `AccessManager`.

## Read Store

Схема `ReadModel`, независимый `AccessDbContext`.

| Таблица | Ключи и содержимое |
|---|---|
| `agent_access` | PK Id; unique(Product,Role); Product, Role, WriteTargets/ReadTargets/Delegations/Managers jsonb, Version |
| `delegation_audit` | PK Id; At, Actor, Action, Delegation jsonb; index At |

`AccessProjectionWriter.Build` использует один mapping для incremental и Rebuild: отсутствующий VO key сохраняет предыдущее состояние. Version = версия события. `agent_access` и новые audit rows записываются атомарно в relational transaction.

Audit создаётся только для `DelegateTopic` и `RevokeDelegation`, actions `delegated`/`revoked`; id детерминирован по aggregate id, At, action и ключу темы. Обычные grant/revoke/managers audit не создают.

## Идемпотентность и пробелы

- `existing.Version >= event.Version` пропускает повтор, но сам по себе не лечит out-of-order/gap.
- Ошибки async projection логируются/проглатываются; command success не означает MV fresh.
- Запуск требует совпадения всех прав и аудита с результатом воспроизведения истории. Оба пути Rebuild сверяют существующие строки на их версиях и не очищают таблицы. Только после проверки всего набора можно атомарно дополнить пропущенный аудит или догнать отставшую проекцию. Актуальные строки не перезаписываются.
- JSONB целей, лимитов, делегирований и аудита читается в PascalCase и camelCase. Дубли написаний отклоняются. `0002` не назначает сроков. [Перенос девяти целей остановлен](legacy-grants.md): сроки уже есть, а истории недостаточно.
- Деструктивный `GrantExpiry.Down` и EF Down общих Event Store таблиц для rollback не использовать.

## Обязательные Rust suites

Golden VO round-trip, .NET→Rust replay, Rust write→.NET replay, duplicate/out-of-order, audit-only loss, concurrent same-subject commands, delayed projection, clean Rebuild semantic equality и restart/recovery на отдельной реальной PostgreSQL.

# AccessControl — drift register

Baseline — фактический код `Chat@af970ae`. Колонка «перенос» фиксирует, что делает первый Rust slice до отдельного approved contract fix.

| ID | Расхождение / особый случай | Перенос |
|---|---|---|
| D-01 | Delegate AC2 failure: draft может ожидать 403, контроллер возвращает 400 | Baseline 400; изменение только отдельным решением |
| D-02 | Revoke missing/ambiguous delegation: draft 404, код 400 | Baseline 400 |
| D-03 | AuditQuery/Handler существует, `/access/audit` отсутствует | Не добавлять route |
| D-04 | TopicKind numeric 0/1/2, а не строка | Сохранить numeric JSON; gRPC enum отображать явно |
| D-05 | «Немедленный revoke» в тексте, фактически MV асинхронна | Сохранить durable-first + eventual verdict; измерить catch-up |
| D-06 | GrantExpiry backfill только MV, ES legacy не изменён | Нормализация при semantic Rebuild comparison |
| D-07 | Активный duplicate grant игнорирует новые ExpiresAt/Throttle | Baseline no-op, не обновлять молча |
| D-08 | Owner не может установить throttle, LM может | Сохранить domain rule |
| D-09 | HTTP caller задаёт now/counters; Messages их не передаёт | HTTP parity; gRPC только trusted service inputs |
| D-10 | SetManagers bypass проходит controller, но Actor=@LM@Chat отклоняется owner-validator | Зафиксировать parity corner; не обещать bypass success |
| D-11 | Некоторые Reason strings содержат mojibake | Снять raw fixture; UTF-8 исправление не прятать в перенос |
| D-12 | Нет Agent/topic existence, AgentRemoved, Expire handlers, PendingBound | Не добавлять в baseline |
| D-13 | Guid.Empty CorrelationToken допустим; request fingerprint отсутствует | Сохранить baseline и вынести hardening отдельно |
| D-14 | Service в HTTP CanView не ограничен subject product | Baseline matrix; gRPC machine scope фиксируется отдельно |
| D-15 | Product read grant не открывает agent/inbox; LM читает только feed | Обязательный security oracle |
| D-16 | WindowMs хранится, evaluator его не использует; count>=max | Сохранить фактический throttle semantics |
| D-17 | .NET overflow Version имеет InvalidOperationException; Rust domain возвращает непublishable Exception | Задокументированное локальное отличие; при differential API parity не выдавать за уже согласованный контракт |
| D-18 | .NET OrdinalIgnoreCase и Rust Unicode lowercase могут различаться на экзотических Unicode identity | Baseline role/product преимущественно ASCII; добавить отдельные Unicode parity tests до утверждения полной эквивалентности |
| D-19 | .NET DomainEvent записывает `IAccessControl`, а Rust marker/package — `AccessControl` | Persisted alias намеренно `IAccessControl` для общего DTF Event Store и rollback; не «исправлять» строку на AccessControl |

Если для строки выбран approved contract fix, он получает отдельный тест, ссылку на решение и явно помечается как несовместимое/совместимое изменение. До этого differential suite сравнивает с baseline.

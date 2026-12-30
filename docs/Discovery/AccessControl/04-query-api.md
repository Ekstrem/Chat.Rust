# AccessControl — Query API baseline

| Route | Источник и ответ | Авторизация / статусы |
|---|---|---|
| GET `/access/rights?product&role` | `MyRightsQuery` → AgentAccess MV → RightsView | Self, service или manager; 404 означает отсутствие Access MV, не доказанное отсутствие Agent |
| GET `/access/delegations?product&role` | `MyDelegationsQuery` → все MV rows, фильтрация в памяти | Self/service/manager; включает expired/revoked, Expired по server-now, сортировка ExpiresAt desc |
| GET `/access/can-write` | `CanWriteQuery` → `AccessVerdictEvaluator` → VerdictView | Self/service/manager; policy deny/malformed target — 200 |
| GET `/access/can-read` | `CanReadQuery` → тот же evaluator с write=false | Аналогично |

Verdict query принимает `product`, `role`, `target`, optional `topicKind`, `topicId`, `topicProduct`, `currentHourCount`, `currentWindowCount`, `now`. В HTTP baseline caller задаёт counters/now; Messages их не передаёт. В gRPC эти поля разрешены только доверенному machine caller.

## Время проверки в Rust (D-09)

Для HTTP и gRPC `can-read`/`can-write` общий обработчик после чтения MV берёт `now = max(server_unix_ms, input.now)`. Пропуск, ноль, отрицательное или устаревшее значение не продлевают grant или делегацию. В proto3 пропуск `int64 now` эквивалентен нулю. При `now == ExpiresAt` право уже истекло.

Будущее `now` может ужесточить решение, но не превратить текущий отказ в разрешение. Если на будущем времени получен allow, обработчик проверяет тот же снимок MV с серверным временем и сохраняет текущий deny вместе с причиной и `escalationRole`. Иначе после истечения точного grant с исчерпанным лимитом можно было бы получить доступ по более долгому product grant или делегации. Чистый evaluator и входные счётчики не изменены.

## Verdict rules

- Невалидный target → deny. Same-product allow до grant/throttle; LM↔LM allow; LM read product-feed allow.
- Product write grant покрывает agent targets; product read grant не открывает чужой agent/inbox.
- Active grant: `RevokedAt == null && ExpiresAt > now`. Throttle срабатывает при `count >= max`, отрицательный count нормализуется к 0; WindowMs хранится, evaluator его не использует.
- Delegation применяется только для agent target и полного topic key, если Delegator == target. Приоритет active grant → delegation → expired/revoked/absent reason.
- RightsView показывает только активные на server UTC now targets и сохранённый Managers list; revocation timestamps в RightsView не выводятся.

## Инфраструктура и gRPC

`/hc` возвращает `ok`, не доказывает PostgreSQL readiness. `/metrics` имеет service label `access-control`. Новый `chat.access.v1.AccessVerdicts` описан в `Chat@15889ded...:04-architecture/contracts/access-verdict-v1.proto`; это draft binding для нового Rust-сервера, не существующий .NET endpoint. Caller identity — machine bearer metadata, optional allowed обязателен для valid reply, ошибки caller/transport не превращаются в allow.

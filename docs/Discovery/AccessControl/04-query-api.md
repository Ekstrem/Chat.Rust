# AccessControl — Query API baseline

| Route | Источник и ответ | Авторизация / статусы |
|---|---|---|
| GET `/access/rights?product&role` | `MyRightsQuery` → AgentAccess MV → RightsView | Self, service или manager; 404 означает отсутствие Access MV, не доказанное отсутствие Agent |
| GET `/access/delegations?product&role` | `MyDelegationsQuery` → все MV rows, фильтрация в памяти | Self/service/manager; включает expired/revoked, Expired по server-now, сортировка ExpiresAt desc |
| GET `/access/can-write` | `CanWriteQuery` → `AccessVerdictEvaluator` → VerdictView | Self/service/manager; policy deny/malformed target — 200 |
| GET `/access/can-read` | `CanReadQuery` → тот же evaluator с write=false | Аналогично |

Verdict query принимает `product`, `role`, `target`, optional `topicKind`, `topicId`, `topicProduct`, `currentHourCount`, `currentWindowCount`, `now`. В HTTP baseline caller задаёт counters/now; Messages их не передаёт. В gRPC эти поля разрешены только доверенному machine caller.

## Verdict rules

- Невалидный target → deny. Same-product allow до grant/throttle; LM↔LM allow; LM read product-feed allow.
- Product write grant покрывает agent targets; product read grant не открывает чужой agent/inbox.
- Active grant: `RevokedAt == null && ExpiresAt > now`. Throttle срабатывает при `count >= max`, отрицательный count нормализуется к 0; WindowMs хранится, evaluator его не использует.
- Delegation применяется только для agent target и полного topic key, если Delegator == target. Приоритет active grant → delegation → expired/revoked/absent reason.
- RightsView показывает только активные на server UTC now targets и сохранённый Managers list; revocation timestamps в RightsView не выводятся.

## Инфраструктура и gRPC

`/hc` возвращает `ok`, не доказывает PostgreSQL readiness. `/metrics` имеет service label `access-control`. Новый `chat.access.v1.AccessVerdicts` описан в `Chat@15889ded...:04-architecture/contracts/access-verdict-v1.proto`; это draft binding для нового Rust-сервера, не существующий .NET endpoint. Caller identity — machine bearer metadata, optional allowed обязателен для valid reply, ошибки caller/transport не превращаются в allow.

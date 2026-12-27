# AccessControl — трассировка route → application → storage → tests

Существующие standalone тесты: `AccessCommandTests`, `DelegationTests`, `ManagerTests` (40/40 PASS на baseline) и один mocked `ServiceTokenRightsTests`. Legacy `Chat.IntegrationTests/AccessControlPostgresTests` — сценарный oracle другого хоста, не standalone real-PG suite. Ниже «Rust» — обязательные будущие тесты, не утверждение готовности.

| Route | Application / aggregate | Storage/read model | Существующий oracle | Rust acceptance |
|---|---|---|---|---|
| POST `/access/write/grant` | GrantWriteAccessHandler → GrantWriteAccess | ES + agent_access | AccessCommandTests | grant_write_http_pg |
| POST `/access/write/revoke` | RevokeWriteAccessHandler → RevokeWriteAccess | ES + agent_access | AccessCommandTests | revoke_write_async_verdict_pg |
| POST `/access/read/grant` | GrantReadAccessHandler → GrantReadAccess | ES + agent_access | AccessCommandTests | grant_read_http_pg |
| POST `/access/read/revoke` | RevokeReadAccessHandler → RevokeReadAccess | ES + agent_access | AccessCommandTests | revoke_read_async_verdict_pg |
| POST `/access/delegations` | DelegateTopicHandler → AC2 → DelegateTopic | ES + agent_access + delegation_audit | DelegationTests | delegate_atomic_audit_pg |
| POST `/access/delegations/revoke` | RevokeDelegationHandler → RevokeDelegation | ES + обе MV | DelegationTests | revoke_delegation_audit_pg |
| POST `/access/managers` | SetManagersHandler → SetManagers | ES + agent_access | ManagerTests | managers_auth_matrix |
| GET `/access/rights` | MyRightsHandler → AccessViewMapper | agent_access | ServiceTokenRightsTests (mock) | rights_auth_expiry_pg |
| GET `/access/delegations` | MyDelegationsHandler → mapper | agent_access, фильтрация в памяти | Domain + legacy scenario | delegations_sort_filter_pg |
| GET `/access/can-write` | CanWriteHandler → AccessVerdictEvaluator | agent_access read only | Domain + legacy scenario | verdict_write_matrix_http_grpc |
| GET `/access/can-read` | CanReadHandler → evaluator | agent_access read only | Domain + legacy scenario | verdict_read_matrix_http_grpc |

## Сквозные цепочки

- `GrantWrite → DomainEvents → async agent_access → CanWrite → Rust Messages SendMessage → одна запись`; policy/transport failure → ноль записей.
- `DelegateTopic → DomainEvents → одна transaction(agent_access,audit) → Delegations/Audit mapping`; duplicate и audit-only loss не создают дубль.
- `Revoke → durable event → delayed MV → verdict deny`; отсутствует утверждение мгновенной проекции.
- `old .NET events → Rust rehydrate/Rebuild → semantic MV` и `Rust events → .NET rehydrate/Rebuild` — двунаправленный rollback oracle.

Каждый planned test должен иметь фактический запуск и квитанцию до отметки AC-06/AC-08. Названия здесь — идентификаторы покрытия, а не существующие тесты.

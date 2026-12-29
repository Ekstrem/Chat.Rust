# AccessControl — Command API baseline

Все routes имеют prefix `/access`. Success — HTTP 200 с `AccessOperationResult`; domain/application failure обычно — HTTP 400 с тем же DTO. Controller authorization failure — 403, отсутствие/невалидный JWT — 401 до handler.

| Route | Request | Application / агрегат | Доступ и особые условия |
|---|---|---|---|
| POST `/write/grant` | CorrelationToken, SubjectProduct, SubjectRole, Target, ExpiresAt, Throttle? | GrantWriteAccessCommand → GrantWriteAccess | CanManage субъекта |
| POST `/write/revoke` | Без ExpiresAt/Throttle | RevokeWriteAccessCommand → RevokeWriteAccess | CanManage |
| POST `/read/grant` | Как write grant | GrantReadAccessCommand → GrantReadAccess | CanManage |
| POST `/read/revoke` | Без ExpiresAt/Throttle | RevokeReadAccessCommand → RevokeReadAccess | CanManage |
| POST `/delegations` | CorrelationToken, Delegate, TopicKind, TopicId, TopicProduct, ExpiresAt | DelegateTopicCommand → DelegateTopicHandler → агрегат делегата | AC2 в Application; failure маппится 400 |
| POST `/delegations/revoke` | Без ExpiresAt | RevokeDelegationCommand → RevokeDelegation | Delegator/owner/LM в domain; missing/ambiguous — 400 |
| POST `/managers` | CorrelationToken, SubjectProduct, SubjectRole, Managers[] | SetManagersCommand → SetManagers | Controller только @EX/bypass; bypass затем может быть отклонён domain Actor=@LM@Chat |

## DTO

- Успех: `{"success":true,"accessId":"uuid","reasons":[]}`.
- Отказ: `{"success":false,"accessId":"00000000-0000-0000-0000-000000000000","reasons":["..."]}`.
- `TopicKind` в JSON — число: Question=0, Card=1, Thread=2. Строки не подставлять.
- Actor формируется из проверенной identity как `@роль@product`; параметры не заменяют JWT identity.

## Чего нет

`POST /access/audit` не существует; `AuditQuery/Handler` не публикует route. Не добавлять Expire/Confirm/AgentRemoved endpoints в baseline. OpenAPI/gRPC draft не должен изменить существующий HTTP command mapping.

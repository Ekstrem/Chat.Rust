# AccessControl — Aggregate Design Canvas

## Состояние AgentAccess

Один агрегат на субъекта `(product, role)`; deterministic id = `DeterministicId.For("agent_access", product, role)`. Root identity сравнивается case-insensitive и после создания не меняется.

| VO | Содержимое |
|---|---|
| `Root` / `AgentAccessRoot` | Product, Role |
| `WriteAccess` / `ReadAccess` | Списки AccessTarget |
| `AccessTarget` | Target, GrantedAt, ExpiresAt, RevokedAt?, Throttle? |
| `Throttle` | MaxPerHour, MaxPerWindow, WindowMs, EscalationRole |
| `Delegations` / `TopicDelegationList` | Элементы TopicDelegation |
| `TopicDelegation` | Delegator, TopicKind, TopicId, TopicProduct, ExpiresAt, RevokedAt?, RevokedBy? |
| `Managers` / `AccessManagerList` | AccessManager { ManagerRole, Since } |

При первом создании Managers получает `@EX` и `@LM` с Since=version. Это политические базовые записи, не два одинаковых явных менеджера.

## Операции

| Операция | Candidate / результат |
|---|---|
| GrantWrite/GrantRead | Добавить или заменить цель; активный duplicate — no-op, новые expiry/throttle игнорируются |
| RevokeWrite/RevokeRead | Установить RevokedAt=command Version у активной цели; отсутствующий revoke обычно no-op |
| DelegateTopic | Агрегат делегата; заменить запись с тем же `(delegator,topicKind,topicId,topicProduct)` либо no-op активного duplicate |
| RevokeDelegation | Установить RevokedAt и RevokedBy только у однозначно выбранной записи |
| SetManagers | Полная замена дополнительных managers, дедуп case-insensitive, сохранить прежний Since |

Каждая операция создаёт candidate и проходит `AggregateOperation` с validators. Exception не публикуется. Команда и её `CorrelationToken` идемпотентны по существующему Event Store token; request fingerprint отсутствует, Guid.Empty в baseline не отклоняется отдельно.

## Инварианты и политика

- AC1: управляют глобальный `@EX`, LM того же subject product и явные Managers; базовый `@LM` не является самостоятельным explicit manager.
- AC2: Delegate проверяет write-вердикт делегатора на `topicProduct` через async MV; существование topic/agent не проверяется.
- AC3: новый grant требует `ExpiresAt > GrantedAt`; legacy ExpiresAt=0 может существовать только inherited и не активен.
- Role: `@` + непустой текст без второго `@` и whitespace; product — непустой без `@`/whitespace.
- Delegate != Delegator; TopicKind должен быть определён, TopicId непустой, ExpiresAt > Version.
- Throttle положителен и имеет manager-role escalation; установить throttle при grant может только LM, не owner.
- Revoke delegation разрешён delegator/owner/LM; zero/multiple suitable rows — domain failure.
- После command Version сохраняется resulting version, повышение монотонности не перенумеровывает историю.

## Асинхронная граница

Command completion ждёт durable Event Store, но не MV. Проекция fire-and-forget, поэтому durable revoke и момент нового verdict разделены. Rust должен проверить delayed projection и bounded catch-up, а не молча превратить это в синхронный API.

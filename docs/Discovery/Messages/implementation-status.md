# Messages — статус TC-FULL

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`; фактический .NET baseline — **289/289 PASS**.

- Domain/current/legacy inventory завершён: `test-case-parity-domain.md` — **141/141 cases Mapped**, включая split и legacy Chat.Domain.Tests.
- Legacy API/integration: `test-case-parity-legacy.md` — **148/148 Covered = 147 Mapped + 1 approved exclusion** для двух .NET-only metric families.
- Общий итог Messages: **289/289 cases Covered**, Missing = Unreviewed = Unexecuted = **0**.
- Owner-approved `CHAT_CONTRACT_MODE`: **split по умолчанию**, `legacy` как явный opt-in. Split ArgumentException/Success и legacy Exception/WithWarnings оба выполнены.
- Добавлены фактические scan-secrets, data migrations, notification hub/SSE/61s, auth/text/correlation/projection и real process/db/EventBus/HttpClient metrics.
- Три production defects найдены parity tests и исправлены: bad-target reason, legacy expiry default, Agents session dedup migration.
- Полные Cargo gates Messages/AccessControl/Agents/Board — **PASS**. Общий PostgreSQL regression **104/104**, hot-standby **1/1**, итого **105/105 PASS**.
- Published increment `8c3f9307992350aa01c63220c360d91118620e84`: CI run `52244563305` verify, все explicit PG/replica suites, Docker build и smoke — **PASS**. OCI archive/digest для следующего consolidated SHA проверяется отдельно перед финальным статусом «Готов».

Квитанции: `golden/baseline-results.json`, `golden/test-parity-results.json`, отдельные scan/migration/notification receipts и `auth-parity-production-bugs.md` (resolved). Существующая prod-версия Messages не изменялась; текущий increment опубликован для CI/CD, где выполняются smoke/front-e2e.

# Перенос оставшихся .NET-микросервисов Chat на Rust

**Владелец цели:** @MRD, по прямому поручению владельца от 2026-12-27.
**Статус:** активный implementation plan; не акт выкладки и не назначение работ другим ролям.
**Базовые ревизии инвентаря:** `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, `Chat.Rust@aa73cad8041934c528fcd9ad3487ceedd2210fd0`.
**Исходная проверенная пара Messages:** DTF `53c806b236cda8874f72b644e75410f6c986dc13`; для каждого нового среза SHA DTF фиксируется заново. Плавающая ветка соседнего репозитория не является входом сборки.

## 1. Фактический инвентарь

В `src/Chat.sln` пять исполняемых ASP.NET-хостов. Библиотеки `*.Application`, `*.Domain`, `*.Storage`, `*.InternalContracts` и тестовые проекты самостоятельными микросервисами не считаются.

| Хост / контекст | Что есть сейчас | Rust-состояние | Решение по объёму |
|---|---|---|---|
| `Messages.Api` / BC-Messages | отдельный Messages, HTTP + SSE + PostgreSQL Full ES | `messages-api` уже реализует Messages BudgetCQRS, HTTP-метрики и opt-in gRPC-клиент AccessControl | не переписывать повторно; остатки Messages и эксплуатационная приёмка учитываются отдельно |
| `AccessControl.Api` / BC-Access-Control | 11 HTTP endpoints, права, делегирование, менеджеры, Full ES | реализации сервера нет; есть только клиент в Rust Messages | **перенести первым** |
| `Agents.Api` / BC-Agents | реестр агентов и сессий, HTTP + SSE, dev-only gRPC `CurrentSession` | реализации нет | **перенести вторым** |
| `Board.Api` / BC-Board | read-only проекция Git в отдельный PostgreSQL Read Store, 3 HTTP endpoints | реализации нет | **перенести третьим** |
| `Chat.Api` | совмещённый legacy-хост Messages + Agents + AccessControl и их storage | отдельный перенос дублировал бы три предметных сервиса | **не создавать четвёртый предметный сервис; вывести последним** |

Дополнительные границы:

- `BC-Communication` описан канвасом, но отдельного .NET-хоста не имеет; в список переносимых реализаций не входит.
- `projection-check` для Rust Messages опубликован отдельной веткой `mrd/projection-check` (`1ee47b20f441026c1f5c347f9db60377a3b269d5`), но не входит в базовый `main@aa73cad`; это не считается выполненным в main.
- Наличие Rust-кода, успешный локальный тест, опубликованный Git ref, OCI-образ, dev-приёмка и prod-переключение — разные состояния. Ни одно не подменяет следующее.

## 2. Очерёдность и зависимости

1. **AccessControl** — разблокирует серверную сторону для уже существующего gRPC-клиента Rust Messages и позволит закрыть HTTP/gRPC parity на реальной связке. В текущем `AccessControl.Api/Program.cs` нет runtime-вызова Agents, поэтому перенос не блокируется Agents.
2. **Agents** — следующий независимый предметный сервис и поставщик идентичности/сессий для потребителей. Сохраняет REST/SSE и существующий dev-only gRPC binding.
3. **Board** — изолированная read-only проекция; переносится после двух execution-сервисов. Не получает выдуманный агрегат или command API: источником истины остаётся Git.
4. **Вывод `Chat.Api`** — только после подтверждения, что все потребители переведены на предметные Rust-сервисы, данные и курсоры сохранены, а возврат проверен. Само наличие трёх Rust-хостов не является основанием удалять legacy.

Локальную реализацию следующего сервиса можно вести, пока предыдущий ожидает внешней dev-приёмки. Нельзя переносить ожидание в молчаливое переключение трафика.

## 3. Обязательный чек-лист каждого среза

### 3.1. Вход и контракт

- [ ] Зафиксированы SHA исходного Chat, Chat.Rust и DTF; состав изменений ограничен одним сервисом/слоем.
- [ ] Пять discovery-артефакта сервиса заполнены в `docs/Discovery/<Service>/` либо точечно обновлены из существующих канвасов: context, aggregate/design, command API, query API, materialized views.
- [ ] Маршруты, DTO, query defaults, null/omission, UTF-8, UUID, Unix ms, correlation token, status codes и OpenAPI/proto описаны по фактическому .NET-коду, не только по документации.
- [ ] Все намеренные отличия от .NET перечислены отдельно; незаметных «улучшений» контракта нет.
- [ ] Создан drift register: расхождение canvas ↔ код отнесено к `bug-for-bug parity` либо к `approved contract fix`. До решения переносится фактическое поведение выбранного baseline, а не желаемый текст черновика.
- [ ] Сохранены machine JWT (`iss=chat`, `aud=chat`, HS256), правила anonymous/service/LM/EX и отказ до раскрытия данных. Секреты не попадают в fixtures, логи и квитанции.

### 3.2. Домен и хранение

Пункты про Event Store относятся к execution-сервисам с собственным агрегатом. Projection-only Board выполняет раздел 6 без искусственного Command DB. Новый execution-сервис сначала доказывает Single + Full ES; BudgetCqrs получает отдельный live acceptance, а не считается подтверждённым по аналогии с Messages.

- [ ] Domain зависит только от `dtf-seedworks`; VO/AnemicModel используют штатные derive, бизнес-операции создают candidate через `AggregateOperation` и `try_event()`.
- [ ] Для каждого инварианта есть positive и negative tests; отказ не публикует событие и не создаёт запись.
- [ ] Event Store — Full Event Sourcing; durable handler имеет Durable role, проекции — Projection; command completion ожидается per operation.
- [ ] Query читает только Read Store. Потребляющие операции, если есть, явно отделены от read-only запросов.
- [ ] JSON/JSONB VO и aliases совместимы с реальными .NET fixtures; `.NET → Rust replay` и `Rust write → .NET read` проверены на копии тестовых данных.
- [ ] `incremental == clean Rebuild` на одних mapping functions; проекции идемпотентны по resulting `command.version`. Для legacy backfill сравнивается заранее определённое semantic equality/нормализация, а не обязательная побайтовость старой MV и clean replay.
- [ ] Миграции и mapping проверены explicit run на отдельном реальном PostgreSQL через `DTF_TEST_POSTGRES`; ignored suite без запуска не засчитывается.
- [ ] Повтор correlation token, параллельные повторы, гонки версий и монотонность проверены; нет дублей Event Store/журнала/проекций.

### 3.3. API и устойчивость

- [ ] HTTP parity harness сравнивает .NET и Rust на одинаковых синтетических сценариях: success, validation, auth, deny, conflict, not found и internal failure.
- [ ] Для существующих gRPC contracts используется точный proto, machine bearer в metadata, native roots для HTTPS, ограниченные timeout/message size; unknown/optional enum semantics проверены.
- [ ] Ошибка зависимости не превращается в allow/success; отсутствие обязательного поля и non-OK — fail closed. Автоматический per-request gRPC→HTTP fallback не добавляется.
- [ ] Таймауты и отказ зависимости, остановка процесса до/после durable write и проекции, restart/replay проверены без потерь и дублей.
- [ ] Async parity проверен отдельно: durable command 200 не выдаётся за уже обновлённую проекцию; delayed projection, bounded catch-up и временный stale/404 воспроизведены. Синхронный projection barrier не добавляется молча.
- [ ] `/hc`, `/metrics`, нормализованные route labels и ошибки наблюдаемы; raw URI, tokens, payload и идентификаторы субъектов не попадают в метрики.

### 3.4. Качество и поставка артефакта

- [ ] `cargo fmt --all -- --check` — PASS на текущем SHA.
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` — PASS.
- [ ] `cargo build --workspace --all-targets --locked` — PASS.
- [ ] `cargo test --workspace --locked` — PASS.
- [ ] Отдельный release/debug build исполняемого crate и все explicit PostgreSQL suites сервиса — PASS с указанием количества тестов.
- [ ] CI получает закреплённый DTF без машинного path; required checks реально завершились на опубликованном SHA.
- [ ] Построен отдельный OCI-образ с labels исходных SHA; проверен platform, layers и **manifest digest**, не перепутанный с config imageID или tar SHA.
- [ ] Приложены DoD checklist, команды/логи тестов, точный Git ref, digest, профиль и остаток. Нет утверждения «готово к prod» по локальным тестам.

### 3.5. Внешняя приёмка — отдельно от implementation

- [ ] Dev-выкладка и секреты выполняются только уполномоченной стороной после отдельного адресного действия; этим планом они не разрешены.
- [ ] На dev подтверждены digest/imageID, профиль, авторизованный штатный трафик, Prometheus/Grafana и полный smoke (`rc=0`).
- [ ] На копии/синтетической БД проведены переход `.NET → Rust → .NET`, сохранность истории и отсутствие дублей; способ остановки двойных writers доказан.
- [ ] Cutover выполняется в режиме **single-writer**, не dual-write в один Event Store: backup, drain in-flight, контрольные high-watermarks Version/Sequence/CorrelationToken и заранее доказанный Rust→.NET replay. Схема меняется только additive/backward-compatible.
- [ ] Только после зелёного dev рассматривается prod по действующему ADR-006; откат имеет проверенный образ и квитанцию.

## 4. Срез 1 — AccessControl

### 4.1. Сохраняемый контракт

HTTP `AccessController`:

- POST `/access/write/grant`, `/access/write/revoke`, `/access/read/grant`, `/access/read/revoke`;
- POST `/access/delegations`, `/access/delegations/revoke`, `/access/managers`;
- GET `/access/rights`, `/access/delegations`, `/access/can-write`, `/access/can-read`;
- `/hc`, `/metrics`; gRPC `chat.access.v1.AccessVerdicts.CanRead/CanWrite` по точному `access-verdict-v1.proto` добавляется как совместимый server binding, не как замена HTTP для текущих клиентов.

Хранение: PostgreSQL Event Store Full ES и Read Models `AgentAccessReadModel`, `DelegationAuditReadModel`. Обязательны права на запись/чтение, expiry/revoke, topic delegation, managers, throttle/escalation и deny-by-default. Отзыв не требует перевыпуска JWT, но текущая проекция асинхронна: немедленный durable revoke и момент изменения verdict не смешиваются.

### 4.2. Implementation checklist

- [x] **AC-01 Baseline:** зафиксировать .NET OpenAPI/JSON/golden events и auth matrix; прогнать существующие Domain/ApiTests как baseline. У standalone AccessControl нет real-PG IntegrationTests: `Chat.IntegrationTests` используется как сценарный oracle, но не выдаётся за standalone suite.
- [x] **AC-02 Design:** создать/сверить пять discovery-артефактов AccessControl, drift register и трассировку каждого route → command/query → aggregate/read model → test. Отдельно зафиксировать numeric `TopicKind`, отсутствие `/access/audit`, фактические 400/403/404, no-op/revoke/expiry и caller-supplied now/counters.
- [x] **AC-03 Workspace:** добавить отдельные `access-control-{domain,domain-services,internal-contracts,application,storage,api,tests}` crates в независимый workspace `services/access-control` по QG-618; не смешивать агрегат с Messages.
- [x] **AC-04 Domain:** реализовать VO, aggregate operations, expiry/revoke/delegation/managers/throttle и все negative transitions; golden serialization fixtures и .NET replay/projection compatibility без PostgreSQL.
- [x] **AC-05 Storage:** PostgreSQL Event Store, обе Read Models, атомарная agent_access+audit projection, replay/Rebuild, .NET row compatibility, correlation/version idempotency и exact subject/target/topic queries. Отдельные тесты: duplicate/out-of-order и audit-only loss после частичной проекции.
- [x] **AC-06 HTTP:** все 11 routes, DTO/defaults/errors, numeric enum JSON, self/service/LM/EX/manager authorization, `/hc` и метрики без раскрытия субъектов; не добавлять не найденные в baseline routes.
- [x] **AC-07 gRPC:** Tonic server `AccessVerdicts`, проверка machine identity, optional fields, topic/counter/time semantics, non-OK для caller errors, ограниченный payload/timeout.
- [x] **AC-08 Parity:** двухпроцессный .NET/Rust harness на чистой PostgreSQL; одинаковые allow/deny/reason/escalation по HTTP и gRPC, delayed projection и revoke с учётом фактической асинхронности. Штатный Messages не передаёт topic/counters, поэтому delegation/throttle дополнительно проверяются прямыми доверенными verdict-запросами.
- [x] **AC-09 Messages E2E:** реальный Rust Messages + Rust AccessControl + PostgreSQL. Разрешение даёт одну запись; policy deny, caller auth errors, timeout, unavailable и missing/invalid reply не создают Event Store/journal записей и не вызывают HTTP fallback в gRPC-профиле.
- [x] **AC-10 Artifact:** Cargo/PG gates, CI, OCI manifest digest, runbook dev smoke и rollback; внешняя приёмка остаётся отдельным пунктом.

### 4.3. Критерий завершения implementation slice

Все AC-01…AC-10 имеют артефакты на одном опубликованном SHA. Локальный gRPC mock не засчитывается как реальная серверная совместимость; .NET↔Rust и Messages↔AccessControl прогоны обязательны.

## 5. Срез 2 — Agents

### 5.1. Сохраняемый контракт

- POST `/agents/register`, `/agents/deregister`, `/agents/remove`;
- GET `/agents/resolve`, `/agents/current-session`, `/agents`, `/agents/session-bindings`;
- GET `/notifications/stream`, `/hc`, `/metrics`;
- существующий dev-only `chat.agents.v1.AgentsQueryService.CurrentSession` с отдельным h2c listener только в разрешённом профиле.

Особые инварианты: явная регистрация, агент живёт дольше сессии, одна активная сессия на агента, replace/remove/deregister semantics, session bindings доступны только service JWT своего product, публичные ответы не раскрывают sessionId сверх существующего контракта.

### 5.2. Implementation checklist

- [x] **AG-01 Baseline:** HTTP/SSE/gRPC/DTO/status/auth golden fixtures и существующие Domain/Integration tests на исходном SHA. В drift register вынести Removed/deregister codes, Guid.Empty, no-op correlation, открытые register/deregister и canvas-only auth/state transitions.
- [x] **AG-02 Design:** пять discovery-артефактов и трассировка A5–A7/жизненного цикла к тестам; текущие register/deregister открыты безусловно, включая required, и не сверяют self-claim — это не менять молча.
- [x] **AG-03 Domain:** отдельные `agents-*` crates, регистрация/замена/снятие/удаление, concurrency и отсутствие события при отказе.
- [x] **AG-04 Storage:** Agent Event Store/Read Model, точная .NET Guid(MD5) byte layout, JSONB aliases, rebuild, version/correlation idempotency, command-side session reservation с unique SessionId и отдельный durable `registry_events`; не полагаться только на async MV.
- [x] **AG-05 HTTP:** все routes, anonymous register/deregister только в существующем режиме, self/EX/service rules, list/session-bindings privacy.
- [x] **AG-06 Events:** registry journal/SSE live/replay, stable GUID eventId + Sequence replay, Last-Event-ID/unknown cursor 409, heartbeat, replay↔live dedup и crash-gap recovery между domain save и registry append. Remove и subject!=target покрыть отдельными сценариями.
- [x] **AG-07 gRPC:** точный `agents_query_v1.proto`, auth/claims parity, dev-only listener и запрет небезопасного профиля; фактический service-product scope baseline зафиксировать до любого усиления.
- [x] **AG-08 Resilience:** параллельные register/deregister/remove, restart/replay, недоступность БД и отсутствие рассинхрона active session/projection.
- [x] **AG-09 Artifact:** parity harness, Cargo/PG/CI gates, OCI digest, dev/rollback runbook без выкладки.
- [x] **AG-TC Test Case Parity:** все 21 Domain + 12 Integration .NET cases поимённо покрыты: 32 Mapped + 1 owner-approved .NET-only GC exclusion; Missing/Unreviewed/Unexecuted=0. Фактические 15/15 PG и 42/42 differential PASS.
- [x] **AG-LEGACY-TC:** `Chat.Agents.Domain.Tests` **21/21 Covered = 19 Mapped + 2 owner-approved CLR Assert.Same exclusions**. Split 400 + legacy 200/no-op opt-in выполнены на реальном PostgreSQL без writes; актуальный Agents regression **23/23 PG**.

## 6. Срез 3 — Board

### 6.1. Сохраняемый контракт и граница

- GET `/api/boards/{product}/cards`, `/my-actions`, `/cards/{cardId}` и `/hc`.
- Только чтение опубликованного снимка; POST/PATCH команд задач не существует.
- Git на immutable commit — источник истины; PostgreSQL `BoardDb` — отдельный Read Store. Poller/indexer не становится вторым источником статусов.
- JWT обязателен, bypass отсутствует; product/role claims ограничивают выдачу. Сохраняются 400/403/404/409/503 semantics, cursor pagination и snapshot conflict behavior.

### 6.2. Implementation checklist

- [x] **BD-01 Baseline:** зафиксировать CardPaths/KnownRoles/RulesEpoch/options, `rulesVersion`, HMAC-cursor fixtures, SQL/schema, API/snapshot responses и Board integration suites.
- [x] **BD-02 Design:** discovery для projection-only сервиса без выдуманного command aggregate; доказать Git snapshot → parse → projection → query.
- [x] **BD-03 Storage:** BoardDb schema/migrations и совместимые проекции `board_sync`, `board_generation`, `board_card`; атомарная вставка полного поколения и переключение `ActiveGeneration` одной транзакцией, без полуопубликованного состояния.
- [x] **BD-04 Indexer:** чтение точного Git commit через `rev-parse`/`ls-tree`/`cat-file` без рабочего дерева и выполнения кода, доверенные пути/роли, parser/rulesVersion, повторный HEAD перед commit, идемпотентный poller и unavailable/stale без «пустой очереди».
- [x] **BD-05 API:** три routes, JWT/product authorization, page limits 1..100, восемь статусов, 409 на смену snapshot, 503 до первого снимка и корректный 404. При mixed .NET/Rust сохранить `rulesVersion` и HMAC-cursor либо явно инвалидировать cursor и потребовать перечитать список.
- [x] **BD-06 Concurrency:** повтор одного commit, advisory/fence по RulesEpoch, старый worker не затирает новое поколение даже после успеха/ошибки, параллельный poller/restart и смена ref во время чтения. Откат правил — только с новым большим epoch.
- [x] **BD-07 Parity:** одинаковые Git fixtures на .NET/Rust и сравнение карточек, actions, pagination, errors и повторной проекции.
- [x] **BD-08 Artifact:** PostgreSQL/restart tests, Cargo/CI gates, OCI digest, операторские readiness/rollback правила; не подменять ими Board write API.

## 7. Вывод совмещённого `Chat.Api`

- [x] Составить реальный source consumer/route inventory по маршрутам и конфигурации: `docs/Discovery/legacy-consumer-inventory.md`. **29 Chat.Api HTTP routes**, known и unknown external consumers разделены; отсутствие in-repo caller не означает неиспользуемость.
- [x] Закрыть реализацию и тесты остаточных контрактов, включая `messages/scan-secrets`. Это не разрешение отключить legacy до consumer census/CD.
- [x] Проверить по исходникам происхождение данных legacy `Chat.Storage` и split storage: DSN/schema/table map, EF/sqlx history и односторонние migrations задокументированы; фактический production dataset не считался проверенным.
- [ ] Прогнать полный cross-service smoke и rollback на одних тестовых данных, включая историю, непрочитанные, курсоры, реестр сессий и права.
- [ ] Rollback выполнять через expand/contract, обратную маршрутизацию и reconciliation; не использовать деструктивный EF `Down`, удаляющий общие Event Store/дurable log или исторические поля.
- [ ] Не объявлять Board-first по факту Rust Board API: парсер, нормализация исполнителя/вердикта, личные действия и восстановление после потери сигнала принимаются отдельно.
- [ ] Сначала прекратить трафик и двойную запись, затем выдержать проверенный rollback window; удаление кода/данных — отдельное решение, не часть implementation slice.

## 8. Текущий статус плана

- [x] Пять .NET executable hosts определены по solution и `Program.cs`.
- [x] Предметный объём отделён от legacy-хоста и библиотек.
- [x] Подтверждено, что Chat.Rust содержит только Messages workspace.
- [x] Выбран порядок AccessControl → Agents → Board → вывод Chat.Api.
- [x] План подготовлен к публикации отдельным Git ref.
- [x] AC-01 Baseline выполнен и приложены фактические .NET/golden artifacts: Domain — **40/40 PASS**, существующий API Fact — **1/1 PASS** при прямом xUnit invocation. Стандартный VSTest дважды завершился до теста с `Win32Exception(5)` в `SetParentProcessExitCallback`, включая x64; это не выдаётся за `dotnet test PASS`. Полный DomainEvents golden прошёл .NET replay; команда и квитанции сохранены.
- [x] AC-02 Design: пять discovery-артефактов, drift register, traceability и первые .NET golden fixtures находятся в `docs/Discovery/AccessControl/`.
- [x] AC-03/AC-04: независимый workspace `services/access-control`; 49 новых tests PASS, полные Cargo gates AccessControl и regression gates Messages PASS. HTTP и gRPC оставались следующими этапами.
- [x] AC-05 Storage: PostgreSQL Event Store/Read Models/atomic projection и migrations реализованы; три explicit PG suites PASS, .NET replay Rust event PASS. Следующий этап — HTTP AC-06.
- [x] AC-06 HTTP: application provider/commands/queries и все 11 routes реализованы, JWT/metrics/executable добавлены; два standalone PostgreSQL HTTP suites PASS, полные Cargo gates AccessControl и Messages PASS. Следующий этап — gRPC AC-07.
- [x] AC-07 gRPC: точный proto blob подтверждён, Tonic server и opt-in listener реализованы; реальный gRPC/HTTP parity test PASS, полные Cargo gates AccessControl и Messages PASS. Следующий этап — .NET differential AC-08.
- [x] AC-08 Parity: реальные .NET/Rust процессы совпали по 22 HTTP scenarios и счётчикам БД (`8|1|2`); исправлены RFC 9110 ProblemDetails 403/404. Полные Cargo gates PASS. Следующий этап — Rust Messages E2E AC-09.
- [x] AC-09 Messages E2E: реальные Messages/AccessControl HTTP и gRPC совпали; allow создаёт 1 Event Store + 1 journal, deny/stopped — 0 записей, HTTP fallback=0. Полные Cargo gates PASS. Следующий этап — CI/OCI AC-10.
- [x] AC-10 Artifact: CI run 52088412237 полностью PASS; AMD64 OCI manifest `sha256:2a62d1d3b0b7e2c82806a6dcf59d35b48d0756b52096083a1f58cae6f4fc3ee1` и 20 слоёв независимо проверены. Следующий этап — Agents AG-01.
- [x] AC-TC Test Case Parity: split+legacy+API **65/65 methods и 81/81 cases Mapped**, Missing/Unreviewed/Unexecuted=0, exclusions=0. Rust Domain **36/36**, PG **6/6** и полные regression gates PASS.
- [x] MS-TC Test Case Parity: Messages current+legacy **289/289 cases Covered**, Missing/Unreviewed/Unexecuted=0. Split default+legacy mode и metrics exclusion одобрены владельцем. Messages **56/56 PG + 1/1 replica**, общий all-workspace regression **105/105 PASS**.
- [x] AG-01 Baseline: .NET Domain **21/21 PASS**, Integration **12/12 PASS** через прямой runner на PostgreSQL; VSTest отдельно упал до тестов с Win32Exception(5). Полный lifecycle golden и .NET replay сохранены в `docs/Discovery/Agents/golden`.
- [x] AG-02 Design: пять discovery-артефактов, 18 drift-пунктов и route/application/storage/test traceability готовы. Следующий этап — Domain AG-03.
- [x] AG-03 Domain: `services/agents` содержит VO, lifecycle aggregate, DTO/Guid и storage-independent replay. **12 Rust tests PASS**, включая Rust→.NET ChangedVO golden и .NET→Rust replay. Полные gates Agents/AccessControl/Messages PASS. Следующий этап — Storage AG-04.
- [x] AG-04 Storage: Event Store, agents projection/Rebuild, reservation и durable registry_events реализованы. **4 PostgreSQL suites PASS**, .NET replay фактической Rust записи PASS. Следующий этап — HTTP AG-05.
- [x] AG-05 HTTP: application/provider, все текущие HTTP routes, auth/metrics/executable реализованы. **2 HTTP + 4 storage PostgreSQL suites PASS**. Следующий этап — registry SSE AG-06.
- [x] AG-06 Events: durable hub и SSE live/replay/cursor/heartbeat реализованы; replay/live duplicate и overflow сохранены как baseline. **3 HTTP + 5 storage PG suites PASS**. Следующий этап — gRPC AG-07.
- [x] AG-07 gRPC: точный proto и dev-only Tonic listener реализованы; реальный HTTP/gRPC parity и коды 0/5/16/7 PASS. **1 gRPC + 3 HTTP + 5 storage PG suites PASS**. Следующий этап — Resilience AG-08.
- [x] AG-08 Resilience: concurrent lifecycle, restart/Rebuild, closed pool и registry failure recovery проверены. Полный Agents regression **12/12 PG suites PASS**. Следующий этап — parity/artifact AG-09.
- [x] AG-09 Artifact: **42/42 differential cases PASS**, CI run 52105571965 полностью PASS; AMD64 OCI manifest `sha256:76a061e0723dd8d4707a50f3cf537b8864caae77cf5ba5f8d780170f15707673` и 20 слоёв независимо проверены. Domain test parity 21/21 Mapped; 9 Integration cases остаются Unreviewed.
- [x] AG-TC: оставшиеся Integration gaps закрыты; Agents **33/33 cases covered** (32 Mapped + 1 approved .NET-only GC exclusion), Missing/Unreviewed/Unexecuted=0. Финальные **15/15 PG + 42/42 differential PASS**. Следующий этап — Board BD-01.
- [x] AG-LEGACY-TC: дополнительный legacy Domain **21/21 Covered** (19 Mapped + 2 approved CLR reference-identity exclusions), Missing/Unreviewed/Unexecuted=0. Split/legacy contract modes и zero-write PG test PASS; актуальный Agents regression **23/23 PG**.
- [x] BD-01 Baseline: Board **12 methods / 15 cases**, прямой runner **15/15 PASS** на PostgreSQL, включая isolated Kestrel LiveSmoke. Parser/cursor golden и независимая HMAC проверка сохранены; VSTest отдельно infrastructure error.
- [x] BD-02 Design: пять projection-only discovery-артефактов, drift register, traceability и полный test-case inventory готовы. Rust Board отсутствует, все будущие parity cases честно Missing. Следующий этап — BoardDb Storage BD-03.
- [x] BD-03 Storage: projection-only workspace, exact BoardDb schema, atomic publisher, epoch/generation fences и Repeatable Read queries реализованы. **3/3 PG suites + exact .NET cursor golden PASS**. Следующий этап — Git Indexer BD-04.
- [x] BD-04 Indexer: read-only Git reader, strict parser, exact RulesVersion, HEAD guard и poller failure isolation реализованы. **3/3 Git+PG + 3/3 storage suites PASS**, parser/RulesVersion golden совпали. Следующий этап — HTTP API BD-05.
- [x] BD-05 API: standalone routes/JWT/errors/config/poller реализованы. **3 HTTP + 3 Git + 3 storage + 1 LiveSmoke = 10/10 PASS**. Следующий этап — Concurrency BD-06.
- [x] BD-06 Concurrency: BlockingGit success/failure, полный P02 epoch lifecycle, parallel same-commit/restart проверены. Общий regression **13/13 PASS**. Следующий этап — differential Parity BD-07.
- [x] BD-07 Parity: реальные .NET/Rust процессы на одном Git fixture — **22/22 cases PASS**, DB counts `4|6|3`; исходные **15/15 cases Mapped**. Следующий этап — CI/OCI/rollback BD-08.
- [x] BD-08 Artifact: Board CI `52166252540` полностью PASS; AMD64 OCI `sha256:cacc8fa0468c832e37dc8d793b0a86f881ff37a28fe3b7883a8e790f623fd17e`, 3 слоя и nonroot/git/8080 runtime независимо проверены. Rollback задокументирован, выкладка не выполнялась.
- [x] AccessControl implementation завершён по AC-01…AC-10.
- [x] Agents implementation завершён по AG-01…AG-09.
- [x] Board implementation завершён по BD-01…BD-08.
- [x] **TC-FULL Test Case Parity:** все 12 исходных test projects, **439/439 source cases Covered = 435 Mapped + 4 owner-approved exclusions**. Ноль Missing/Unreviewed/Unexecuted; каждая строка связана с Rust assertions и execution receipt. Полные gates и **105/105 PG/replica** PASS. Журнал — `docs/TEST_CASE_PARITY.md`.
- [ ] Все внешние dev/prod приёмки и вывод legacy выполнены по отдельным полномочиям и квитанциям.

## 9. Ближайший исполняемый шаг

Исходная implementation/test-parity часть завершена; далее отдельные CD/cutover действия:

1. Полный TC-FULL и source consumer/storage inventory завершены; legacy не объявляется неиспользуемым и не выводится этим планом.
2. CD выполняет smoke/front-e2e; перед cutover обязательны external consumer census, rendered gateway, physical dataset preflight и rollback drill из `docs/Discovery/legacy-consumer-inventory.md`.
3. Прекращение трафика, single-writer switch, rollback window и удаление legacy остаются отдельными решениями; dev/prod этой работой не менялись.

Если baseline выявляет расхождение документации и кода, источником переносимого поведения служит фактический .NET-код плюс действующие ADR; изменение поведения выносится отдельным пунктом, а не прячется в порт.

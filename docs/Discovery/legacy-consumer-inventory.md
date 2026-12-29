# Legacy consumer / route inventory и split storage

## Рамка и воспроизводимость

- **Pinned .NET baseline:** `Ekstrem/Chat@af970aeb3aaa2ea550213a4a21487460711341fb`. Все ссылки `Chat/...` ниже ведут на blob именно этого SHA; рабочее дерево не использовалось как доказательство.
- **Rust baseline:** `Ekstrem/Chat.Rust@8c3f9307992350aa01c63220c360d91118620e84` (checkout `.tools/rust-migration-plan`). Во время анализа в worktree появились чужие незакоммиченные изменения Agents; они не редактировались и **не входят** в baseline. Для изменённых параллельно файлов использованы blobs `HEAD`.
- **DTF storage evidence:** фактический соседний checkout `DigiTFactory.Rust.Libraries@1272be98aaf1a525e4a1fb131a205ee9ca56b461`, файлы `crates/dtf-commandrepo-postgres/{src/store.rs,migrations/0001_init.sql}`. Это локальный source baseline, не утверждение о deployed artifact.
- Инвентаризированы исходники и конфиги, **не live/dev/prod**. Доступность любого внешнего URL, container port, proxy или route в живом окружении здесь не утверждается. Тесты и сервисы для этого аудита не запускались.
- Наличие standalone/Rust split **не делает legacy route неиспользуемым**. «Known consumer» означает вызов, найденный в исходниках; отсутствие такого вызова означает только «external consumers unknown», а не отсутствие потребителей.

Сокращения ссылок: `Chat` = pinned .NET repository, `Rust` = Rust baseline. Route totals считают method + path, а не только уникальные path.

## 1. Фактический `Chat.Api`

`Chat.Api/Program.cs` регистрирует controllers и три явных operational endpoint ([Program.cs:150-155,210-214](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L150-L155)). Глобального `/api` или `/api/v1` prefix нет: controller roots — `messages`, `agents`, `access`.

### 1.1 Messages — 9 routes

Controller root: [`[Route("messages")]`, MessagesController.cs:14-16](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L14-L16).

| Method | Route | Action / evidence | Known consumers in source |
|---|---|---|---|
| POST | `/messages/send` | [`Send`, :92-94](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L92-L94) | `dsh-plugin-chat/index.js:230-239,884-888`; `smoke-chat-api.ps1:260`; `smoke-microservices.mjs:101-105`; load tests |
| POST | `/messages/{id:guid}/attachments` | [`AddAttachment`, :159-161](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L159-L161) | `smoke-chat-api.ps1:349`; API tests; other external consumers unknown |
| POST | `/messages/{id:guid}/read` | [`Read`, :183-185](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L183-L185) | `smoke-chat-api.ps1:346`; API tests; other external consumers unknown |
| GET | `/messages/inbox` | [`Inbox`, :206-208](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L206-L208) | `dsh-plugin-chat/index.js:267-272,915-925`; `dsh-plugin-chat-delivery/index.js:94-100`; smoke/load tests |
| GET | `/messages/read-cursor` | [`ReadCursor`, :226-231](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L226-L231) | `dsh-plugin-chat/index.js:876-882`; cursor tests |
| GET | `/messages/recent` | [`Recent`, :251-257](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L251-L257) | `dsh-plugin-chat/index.js:871-874`; smoke/load tests |
| GET | `/messages/search` | [`Search`, :264-273](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L264-L273) | `dsh-plugin-chat/index.js:298-305`; `smoke-chat-api.ps1:284` |
| GET | `/messages/last-timestamp` | [`LastTimestamp`, :280-283](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L280-L283) | `smoke-chat-api.ps1:307-314`; plugin tests; no production caller identified |
| GET | `/messages/scan-secrets` | [`ScanSecrets`, :285-292](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L285-L292) | No caller in pinned tree outside both controllers; **external consumers unknown**, route is not declared unused |

Важный side effect: GET `inbox` двигает server cursor, а `read-cursor` только читает его ([MessagesController.cs:206-208,223-248](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L206-L248)). Поэтому read-only replica нельзя назначить на `inbox`.

### 1.2 Agents — 6 routes

Controller root: [`[Route("agents")]`, AgentsController.cs:10-12](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L10-L12).

| Method | Route | Action / evidence | Known consumers in source |
|---|---|---|---|
| POST | `/agents/register` | [`Register`, :21-24](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L21-L24) | `dsh-plugin-chat/lib/agent-api.js:47-56`; smoke tests |
| POST | `/agents/deregister` | [`Deregister`, :26-29](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L26-L29) | `dsh-plugin-chat/lib/agent-api.js:60-68`; smoke tests |
| POST | `/agents/remove` | [`Remove`, :31-37](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L31-L37) | Domain/API tests only in tree; external consumers unknown |
| GET | `/agents/resolve` | [`Resolve`, :40-45](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L40-L45) | `Agents.IntegrationTests/AgentApiTests.cs:97`, `Chat.IntegrationTests/AgentSessionPostgresTests.cs:160`; other consumers unknown |
| GET | `/agents/current-session` | [`CurrentSession`, :48-53](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L48-L53) | `dsh-plugin-chat/lib/agent-api.js:28-44`; `index.js:724`; smoke/gRPC comparison tests |
| GET | `/agents?product=...` | [`List`, :56-60](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AgentsController.cs#L56-L60) | `dsh-plugin-chat/lib/agent-api.js:16-25` |

### 1.3 AccessControl — 11 routes

Controller root: [`[Route("access")]`, AccessController.cs:11-13](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L11-L13).

| Method | Route | Action / evidence | Known consumers in source |
|---|---|---|---|
| POST | `/access/write/grant` | [`GrantWrite`, :23-26](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L23-L26) | Dynamic plugin call `dsh-plugin-chat/index.js:190-198`; `smoke-microservices.mjs:91-98` |
| POST | `/access/write/revoke` | [`RevokeWrite`, :28-31](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L28-L31) | Same dynamic plugin call; tests |
| POST | `/access/read/grant` | [`GrantRead`, :33-36](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L33-L36) | Same dynamic plugin call; `smoke-chat-api.ps1:375` |
| POST | `/access/read/revoke` | [`RevokeRead`, :38-41](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L38-L41) | Same dynamic plugin call; tests |
| POST | `/access/delegations` | [`Delegate`, :43-48](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L43-L48) | `Chat.IntegrationTests/AccessControlPostgresTests.cs:71,92`; external consumers unknown |
| POST | `/access/delegations/revoke` | [`RevokeDelegation`, :51-56](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L51-L56) | `AccessControlPostgresTests.cs:84`; external consumers unknown |
| POST | `/access/managers` | [`Managers`, :59-65](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L59-L65) | `AccessControlPostgresTests.cs:226`; external consumers unknown |
| GET | `/access/rights` | [`Rights`, :68-73](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L68-L73) | `AccessControlPostgresTests.cs:120,146,189`; `AccessControl.ApiTests` service-token contract |
| GET | `/access/delegations` | [`Delegations`, :76-80](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L76-L80) | Query/API tests; external consumers unknown |
| GET | `/access/can-write` | [`CanWrite`, :83-87](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L83-L87) | Standalone Messages `HttpAccessVerdictClient.cs:23-24,31-36`; monolith uses in-process `CanWriteQuery` at `MessagesController.cs:66` |
| GET | `/access/can-read` | [`CanRead`, :90-94](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/AccessController.cs#L90-L94) | Standalone Messages `HttpAccessVerdictClient.cs:20-21,31-36`; monolith uses in-process `CanReadQuery` at `MessagesController.cs:36` |

### 1.4 Explicit non-controller endpoints — 3

| Method | Route | Evidence | Known consumers |
|---|---|---|---|
| GET | `/notifications/stream` | [`MapNotificationStream`, NotificationStreamEndpoint.cs:19-20](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Notifications/NotificationStreamEndpoint.cs#L19-L20) | Messages SSE: `dsh-plugin-chat/index.js:988-998`; `smoke-microservices.mjs:118-125` |
| GET | `/hc` | [`MapHealthChecks("/hc")`, Program.cs:211-213](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L211-L213) | `deploy-chat.sh:27-28,156-170`; smoke |
| GET | `/metrics` | [`MapPrometheusScrapingEndpoint("/metrics")`, ChatMetrics.cs:52-54](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Observability/ChatMetrics.cs#L52-L54) | Prometheus dashboards/config; no business caller |

Swagger services/UI middleware configured at `Program.cs:150-152,210`, но swagger JSON/UI assets не включены в controller totals и их live availability здесь не проверялась. Rust split не объявляет этот contract.

## 2. Standalone .NET API и фактические `ProjectReference`

Standalone projects — **параллельные composition roots**, а не библиотеки, подключённые к `Chat.Api`. `Chat.Api.csproj` не ссылается на `Messages.Api`, `Agents.Api`, `AccessControl.Api` или `Board.Api`.

| Project | Controller routes | Explicit operational | Direct `ProjectReference` (фактический список) |
|---|---:|---:|---|
| `Chat.Api` | 26 = Messages 9 + Agents 6 + Access 11 | 3 = SSE, `/hc`, `/metrics` | `Chat.Application`, `Chat.Agents.Domain`, `Chat.Storage` — [Chat.Api.csproj:27-31](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Chat.Api.csproj#L27-L31) |
| `Messages.Api` | 9, same methods/paths as monolith Messages — [MessagesController.cs:12-14,95-97,162-164,186-188,209-211,229-231,254-256,267-269,283-286,288-290](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Messages.Api/Controllers/MessagesController.cs#L12-L14) | 3 = Messages SSE, `/hc`, `/metrics` — [Program.cs:116-119](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Messages.Api/Program.cs#L116-L119) | `Chat.Shared`, `Messages.Application`, `Messages.Domain`, `Messages.DomainServices`, `Messages.InternalContracts`, `Messages.Storage` — [Messages.Api.csproj:20-27](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Messages.Api/Messages.Api.csproj#L20-L27) |
| `Agents.Api` | 7 = monolith 6 + `GET /agents/session-bindings` | 3 = registry SSE, `/hc`, `/metrics`; plus conditional dev-only gRPC below | `Chat.Shared`, `Agents.Application`, `Agents.Domain`, `Agents.DomainServices`, `Agents.InternalContracts`, `Agents.Storage` — [Agents.Api.csproj:26-33](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Api/Agents.Api.csproj#L26-L33) |
| `AccessControl.Api` | 11, same methods/paths as monolith Access | 2 = `/hc`, `/metrics` — [Program.cs:104-106](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/AccessControl.Api/Program.cs#L104-L106) | `Chat.Shared`, `AccessControl.Application`, `AccessControl.Domain`, `AccessControl.DomainServices`, `AccessControl.InternalContracts`, `AccessControl.Storage` — [AccessControl.Api.csproj:20-27](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/AccessControl.Api/AccessControl.Api.csproj#L20-L27) |
| `Board.Api` | 3, independent Board read API | 1 = `/hc` | **Нет ProjectReference**; only PackageReference — [Board.Api.csproj:8-13](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.Api/Board.Api.csproj#L8-L13) |

### Дополнительные standalone routes

- `GET /agents/session-bindings?product=...`: [`AgentSessionBindingsController`, :10-20](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Api/Controllers/AgentSessionBindingsController.cs#L10-L20). Known callers — `Agents.IntegrationTests/SessionBindingsTests.cs:55-72`; pinned plugin всё ещё содержит per-agent `current-session` fallback (`lib/agent-api.js:28-44`). Наличие batch route не доказывает переход потребителя на него.
- `POST /chat.agents.v1.AgentsQueryService/CurrentSession`: [`agents_query_v1.proto`, :6-21](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Api/Protos/agents_query_v1.proto#L6-L21). Это отдельный **dev-only opt-in gRPC binding**, включаемый только при `Development + GrpcPilot:Enabled`, с отдельным h2c listener ([Agents.Api/Program.cs:26-45,134-140](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Api/Program.cs#L26-L45)); не входит в HTTP totals и не заменяет REST.
- Board root [`[Route("api/boards/{product}")]`](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.Api/Controllers/QueryController.cs#L8-L12): `GET cards` (:23), `GET my-actions` (:28), `GET cards/{cardId}` (:33). POST/PATCH command routes отсутствуют. Известные вызовы — integration tests, например [BoardSnapshotTests.cs:29-65](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.IntegrationTests/BoardSnapshotTests.cs#L29-L65). Runtime Board client в pinned source не найден; external consumers unknown.

### Связь Messages / Agents / AccessControl / Board

1. **Монолит реально содержит три BC, но не Board.** `Program.cs` регистрирует `RegisterDependencies`, `RegisterAgentsDependencies`, `RegisterAccessDependencies` ([Program.cs:36-42](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L36-L42)), три Event Store и шесть Read Models (:77-106), подписки Messages/Agents/Access (:171-177). `Chat.Application` и `Chat.Storage` транзитивно связывают все три domain contracts ([Chat.Application.csproj:16-22](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Application/Chat.Application.csproj#L16-L22), [Chat.Storage.csproj:24-29](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Chat.Storage.csproj#L24-L29)).
2. **Messages → AccessControl:** в монолите это MediatR `CanReadQuery` / `CanWriteQuery`, не HTTP (`MessagesController.cs:32-37,45-73`). В standalone это реальный HTTP client к `access/can-read|can-write`, fail-closed ([HttpAccessVerdictClient.cs:8-9,20-49](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Messages.Api/Access/HttpAccessVerdictClient.cs#L20-L49)), base URL `Services:AccessControl` ([Messages.Api/Program.cs:82-87](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Messages.Api/Program.cs#L82-L87)).
3. **Messages → Agents и AccessControl → Agents:** фактического HTTP client в pinned `Messages.Api` / `AccessControl.Api` нет. Документированные желаемые зависимости не засчитаны как consumers.
4. **Board независим:** отдельный обязательный `ConnectionStrings:BoardDb` ([Board.Api/Program.cs:10-20](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.Api/Program.cs#L10-L20)); `BoardDbContext` прямо фиксирует «ни одной таблицы Chat» и default schema `board` ([BoardDbContext.cs:5-16](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.Api/Storage/BoardDbContext.cs#L5-L16)). Нет ProjectReference или route в `Chat.Api`, связывающего Board с Messages/Agents/Access.

## 3. Known consumers vs unknown external consumers

| Consumer в исходниках | Фактические зависимости | Ограничение вывода |
|---|---|---|
| `dsh-plugin-chat` | Messages send/inbox/search/recent/read-cursor + Messages SSE; Agents list/current-session/register/deregister + registry SSE; dynamic Access read/write grant/revoke (`index.js:195,235,271,304,872,879,920,992,1060`; `lib/agent-api.js:19,35,48,61`) | Source-level runtime client, не доказательство текущей установки или live connectivity |
| `dsh-plugin-chat-delivery` | `GET {baseUrl}/messages/inbox?role=...` ([index.js:94-108](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/dsh-plugin-chat-delivery/index.js#L94-L108)); configured external prefix `/chat` ([cordis.patch.yml:20-24](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/dsh-plugin-chat-delivery/cordis.patch.yml#L20-L24)) | **Уже несовместим с pinned Inbox contract:** pinned controller требует непустой `product` и возвращает 400 при его отсутствии ([MessagesController.cs:208-223](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Controllers/MessagesController.cs#L208-L223)), а caller передаёт только `role`. Нельзя считать этот consumer здоровым или удалить route |
| Standalone `Messages.Api` | Internal service consumer `AccessControl.can-read/can-write`; URL и bearer задаются `Services:*` | Fail-closed при HTTP/transport/JSON error; миграция только Messages без доступного AccessControl ломает write/cross-product read |
| `9-tests/scripts/smoke-chat-api.ps1` | `/hc`, Messages send/recent/search/inbox/last-timestamp/read/attachments, Access read/grant | Test consumer, не список внешних production integrations |
| `tools/smoke-microservices.mjs` | Separate bases Messages :8090, Agents :8091, Access :8092 ([lines 1-13](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/tools/smoke-microservices.mjs#L1-L13)); Agents register/current/deregister, Access grant, Messages send/recent/SSE | Подтверждает ожидаемый split route layout, не live result |
| `loadtest_k3s.py`, `loadtest_visibility.py` | Messages send/recent/inbox (`loadtest_k3s.py:87-90`; `loadtest_visibility.py:84,107,175`) | Нагрузочные/test consumers |
| `Agents.IntegrationTests`, `Board.IntegrationTests`, `GrpcCurrentSessionProbe` | Agents session-bindings/REST/gRPC; Board cards/my-actions/card | Executable contract consumers; Board/gRPC production dependency из этого не следует |
| C# `Chat.ApiTests`, `Chat.IntegrationTests`, `Messages.IntegrationTests` | Contract calls ко всем основным Messages/Agents/Access groups | Тесты не заменяют inventory внешних callers |

**Unknown external consumers:** pinned repository не содержит реестра всех установленных plugins, MCP clients, ручных MCP/HTTP integrations, dashboard alerts, curl scripts или сторонних систем. Поэтому ни один route, включая `scan-secrets`, `remove`, `resolve`, `managers`, `rights`, `delegations`, Board и Swagger, нельзя объявить неиспользуемым только по отсутствию in-repo caller. Для cutover нужен фактический access-log/client census; этот документ его не подменяет.

## 4. Compose / k8s / proxy / deploy — только фактические артефакты

### 4.1 Pinned .NET repository

| Artifact | Что фактически задаёт | Route/DSN consequence |
|---|---|---|
| `docker/docker-compose.single.yml` | Один `chat-app`, host `8080:8080`, одинаковые `CommandDb`/`ReadDb` на Database `chat` ([lines 7-20](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/docker/docker-compose.single.yml#L7-L20)) | Нет route prefix; controller roots остаются `/messages`, `/agents`, `/access` |
| `docker/docker-compose.budget-cqrs.yml` | Один процесс, тот же shared Database `chat` для Command/Read ([lines 3-20](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/docker/docker-compose.budget-cqrs.yml#L3-L20)) | Это поддерживаемый монолитный профиль; не путать с Rust split-CQRS |
| `docker/docker-compose.cqrs.yml` | Файл сам помечен **SCAFFOLD — не запускать**: Command :8080 + Query :8081, Mongo Event Store + PostgreSQL Read/EventBus ([lines 3-14,16-53](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/docker/docker-compose.cqrs.yml#L3-L53)) | Не evidence работающего CQRS: pinned `Chat.Api` делает fail-fast для `Cqrs`; Mongo/Postgres EventBus не реализованы |
| `docker/docker-compose.ceqrs.yml` | Файл сам помечен **SCAFFOLD — не запускать**: Command/Event/Query, Mongo + Kafka + Scylla ([lines 3-16,18-72](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/docker/docker-compose.ceqrs.yml#L3-L72)) | Не evidence работающего CEQRS: pinned `Chat.Api` делает fail-fast для `Ceqrs`; distributed deployments не реализованы |
| `deploy/microservices/docker-compose.yml` | Access :8092 + `ACCESS_DB`; Agents :8091 + `AGENTS_DB`; Messages :8090 + `MESSAGES_DB`; `Services__AccessControl=http://chat-accesscontrol:8092/` ([lines 7-65](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/deploy/microservices/docker-compose.yml#L7-L65)) | Three separate service bases; `.env.example:6-8` задаёт `chat_access`, `chat_agents`, `chat_messages`. Нет proxy/container для сохранения единого legacy base URL |
| `7-deploy/deploy-chat.sh` | Монолитный Podman deploy, loopback host :8090 → container :8080, shared Database `chat`, health `/hc` ([lines 25-28,141-170](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/7-deploy/deploy-chat.sh#L141-L170)) | Rollback режим возвращает previous image, но не откатывает schema/data; rollback `podman run` не повторяет DSN/auth environment и не имеет post-rollback health gate (:67-85) |
| `7-deploy/scripts/cutover-three-services.sh` | Переписывает только `Database=` на `chat_access/chat_agents/chat_messages`, задаёт `Commands`/`ReadModel` и поднимает 3 services ([lines 25-46,52-69](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/7-deploy/scripts/cutover-three-services.sh#L25-L69)); ожидает уже настроенный edge `/agents/hc` (:72-76) | Скрипт не создаёт proxy и не копирует Event/Read Stores. `rollback` лишь останавливает split и запускает old container (:85-92), **без reverse data sync**; fallback `podman run` не задаёт network/ports/DSN/auth и health только печатается без assert |
| `9-tests/k8s/chat-rust-k3s.yaml`, `chat-rust-bcqrs-k3s.yaml`, `chat-cqrs-app.yaml`, `chat-cqrs-db.yaml` | Test/benchmark manifests для Rust, Services без Ingress; CQRS отдельно `messages-command` и `messages-query` ([chat-cqrs-app.yaml:45-50,85-91](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/9-tests/k8s/chat-cqrs-app.yaml#L45-L91)); DB manifest задаёт command/read-primary/read-standby и `pg_basebackup -R` ([chat-cqrs-db.yaml:1-3,99-138](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/9-tests/k8s/chat-cqrs-db.yaml#L1-L138)) | Это не .NET production deployment и не evidence live routes |

**Proxy evidence.** В pinned tree нет versioned Caddyfile/nginx config, который можно было бы назвать действующим proxy. Есть runbook `7-deploy/runbooks/service-decomposition-infra.md` с историческими Caddy instructions: `/agents/notifications/stream*` → Agents, `/agents*` без strip, `/access*` → Access, `/messages*` + `/notifications/stream*` → Messages ([lines 155-173](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/7-deploy/runbooks/service-decomposition-infra.md#L155-L173)). Это **runbook, не проверенный active config**. Он упоминает Messages :8095, тогда как executable cutover/compose используют :8090; фактический target CD обязан сверить, а не выбрать порт по документу. Отдельный старый пример `7-deploy/runbooks/deploy-chat.md:34` содержит `/api/v1/messages`; такого controller prefix в pinned source нет, поэтому пример не включён в фактический route inventory.

`/chat` — внешний prefix только в конкретной client/runbook конфигурации, не в controllers. `dsh-plugin-chat-delivery` задаёт base `...:8443/chat`; обычный `dsh-plugin-chat` задаёт local base без prefix и отдельный `sse.agentsUrl = .../agents` ([cordis.patch.yml:18-31](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/dsh-plugin-chat/cordis.patch.yml#L18-L31)). Поэтому stripping/rewrite обязан быть доказан фактическим proxy config; переносить `/chat` в backend routes нельзя.

### 4.2 Rust baseline

- `docker-compose.single.yml` и `docker-compose.budget-cqrs.yml` поднимают **только Messages + PostgreSQL**, с development/bypass comments и URL DSN ([budget compose:1-32](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/docker-compose.budget-cqrs.yml#L1-L32)). Они не являются four-service production compose.
- `deploy/cqrs/command.yaml` и `query.yaml` создают два Services `messages-command` и `messages-query`, оба container :8080, без Ingress/gateway ([command.yaml:20-59](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/deploy/cqrs/command.yaml#L20-L59), [query.yaml:16-51](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/deploy/cqrs/query.yaml#L16-L51)). В `deploy/` baseline нет compose/proxy для Agents + AccessControl + Board + Messages как единого legacy frontend.

## 5. Rust split routes: что совместимо и где нужен gateway

«Совместимо» ниже означает **совпадение method/path и наличие storage identifiers**, а не автоматически доказанные auth/DTO/live parity. Для всех routes остаются обязательными differential smoke и consumer census.

### 5.1 Messages

Rust `controllers/mod.rs` объявляет все 9 legacy methods/paths: commands :25-32, queries :35-45 ([controllers/mod.rs](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/controllers/mod.rs#L25-L47)); operational `/hc`, `/health`, conditional `/notifications/stream`, `/metrics` — :42-55.

| Rust profile | Фактические routes | Вывод |
|---|---|---|
| `BudgetCqrs` | Все 9 Messages + Messages SSE + `/hc` + `/health` + `/metrics` в одном host (`controllers::router`) — [budget_cqrs.rs:185-200](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/budget_cqrs.rs#L185-L200) | **Path-compatible с standalone Messages.Api** при правильных DSN/Auth/Access URL. Не заменяет Agents/Access/Board и не покрывает единый Chat.Api без routing |
| `Cqrs`, role `command` | Только send, attachments, read, **mutating inbox** + `/hc` + `/health`; queries/SSE/metrics не монтируются — [budget_cqrs.rs:193-200](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/budget_cqrs.rs#L193-L200) | Для сохранения legacy Messages base нужен gateway к command + query |
| `Cqrs`, role `query` | read-cursor, recent, search, scan-secrets, last-timestamp + Messages SSE/metrics + `/hc` + `/health` — [replica_query.rs:36-58](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/replica_query.rs#L36-L58) | Только hot standby; `pg_is_in_recovery()` обязателен и migrated Read Store проверяется (:64-87). Не drop-in для shared primary |

Pinned `Chat.Api` при `DeploymentProfile=Cqrs|Ceqrs` явно бросает `NotSupportedException` и поддерживает только `Single/BudgetCqrs` ([Program.cs:44-50](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L44-L50)). Поэтому Rust `Cqrs` — другой deployment architecture, **не backward-compatible replacement** pinned монолита; gateway и отдельные primary/standby DSN обязательны.

### 5.2 Agents

Все 7 standalone HTTP routes совпадают: register/deregister/remove/resolve/current-session/list/session-bindings — [Rust `agents-api/src/host.rs:51-58`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/agents/crates/agents-api/src/host.rs#L51-L58). `/hc`, `/health`, `/metrics` также есть (:64-71).

- Registry SSE объявлен как **`/notifications/stream`**, а не `/agents/notifications/stream` (:59). У Messages тот же backend path. Следовательно, при едином legacy входе нужен ordered gateway: внешний `/agents/notifications/stream` → rewrite в Agents `/notifications/stream`; внешний `/notifications/stream` → Messages. Нельзя без разбора strip `/agents` у business routes: они должны сохранить `/agents/*`.
- HTTP POST stub `/chat.agents.v1.AgentsQueryService/CurrentSession` возвращает 401/404 и не является gRPC service (:60-63,79-85). Настоящий gRPC поднимается отдельным opt-in loopback listener только при pilot env ([main.rs:9-28](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/agents/crates/agents-api/src/main.rs#L9-L28)). Для REST consumers он не нужен; для gRPC consumer требуется отдельный h2c route, не обычный HTTP path rewrite.

### 5.3 AccessControl

Все 11 methods/paths совпадают: [Rust `access-control-api/src/host.rs:73-84`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/access-control/crates/access-control-api/src/host.rs#L73-L84); `/hc`, `/health`, `/metrics` — :85-93. Сервис можно выставить напрямую под `/access/*` своего base. Для единого legacy base нужен gateway либо per-service client configuration. Messages Rust поддерживает HTTP `CHAT_ACCESS_CONTROL_URL` / `Services__AccessControl` и optional gRPC, при `AuthMode != bypass` требуется Access token ([Messages `main.rs:123-167`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/main.rs#L123-L167)).

### 5.4 Board

Три Board methods/paths совпадают: `/api/boards/{product}/cards`, `/my-actions`, `/cards/{card_id}` ([Rust `board-api/src/host.rs:34-43`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/board/crates/board-api/src/host.rs#L34-L43)). `/hc` и `/health` есть; `/metrics` и write routes отсутствуют, как и в pinned Board (`/metrics` отсутствовал и там). При выделенном Board base gateway не нужен; для объединения с legacy hostname нужен route `/api/boards/*` → Board. Board не должен попасть catch-all в Messages.

### 5.5 DSN и physical storage compatibility

| Service | .NET pinned | Rust baseline | Совместимость / gateway и CD |
|---|---|---|---|
| Messages | `ConnectionStrings:CommandDb`, `ReadDb`; schemas configurable, defaults `Commands`/`ReadModel` ([Chat.Api/Program.cs:52-58](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L52-L58)); shared DB supported | Budget требует `CHAT_POSTGRES_URL` **и** `CHAT_READ_POSTGRES_URL`; Single read fallback = command ([main.rs:20-24,71-104](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-api/src/main.rs#L20-L104)); SQL hardcodes `Commands`/`ReadModel` | Same identifiers при default schemas. .NET `Host=...;Database=...` нельзя считать готовым Rust env: code передаёт URL прямо в `sqlx::PgPool::connect`; compose показывает `postgres://...`. Нестандартные .NET schema names требуют adapter/migration, не gateway |
| Agents | Separate `AGENTS_DB` в compose; `Commands`/`ReadModel` | `CHAT_POSTGRES_URL` обязателен, `CHAT_READ_POSTGRES_URL` optional→command ([Agents `main.rs:9-20`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/agents/crates/agents-api/src/main.rs#L9-L20)) | Same physical table names. DSN conversion + actual data/replay check; single writer per store |
| AccessControl | Separate `ACCESS_DB`; `Commands`/`ReadModel` | Same env/fallback semantics ([Access `main.rs:4-15`](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/access-control/crates/access-control-api/src/main.rs#L4-L15)) | Same physical table names. HTTP/gRPC verdict client настраивается в Messages отдельно |
| Board | `ConnectionStrings:BoardDb`, schema `board`, no Chat tables | `CHAT_BOARD_POSTGRES_URL` **или** `ConnectionStrings__BoardDb`; Npgsql string нормализуется в URL ([config.rs:14-20,113-158](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/board/crates/board-api/src/config.rs#L113-L158)) | Same independent schema/tables. Gateway нужен только для общего hostname, не для storage |

Общие Event Store identifiers подтверждены .NET migration `Commands.DomainEvents/Snapshots/AggregateStates` ([InitialEventStore.cs:18-57](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/20261119120000_InitialEventStore.cs#L18-L57)) и DTF `0001_init.sql:1-40`. DTF добавляет additive `IX_DomainEvents_BoundedContext_Version_Id` и сразу unique `IX_DomainEvents_CorrelationToken`; существующие таблицы его baseline **не ALTER-ит** — `store.rs:33-40` прямо требует normal migration tool для upgrades.

**BoundedContext — не выводить только из class description.** В pinned factories persisted value = `domainEvent.ContextName` (`AgentDomainEventEntryFactory.cs:19-33`, `AccessDomainEventEntryFactory.cs:19-33`). .NET golden, снятые с этого же SHA, фиксируют фактические `IAgents` и `IAccessControl` (`docs/Discovery/Agents/golden/domain-events.json:6,17,28`; `AccessControl/golden/domain-events.json:6,17,28`), совпадающие с Rust `AGENTS_CONTEXT` / `ACCESS_CONTROL_CONTEXT` (`services/agents/.../lib.rs:15-22`, `services/access-control/.../lib.rs:19-28`). Messages использует `Chat` (`Chat.Domain/IChat.cs:13-19`; Rust `chat-domain/src/lib.rs:14-22`). Это поддерживает identifier compatibility, но не отменяет bidirectional replay на копии фактической БД.

## 6. Rollback evidence

### 6.1 Additive / backward-compatible schema changes — с ограничениями

«Backward-compatible» здесь означает, что pinned current binary уже содержит соответствующий mapping и additive objects не требуют удаления старых колонок. Для более старого binary совместимость нужно доказывать отдельно.

| Migration / object | Фактическое действие | Rollback вывод |
|---|---|---|
| `20261201000000_InboxProduct` | Nullable `inbox.Product` + index — [InboxProduct.cs:17-27](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/20261201000000_InboxProduct.cs#L17-L27) | Additive. Не смешивать с последующим необратимым backfill |
| `20261203150000_AuthorizationReadModels` | Creates `agents`, `agent_access`, `delegation_audit` и их indexes — [AuthorizationReadModels.cs:13-52](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/AuthorizationReadModels.cs#L13-L52) | Additive tables для shared monolith. EF `Down` DROP TABLE не использовать как rollback после появления данных |
| Standalone `20261213000000_InitialAgentsReadModel` | Creates Agents + reservations + unique session indexes — [InitialAgentsReadModel.cs:13-42](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Storage/Migrations/InitialAgentsReadModel.cs#L13-L42) | Physical names совпадают с Rust `agents/0001`; unique constraints требуют preflight данных |
| `20261203120000_IntegrationEventLog` | Adds `inbox.Version` default, creates `integration_events` + unique Sequence — [IntegrationEventLog.cs:13-27](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/IntegrationEventLog.cs#L13-L27) | Schema additive, но Version backfill и новые SSE rows остаются; rollback требует cursor/high-watermark check. `Down` удаляет только log table, не Version |
| `20261214000000_RegistryEvents` | Creates `ReadModel.registry_events`, identity Sequence + unique constraint — [RegistryEvents.cs:13-25](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Agents.Storage/Migrations/RegistryEvents.cs#L13-L25) | Additive table; совпадает с Rust `agents/0001:25-31`. Не удалять при возврате binary, если нужен replay/audit |
| Board `20261214000000_InitialBoardReadStore` / Rust `0001_board_read_store` | Независимые `board.board_sync`, `board_generation`, `board_card` + indexes — [.NET :10-46](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Board.Api/Storage/Migrations/InitialBoardReadStore.cs#L10-L46), [Rust :1-38](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/board/crates/board-storage/migrations/0001_board_read_store.sql#L1-L38) | Additive/idempotent baseline вне Chat schema. Rust rollback = остановить новый poller, затем вернуть старый; generations не удалять. .NET `Down` DROP TABLE не использовать |

### 6.2 Односторонние backfill / type / unique changes — простой old binary не откатывает

| Migration | Почему нельзя считать простым rollback |
|---|---|
| `20261201150000_BackfillInboxProduct` | `NULL → 'Chat'`; `Down` намеренно пустой, потому что происхождение значений уже неотличимо — [BackfillInboxProduct.cs:13-23](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/BackfillInboxProduct.cs#L13-L23). Old binary может читать table, но **данные не возвращаются** к pre-migration state |
| `20261201000001_JsonColumnsToJsonb` | Messages `To/Attachments/ExtendedFields/ReadReceipts`: `text → jsonb` — [JsonColumnsToJsonb.cs:17-26](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/20261201000001_JsonColumnsToJsonb.cs#L17-L26). Это не additive change. `Down` умеет обратный type cast (:29-37), но pre-jsonb binary/query compatibility и данные нужно проверять; простой image swap не доказывает чтение |
| `20261201120000_DomainEventsCorrelationTokenUnique` | DROP non-unique + CREATE UNIQUE на всём `Commands.DomainEvents` — [migration :16-25](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/20261201120000_DomainEventsCorrelationTokenUnique.cs#L16-L25). Duplicates не чинятся миграцией: deploy может упасть. Старый writer, допускающий duplicate token, на сохранённом unique index получит ошибки; удаление constraint ради rollback меняет invariant |
| `20261202153000_AddresseeProductRouting` | Adds `SourceProduct`, backfills inbox, преобразует `To` string[] → `{Product,Role}` и receipt shape — [migration :13-49](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/AddresseeProductRouting.cs#L13-L49). `Down` пустой (:51-54). Pre-routing old binary может не понять новый JSON; возврат pinned current binary не восстанавливает прежнюю форму |
| `20261202120000_LastReadProduct` | Adds/backfills **NOT NULL** `Product`, unique `(Product,Role)`, создаёт global copy каждого Chat cursor — [migration :13-34](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/LastReadProduct.cs#L13-L34). Pre-product binary может писать без Product и нарушать constraint. `Down` DROP column (:36-41) теряет per-product cursors; не rollback strategy |
| `20261211130000_AgentSessionUniqueness` / Rust `0002_agent_session_uniqueness` | Детерминированно выбирает winner и остальным ставит `SessionId=NULL, RegisteredAt=NULL, State=Unbound`, затем partial unique + reservations unique — [.NET :13-42](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/AgentSessionUniqueness.cs#L13-L42), [Rust :1-17](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/agents/crates/agents-storage/migrations/0002_agent_session_uniqueness.sql#L1-L17). **Unbound losers не восстанавливаются `Down`.** Rust повторяет cleanup на каждом startup |
| `20261207160000_GrantExpiry` / Rust Access `0002_grant_expiry` | Добавляет `expiresAt=1796774399000` во все legacy read/write grants — [.NET :13-24](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Storage/Migrations/GrantExpiry.cs#L13-L24), [Rust :1-9](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/access-control/crates/access-control-storage/migrations/0002_grant_expiry.sql#L1-L9). .NET `Down` удаляет `expiresAt` у **всех**, включая новые осмысленные сроки (:26-33); это потеря semantics, а не безопасный rollback. Rust повторяет backfill при startup |

Initial `Down` у Event/Read Stores и Authorization/Board — destructive DROP TABLE; он не рассматривается как способ возврата binary.

### 6.3 Migration runner evidence — CD нельзя полагаться на «уже применено»

1. .NET при старте вызывает EF `Database.Migrate()` для Command и Read contexts ([Chat.Api/Program.cs:160-166](https://github.com/Ekstrem/Chat/blob/af970aeb3aaa2ea550213a4a21487460711341fb/src/Chat.Api/Program.cs#L160-L166)).
2. Rust Messages использует `sqlx::migrate!("./migrations")` ([postgres_read.rs:353-363](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/crates/chat-storage/src/postgres_read.rs#L353-L363)); его history не совпадает с EF history. `0001_read_store.sql` уже содержит current columns/tables и `CREATE TABLE IF NOT EXISTS`; на старой существующей table он не добавит недостающие columns автоматически. CD должен сравнить физический schema, а не только migration history.
3. Rust Agents и AccessControl вызывают `sqlx::raw_sql(include_str!(...))` последовательно при каждом `migrate()` ([Agents postgres_read.rs:24-35](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/agents/crates/agents-storage/src/postgres_read.rs#L24-L35), [Access postgres_read.rs:27-36](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/access-control/crates/access-control-storage/src/postgres_read.rs#L27-L36)). Board также raw SQL ([board-storage/lib.rs:70-74](https://github.com/Ekstrem/Chat.Rust/blob/8c3f9307992350aa01c63220c360d91118620e84/services/board/crates/board-storage/src/lib.rs#L70-L74)). Наличие `IF NOT EXISTS` не означает full schema upgrade.
4. DTF Event Store baseline тоже raw SQL и явно «Existing tables are not altered» (`dtf-commandrepo-postgres/src/store.rs:33-40`). Нужны фактические `information_schema`/`pg_indexes` checks, duplicate preflight и backup restore test.

### 6.4 Обязательные CD checks перед переключением и перед возвратом old binary

- Зафиксировать artifact SHA/digest и **фактические DSN/database/schema**, включая отсутствие нестандартных `EventStore:SchemaName` / `ReadStore:SchemaName`; для Messages/Agents/Access преобразовать Npgsql DSN в поддерживаемый `postgres://...`.
- Сделать backup + доказанный restore. Проверить physical columns/types/PK/indexes, EF/sqlx histories, duplicates `CorrelationToken`, duplicate active `SessionId`, NULL/legacy JSON shapes **до** startup миграций.
- Только **one writer per Event Store**; dual-write запрещён как непроверенный режим. Drain HTTP/gRPC/projection/poller, зафиксировать `(Id,Version)`, `CorrelationToken`, Agents reservations, `integration_events.Sequence`, `registry_events.Sequence`, Board generation/epoch.
- Доказать bidirectional replay `.NET ↔ Rust` и clean Rebuild == incremental на копии каждого target store; golden files полезны, но не заменяют проверку фактического dataset и `BoundedContext`.
- Отдельно проверить data movement `chat → chat_messages/chat_agents/chat_access` и обратный путь. Текущий `cutover-three-services.sh rollback` не синхронизирует новые writes в старую `chat`; после split-traffic простой start old binary может показать stale data.
- Проверить сам rollback command на production-like fixture: `deploy-chat.sh --rollback` должен получить прежние DSN/auth env и пройти health/round-trip; fallback `podman run` в `cutover-three-services.sh` требует network, published port, DSN/auth и обязательной health проверки, которых в script нет.
- Не выполнять деструктивный EF `Down`. Откат data rewrite — restore/forward migration с явными rules, не old binary поверх непроверенной schema.
- Проверить actual rendered proxy: order SSE matchers, `/agents` business paths без strip, rewrite только Agents SSE, `/chat` prefix при наличии, Board `/api/boards/*`, command/query routes для Rust Cqrs, independent health каждого service. Runbook port :8095 vs executable :8090 закрыть фактическим config.
- Прогнать полный auth/contract smoke после dev и повторный round-trip после rollback: send → recent/search → inbox/read-cursor, read/attachments, Agents register/current/session-bindings, Access verdict/grants, Messages+Agents SSE reconnect/replay, Board authenticated reads. Health-only smoke не доказывает consumer compatibility.

## 7. Route totals

Operational totals — только явно найденные SSE/health/metrics; Swagger assets не включены. gRPC указан отдельно. Rust disabled HTTP gRPC stub не посчитан как рабочий RPC.

| Stack | Controller / business routes | Explicit operational routes | Total HTTP method+path | Дополнительно |
|---|---:|---:|---:|---|
| Pinned `Chat.Api` | 26 (Messages 9 + Agents 6 + Access 11) | 3 | **29** | Board отсутствует |
| Pinned standalone `Messages.Api` | 9 | 3 | **12** | — |
| Pinned standalone `Agents.Api` | 7 | 3 | **10** | +1 conditional dev-only gRPC method |
| Pinned standalone `AccessControl.Api` | 11 | 2 | **13** | — |
| Pinned standalone `Board.Api` | 3 | 1 | **4** | — |
| **All pinned standalone** | **30** | **9** | **39** | +1 conditional gRPC |
| Rust Messages `BudgetCqrs` | 9 | 4 (SSE, hc, health, metrics) | **13** | Rust Single имеет те же 9 + hc/health, но SSE/metrics не монтируются |
| Rust Messages `Cqrs command` | 4 | 2 (hc, health) | **6** | Требует query host/gateway |
| Rust Messages `Cqrs query` | 5 | 4 (SSE, metrics, hc, health) | **9** | Только hot standby |
| Rust Agents | 7 | 4 | **11** | +1 opt-in gRPC; disabled HTTP stub не counted |
| Rust AccessControl | 11 | 3 | **14** | Optional separate gRPC listener не добавлен в legacy total |
| Rust Board | 3 | 2 | **5** | Без metrics/write routes |
| **Rust four-service split (Messages BudgetCqrs)** | **30** | **13** | **43** | Сохранение одного legacy base требует routing; `/health` additive |

## 8. Open blockers

| ID | Blocker до cutover/rollback | Какое evidence нужно |
|---|---|---|
| B-01 | **Полный external consumer set неизвестен.** In-repo callers не доказывают отсутствие других clients | Access-log/client census по всем 29 Chat.Api + standalone/Board routes; никаких deprecation выводов из одного source tree |
| B-02 | **Один base URL и два SSE не совпадают с four-service layout.** Messages и Agents оба используют backend `/notifications/stream`; Board независим; `/hc`/`/metrics` нельзя автоматически «разделить» | Versioned rendered gateway config + tests order/rewrite/no-strip, Messages and Agents SSE reconnect/replay, `/chat` prefix при использовании, Board route и per-service health |
| B-03 | **Pinned delivery caller не передаёт обязательный `product` в Inbox** | Исправленный consumer или доказанный совместимый adapter; 2xx и cursor-side-effect test. Текущий pinned source предсказывает 400 |
| B-04 | **DSN и data split не drop-in.** .NET Npgsql strings vs Rust URL; separate `chat_*`; cutover rollback не имеет reverse sync | Validated env, physical DB map, full Event+Read Store migration/reverse-recovery procedure и fresh-data check после rollback |
| B-05 | **Односторонние data/type/unique migrations.** Особенно addressee JSON, cursor Product, Agent unbind, grant expiry, global CorrelationToken unique | Backup/restore evidence, duplicate/schema preflight, old-binary read/write test; запрет destructive `Down` |
| B-06 | **EF, sqlx migration runner и повторяемые raw SQL не образуют общую migration history.** `IF NOT EXISTS` не апгрейдит старую table | Actual `information_schema`/index diff + controlled migration plan; повторный startup идемпотентен на production-like legacy fixture |
| B-07 | **Два writers / расходящиеся projections и SSE logs могут испортить rollback** | Drain + single-writer evidence, high-watermarks CorrelationToken/Version/SessionId/Sequence/generation, bidirectional replay и Rebuild equality |
| B-08 | **Rust `Cqrs` не поддерживаемый pinned .NET profile и требует separate command/read primary + hot standby query** | Осознанный architecture choice, primary/standby proof и gateway command/query. Для drop-in Messages рассматривать BudgetCqrs, не Cqrs |
| B-09 | **Нет versioned active proxy config; runbook :8095 противоречит executable :8090** | Фактический artifact/config digest и route smoke на целевом окружении; до этого live/prod route availability остаётся unknown |
| B-10 | **Path parity не равен auth/DTO/stream parity** | Differential tests known consumers, включая anonymous onboarding, service scopes, 400/401/403/404/409, UTF-8/correlation, SSE cursor semantics и Board freshness/error behavior |
| B-11 | **Rollback scripts не доказывают работоспособный старый runtime.** Отсутствуют env/network/health гарантии в двух fallback paths | Production-like rollback drill с сохранённым env, network/port mapping, обязательными `/hc` и business round-trip; успешный `podman run/start` сам по себе не принимать как recovery |

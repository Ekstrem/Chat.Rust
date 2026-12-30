# Messages / legacy consumers — test-case parity .NET → Rust

## 1. База, границы и правила статусов

- **.NET baseline:** `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, все тестовые `.cs` в `src/Chat.ApiTests` и `src/Chat.IntegrationTests`; factories, harnesses, logger/repository stubs, helpers и `obj` не содержат test cases и не включены. Рабочие копии тестов не отличаются от pinned commit (`git diff --name-only af970ae -- ...` пуст).
- **Фактический .NET run:** [baseline-results.json](golden/baseline-results.json) фиксирует **Chat.ApiTests 47/47 PASS** и **Chat.IntegrationTests 101/101 PostgreSQL PASS** через direct reflection xUnit runner с исходными Release assembly locations/content roots. Это baseline .NET, не Rust receipt.
- **Rust snapshot:** базовый `a7ab61688ee785a18fdf5e81e0552f082d9069ef` плюс текущие изменения рабочего дерева; scan-secrets пересмотрен по фактическим новым файлам `crates/messages-application/src/scan_secrets.rs` и `crates/messages-api/tests/scan_secrets.rs`. Просмотрены `crates/messages-api/tests/*`, `crates/messages-tests/tests/*`, `crates/messages-domain*/tests/*`; из `services/access-control` и `services/agents` использованы только tests, относящиеся к сценариям совмещённого legacy-хоста. Unit tests из `src` вне указанного scope не повышают статус, **кроме явно добавленных последующими уточнениями lead** notification tests в `messages-storage/src/integration_log.rs`, command tests в `messages-domain-services/src/bus_adapter.rs` и `messages-application/src/commands.rs`, а также двух metrics tests в `messages-api/src/metrics.rs`.
- **Исходный audit не запускал тесты; последующие execution bullets фиксируют отдельные фактические runs.** `Mapped` означает source/assertion mapping, а не PASS. `†` означает, что Rust test имеет `#[ignore]` и требует явного PostgreSQL/fixture run; само наличие такого test definition не является execution evidence.
- **Scan-secrets execution:** [scan-secrets-results.json](golden/scan-secrets-results.json) фиксирует **4/4 PostgreSQL suites PASS, failed=0**. Это переданный receipt фактического run, а не rerun данного audit; полнота каждого .NET case ниже проверена отдельно по assertions и не принята из summary `dotnetCasesCovered=19` без проверки.
- **Migrations execution:** [migration-results.json](golden/migration-results.json) фиксирует **Messages 3/3 + AccessControl 1/1 PostgreSQL suites PASS, failed=0** после legacy-seeded data migrations. Это переданный receipt фактического run, а не rerun данного audit; каждый из пяти .NET cases сопоставлен ниже по фактическим assertions.
- **Notifications execution:** [notification-results.json](golden/notification-results.json) фиксирует **storage unit hub+translation PASS, notifications PostgreSQL 3/3 PASS (включая 61-second stream), budget recovery 4/4 PASS** и `byteEquivalentPayload=true`. Это переданный receipt фактического run, а не rerun данного audit; каждый из шести новых mappings проверен по исходному коду assertions.
- **Text integrity + correlation-token execution:** фактический explicit targeted PostgreSQL run `text_integrity.rs` + `correlation.rs` — **10/10 PASS** (`text_integrity` 7/7, `correlation` 3/3, failed=0, 0 ignored после `--ignored`). Каждый test создал unique DB через `DTF_TEST_POSTGRES`. Это execution evidence только для двух обновлённых ниже групп, не для Transport/Metrics/других suites.
- **Projection/query/replay execution:** фактический targeted run новых `projection_parity` targets дал **in-memory/API 12/12 PASS** и на свежей disposable PostgreSQL БД **messages-tests 15/15 + messages-api 4/4 PASS, failed=0** через `--ignored --test-threads=1`; повторный final run также зелёный, временные БД удалены. Targeted clippy `-D warnings` и fmt обоих новых test files PASS. Это execution evidence для 25 mappings ниже, а не доказательство других групп или полного workspace fmt.
- **Legacy authorization execution:** переданный lead receipt после исправления трёх найденных production-дефектов фиксирует **`api:auth_parity` 5/5 PostgreSQL PASS, `ac:auth_parity` 5/5 PostgreSQL PASS и `agents:auth_parity::legacy_session_duplicates_are_deduplicated_before_unique_index` 1/1 PostgreSQL PASS**. Это фактические повторные прогоны lead, не rerun данного audit; assertions всех 28 scoped cases ниже сопоставлены отдельно.
- **Commands/idempotency execution:** переданный lead receipt после усиления assertions фиксирует **`tests:full` 5/5 PASS, `tests:pg` 1/1 PostgreSQL PASS, `messages-application` lib 2/2 PASS** и green BusAdapter warning test. Это фактические прогоны lead, не rerun данного audit; все семь mappings ниже проверены по фактическим original-id, per-token, UNIQUE indexdef и result assertions.
- **ReadCursor/TraceRule execution:** переданный lead receipt фиксирует **оба targeted runs PASS** после добавления post-send/pre-inbox null cursor и structured-log assertions. Это фактические прогоны lead, не rerun данного audit; mappings проверены по фактическому коду `http_api.rs` и `budget_cqrs.rs`.
- **Metrics execution и exclusions:** переданный lead receipt фиксирует **`api:metrics::postgres_scrape_contains_only_real_portable_metric_families` 1/1 real PostgreSQL PASS, `messages-api` lib 11/11 PASS, targeted clippy `-D warnings` PASS**. Owner отдельно разрешил exclusion **только** для `process_runtime_dotnet_` и `kestrel_`; это две platform-specific families внутри одного .NET case, не два exclusion cases и не Rust port. Других exclusions нет.
- **Mapped:** все существенные исходные observable assertions сохранены одним или явно перечисленными Rust tests (Combined). Эквивалентный более сильный assertion, например `event_count=0` вместо mock `provider.Calls=0`, указан явно.
- **Covered by Mapped + Approved exclusion:** все portable assertions сохранены, а строго named platform-specific families исключены прямым owner approval. Excluded assertion не выдаётся за буквальный Rust port.
- **Missing:** сценарий просмотрен, но полного набора assertions нет. Частичное совпадение не повышается до Mapped; недостающие HTTP/body/DB/concurrency/migration проверки перечислены в строке.
- **Unreviewed:** исходник или Rust evidence не просмотрен. В этом audit таких строк нет.
- **Unexecuted:** mapped/covered case без соответствующего execution receipt. После Metrics lead receipts — 0; локальный rerun этого audit не подменяет receipts.
- Число Rust tests не используется как доказательство parity. Один Rust test может покрывать несколько .NET cases, а один .NET case может требовать нескольких Rust tests.

### Обозначения Rust targets

Префикс обозначает файл; после `::` записано фактическое имя test function.

| Префикс | Rust file |
|---|---|
| `api:http_api`, `api:budget_auth`, `api:budget_cqrs`, `api:health` | `crates/messages-api/tests/{http_api,budget_auth,budget_cqrs,health_routes}.rs` |
| `api:scan` | `crates/messages-api/tests/scan_secrets.rs` |
| `api:notifications` | `crates/messages-api/tests/notifications.rs` |
| `api:text`, `api:correlation` | `crates/messages-api/tests/{text_integrity,correlation}.rs` |
| `api:auth_parity` | `crates/messages-api/tests/auth_parity.rs` |
| `api:projection` | `crates/messages-api/tests/projection_parity.rs` |
| `api:metrics` | `crates/messages-api/tests/metrics_parity.rs` |
| `api:metrics_unit` | `crates/messages-api/src/metrics.rs` (только два явно разрешённых outbound metrics unit tests) |
| `storage:integration_log` | `crates/messages-storage/src/integration_log.rs` (только два явно разрешённых notification unit tests) |
| `domain-services:bus_adapter` | `crates/messages-domain-services/src/bus_adapter.rs` (только явно разрешённый warning unit test) |
| `application:commands` | `crates/messages-application/src/commands.rs` (только явно разрешённый result-mapper unit test) |
| `tests:full`, `tests:pg`, `tests:order`, `tests:cursor`, `tests:dotnet` | `crates/messages-tests/tests/{full_lifecycle,postgres_lifecycle,projection_order,inbox_cursor,dotnet_event_store_compat}.rs` |
| `tests:projection` | `crates/messages-tests/tests/projection_parity.rs` |
| `tests:migrations` | `crates/messages-tests/tests/migrations.rs` |
| `domain:validation`, `domain:lifecycle`, `domain:version` | `crates/messages-domain/tests/{message_validation,domain_lifecycle,versioning}.rs` |
| `serde:compat` | `crates/messages-domain-services/tests/serialization_compat.rs` |
| `ac:http` | `services/access-control/crates/access-control-tests/tests/http_api.rs` |
| `ac:pg` | `services/access-control/crates/access-control-tests/tests/postgres_persistence.rs` |
| `ac:migrations` | `services/access-control/crates/access-control-tests/tests/migrations.rs` |
| `ac:domain` | `services/access-control/crates/access-control-domain/tests/domain.rs` |
| `ac:verdict` | `services/access-control/crates/access-control-application/tests/verdict.rs` |
| `ac:auth_parity` | `services/access-control/crates/access-control-tests/tests/legacy_authorization_parity.rs` |
| `agents:http` | `services/agents/crates/agents-tests/tests/http_api.rs` |
| `agents:pg` | `services/agents/crates/agents-tests/tests/postgres_persistence.rs` |
| `agents:projection` | `services/agents/crates/agents-tests/tests/projection_compat.rs` |
| `agents:auth_parity` | `services/agents/crates/agents-tests/tests/legacy_authorization_parity.rs` |

## 2. Counts

Одна строка матрицы соответствует Fact или отдельному Theory `InlineData` row. Поэтому методов на 6 меньше, чем cases: `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText` имеет 7 rows.

| Suite | Methods Covered | Mapped | Covered by approved exclusion | Cases Covered | Mapped | Covered by approved exclusion | Missing | Unreviewed | Unexecuted |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Chat.ApiTests | 41 | 40 | 1 | 47 | 46 | 1 | 0 | 0 | 0 |
| Chat.IntegrationTests | 101 | 101 | 0 | 101 | 101 | 0 | 0 | 0 | 0 |
| **Итого** | **142** | **141** | **1** | **148** | **147** | **1** | **0** | **0** | **0** |

**Вывод:** baseline .NET зелёный; **148/148 cases Covered = 147 Mapped + 1 Covered by approved exclusion**, Missing=Unreviewed=Unexecuted=0. Owner-approved exclusions — ровно **2 families** (`process_runtime_dotnet_`, `kestrel_`) внутри `MetricsEndpointTests`, а не два отдельных cases. Execution: scan-secrets 4/4 PG, migrations 3+1 PG, notifications storage unit + 3 PG + 4 budget recovery, text/correlation 10/10 PG, authorization 5+5+1 PG, projection 12 in-memory/API + 19 PG, commands full lifecycle 5/5 + PG lifecycle 1/1 + application lib 2/2, ReadCursor/TraceRule 2/2, Metrics 1/1 real PG + messages-api lib 11/11 и targeted clippy PASS.

## 3. Chat.ApiTests — поимённая матрица

### `AuthorizationApiTests.cs`

| .NET Type.Method / case | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `AuthorizationApiTests.Messages_When_NoToken_Should_Return401` | `api:budget_auth::budget_cqrs_uses_jwt_and_http_verdicts_before_durable_write`†; `api:http_api::required_header_identity_enforces_self_checks` | JWT/bearer отсутствует → 401 на защищённом Messages endpoint (`budget_auth.rs:71–87`); отдельно anonymous inbox → 401 (`http_api.rs:242–244`). | Mapped |
| `AuthorizationApiTests.Inbox_When_LmRequestsForeignRole_Should_Return403_OwnReturns200` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | Подписанный JWT `@LM` → foreign `@AR` inbox 403, затем JWT `@AR` → own inbox 200 (`auth_parity.rs:99–122`). | Mapped |
| `AuthorizationApiTests.Send_When_BodyRoleDiffersFromClaim_Should_Return403_OwnReturns200` | `api:budget_auth::budget_cqrs_uses_jwt_and_http_verdicts_before_durable_write`† | Claim/body role mismatch → 403 (`budget_auth.rs:89–94`); тот же JWT с собственной ролью (включая case normalization) → 200/success (`172–178`). | Mapped |
| `AuthorizationApiTests.FeedsAndCursor_When_ServiceToken_Should_ReadOnly` | `api:budget_auth::budget_cqrs_uses_jwt_and_http_verdicts_before_durable_write`† | Service recent 200 (`223–228`), read-cursor 200 (`258–264`), service send 403 (`95–106`), service inbox 403 (`265–271`). | Mapped |
| `AuthorizationApiTests.Recent_When_AgentReadsForeignProduct_Should_Return403` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | JWT `Chat/@BE` запрашивает `/messages/recent?product=XDiary` → 403 на реальном PostgreSQL (`auth_parity.rs:123–128`). | Mapped |
| `AuthorizationApiTests.Send_When_CrossTeamWithoutGrant_Should_Return403_LmToLmAlwaysAllowed` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | `Chat/@BE → @LM@XDiary` без grant → 403; `Chat/@LM → @LM@XDiary` → 200 в том же PG/JWT scenario (`135–146`). | Mapped |
| `AuthorizationApiTests.Agents_When_CurrentSessionWithoutService_Should_Return403` | `agents:http::register_query_auth_retry_noop_metrics_and_remove_work_over_real_postgres`† | Agent JWT на `/agents/current-session` → 403 (`http_api.rs:308–317`), service JWT используется для разрешённой ветки (`275`). | Mapped |
| `AuthorizationApiTests.OptionalAuth_When_Anonymous_Should_ExposeOnlyOnboardingAndHealth` | `api:auth_parity::optional_jwt_postgres_keeps_business_routes_closed_and_service_push_alive`† | Production optional mapping Messages: anonymous inbox/recent/search/send 401, `/hc` и `/metrics` 200, foreign 403, own 200/send 200, broken JWT 401 (`auth_parity.rs:256–321`). | Mapped |
| `AuthorizationApiTests.Send_When_TargetMalformed_Should_Return400ButValidWithoutGrant403` | `api:auth_parity::authorization_malformed_target_exposes_dotnet_reason`†; `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | `bad target` → 400 + `неверный формат` (`237–243`); valid cross-target без grant 403, own-product broadcast 200, other-product broadcast 403 + `нет права` (`148–162`). | Mapped |

### `CommandCorrelationTokenApiTests.cs`

Три прежних gaps закрыты отдельным `correlation.rs`: **3/3 Mapped**, фактический run **3/3 PostgreSQL PASS**. `Other_domain_violations_remain_400` уже был Mapped и не входит в эти три новых tests.

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `CommandCorrelationTokenApiTests.Every_command_endpoint_rejects_missing_and_empty_correlation_token` | `api:correlation::postgres_commands_reject_missing_and_empty_correlation_tokens`† | Send, attachment и read: для каждого endpoint отдельно missing и `Guid.Empty` → 400, `success=false`, хотя бы один reason содержит `correlationToken`. | Mapped |
| `CommandCorrelationTokenApiTests.Unknown_attachment_and_read_ids_return_404_without_internal_flag_in_json` | `api:correlation::postgres_unknown_attachment_and_read_return_404_without_internal_flag`† | Оба unknown-id command → 404, `success=false`, non-empty `reasons`; JSON property `isNotFound` отсутствует в обоих responses. | Mapped |
| `CommandCorrelationTokenApiTests.Other_domain_violations_remain_400` | `api:http_api::malformed_and_missing_inputs_return_400` | Whitespace send → 400, `success=false`, non-empty reasons (`171–174`). | Mapped |
| `CommandCorrelationTokenApiTests.Valid_token_is_saved_in_http_context_items_for_trace` | `api:correlation::postgres_valid_send_echoes_the_exact_correlation_header`† | Valid send → 200/`success=true`, non-nil messageId; Rust trace-эквивалент — response header `x-correlation-id` точно равен отправленному token. | Mapped |

### `CrossProjectMessageApiTests.cs`

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `CrossProjectMessageApiTests.Messages_From_Different_Products_Are_Visible_Without_Filter` | `api:auth_parity::cross_project_postgres_filters_and_product_fields_match_legacy_contract`† | Unfiltered `/messages/search?limit=200` под service JWT возвращает `chat-msg` с `product=Chat` и `xdiary-msg` с `product=XDiary` (`auth_parity.rs:378–389`). | Mapped |
| `CrossProjectMessageApiTests.Product_Filter_Hides_Messages_From_Other_Products` | `api:auth_parity::cross_project_postgres_filters_and_product_fields_match_legacy_contract`† | Search с `product=Chat` содержит `chat-msg` и не содержит `xdiary-msg` (`390–399`). | Mapped |
| `CrossProjectMessageApiTests.Inbox_Returns_Product_Field_And_Filters_By_TargetProduct` | `api:auth_parity::cross_project_postgres_filters_and_product_fields_match_legacy_contract`† | Одна роль получает Chat row с `product=Chat`, повторный Chat inbox пуст, затем независимо получает XDiary row с `product=XDiary` (`434–458`). | Mapped |
| `CrossProjectMessageApiTests.Recent_Returns_Product_Field_And_Filters_By_Product` | `api:auth_parity::cross_project_postgres_filters_and_product_fields_match_legacy_contract`† | Unfiltered recent содержит оба exact text/product pairs; `product=XDiary` сохраняет `xdiary-msg` и исключает `chat-msg` (`401–432`). | Mapped |
| `CrossProjectMessageApiTests.Inbox_Filtered_By_Product_Returns_Property_In_Response` | `api:http_api::send_inbox_and_read_cursor_use_the_camel_case_http_contract` | Inbox 200, `role=@DO`, top-level `product=Chat` (`36–43`). | Mapped |

### `MessagesApiTests.cs`

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `MessagesApiTests.Health_endpoint_is_alive` | `api:health::health_routes_keep_their_distinct_json_contracts_without_credentials` | Anonymous `/hc` → 200 и JSON `ok` (`health_routes.rs:14–28`). | Mapped |
| `MessagesApiTests.Send_returns_message_id` | `api:http_api::send_inbox_and_read_cursor_use_the_camel_case_http_contract` | Send 200, `success=true`, camelCase non-empty UUID `messageId` (`30–34`). | Mapped |
| `MessagesApiTests.Send_rejects_empty_text_with_400_and_reason` | `api:http_api::malformed_and_missing_inputs_return_400` | Whitespace → 400, `success=false`, non-empty reasons (`171–174`). | Mapped |
| `MessagesApiTests.Send_rejects_invalid_addressee_with_400` | `api:auth_parity::messages_api_rejects_invalid_addressee_with_400`† | Подписанный JWT отправляет `to="bad target"` → HTTP 400 на реальном PostgreSQL (`auth_parity.rs:222–233`). | Mapped |
| `MessagesApiTests.Read_of_unknown_message_returns_404` | `api:http_api::missing_message_commands_return_404_with_operation_result` | Unknown message read → 404 (`205–217`). | Mapped |
| `MessagesApiTests.Inbox_endpoint_returns_view_for_role` | `api:http_api::send_inbox_and_read_cursor_use_the_camel_case_http_contract` | Inbox 200 и `role=@DO` (`36–43`). | Mapped |
| `MessagesApiTests.Last_timestamp_endpoint_returns_number` | `api:http_api::attachment_read_and_feed_routes_wait_for_the_single_projection` | `/messages/last-timestamp` → 200 и integer >0 (`133–135`). | Mapped |

### `MessageTextIntegrityApiTests.cs` — 13/13 Mapped

Семь tests в `text_integrity.rs` покрывают все 13 исходных cases; фактический explicit run — **7/7 PostgreSQL PASS**. Для Search boundary rows дополнительно проверяются exact `id`, timestamp, равный persisted `"Timestamp"`, и exact text/UTF-8 bytes.

| .NET Type.Method / Theory row | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=199)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 199-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=200)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 200-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=201)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 201-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=399)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 399-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=400)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 400-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=401)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 401-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughSearch_ReturnsExactText(length=5000)` | `api:text::postgres_search_preserves_all_long_text_boundaries_and_metadata`† | Exact 5000-char input, search id/timestamp/text и byte equality. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadBackThroughRecent_ReturnsExactText` | `api:text::postgres_recent_preserves_long_text_exactly`† | 1500-char long text: Recent возвращает exact messageId, persisted timestamp и text/UTF-8 bytes без обрезки. | Mapped |
| `MessageTextIntegrityApiTests.Send_LongText_When_ReadThroughInbox_ReturnsExactText` | `api:text::postgres_inbox_preserves_long_text_exactly`† | 1500-char long text для unique role: Inbox возвращает exact messageId, persisted timestamp и text/UTF-8 bytes. | Mapped |
| `MessageTextIntegrityApiTests.Send_TextWithEdgeWhitespace_When_ReadBack_ReturnsWhitespaceUnchanged` | `api:text::postgres_search_preserves_edge_whitespace_exactly`† | Исходные leading/trailing spaces+tabs сохраняются в PostgreSQL и Search точно, включая bytes. | Mapped |
| `MessageTextIntegrityApiTests.Send_UnicodeText_When_ReadBack_ReturnsExactText` | `api:text::postgres_search_preserves_unicode_byte_for_byte`† | Исходная строка `ёжик 🚀 λäß œuf 你好 — «кавычки» `, repeated 40, сохраняется и возвращается byte-for-byte. | Mapped |
| `MessageTextIntegrityApiTests.Send_TextAtSizeLimit_When_ReadBack_ReturnsExactText` | `api:text::postgres_search_preserves_text_at_exact_utf8_size_limit`† | Смешанная Cyrillic/ASCII строка ровно 32768 UTF-8 bytes: send 200, persisted и Search text/id/timestamp exact. | Mapped |
| `MessageTextIntegrityApiTests.Send_TextOverSizeLimit_When_Sent_Returns400` | `api:text::postgres_send_rejects_text_over_utf8_size_limit`† | 32769 UTF-8 bytes → HTTP 400, `success=false`, `text:` reason; последующий Recent пуст. | Mapped |

### `MetricsEndpointTests.cs`, `ReadCursorApiTests.cs`, `SearchTimestampApiTests.cs`, `TraceRuleApiTests.cs`

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `MetricsEndpointTests.Metrics_When_Scraped_Should_ExposeHttpRuntimeKestrelNpgsqlAndProcessMetrics` | `api:metrics::postgres_scrape_contains_only_real_portable_metric_families`†; `api:metrics_unit::tests::outbound_verdicts_remain_identical_and_create_real_observations`; `api:metrics_unit::tests::outbound_active_requests_drop_after_completion_and_cancellation` | Real PG scrape 200/text/plain (`metrics_parity.rs:260–272`): process CPU/memory (`275–282`), db usage/max (`284–297`), HTTP server (`300–312`), EventBus published/consumed/lag/handler (`315–351`), outbound active/duration (`354–372`; unit `metrics.rs:493–535`, `565–617`); `target_info` отсутствует (`173–178`). **Owner-approved exclusions:** только `process_runtime_dotnet_` и `kestrel_`; их отсутствие проверено, фиктивные Rust families не создаются. | **Covered by Mapped + Approved exclusion (2 families)** |
| `ReadCursorApiTests.ReadCursor_When_InboxRead_Should_MatchReadUpTo_WithoutMovingCursor` | `api:http_api::send_inbox_and_read_cursor_use_the_camel_case_http_contract` | Initial null, **post-send/pre-inbox null** (`http_api.rs:25–38`), после inbox `lastReadAt=readUpTo`, role/product, repeated cursor неизменен и second inbox пуст (`40–66`). | Mapped |
| `SearchTimestampApiTests.Search_When_TimestampExact_Should_ReturnOnlyMatchingMessage` | `api:projection::search_timestamp_exact_returns_matching_id_and_next_timestamp_is_empty` | Search сначала возвращает single message и его timestamp; `search?timestamp=T` возвращает ровно исходный id, а `T+1` — пустой array (`projection_parity.rs:104–136`). | Mapped |
| `TraceRuleApiTests.Command_When_DurableStoreFails_Should_Return500WithMatchingCorrelationTokenAndLog` | `api:budget_cqrs::budget_cqrs_event_store_failure_preserves_correlation_without_acknowledging`† | Durable failure → 500 и `x-correlation-id=token` (`budget_cqrs.rs:389–415`); captured `LogBuffer` через tracing subscriber содержит тот же token и `Messages command failed` (`391–393`, `416–418`); recovery остаётся успешным (`420–426`). | Mapped |

### `TransportContractApiTests.cs`

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `TransportContractApiTests.Send_When_JsonMalformed_Should_Return400` | `api:http_api::malformed_and_missing_inputs_return_400` | Malformed JSON body → 400 (`187–194`). | Mapped |
| `TransportContractApiTests.Send_When_MethodNotAllowed_Should_Return405` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | GET `/messages/send` с валидным bearer → 405 на фактическом PG router (`auth_parity.rs:216–219`). | Mapped |
| `TransportContractApiTests.Inbox_When_RoleMissing_Should_Return400` | `api:http_api::malformed_and_missing_inputs_return_400` | Missing role → 400 и reason содержит `role` (`176–178`). | Mapped |
| `TransportContractApiTests.Inbox_When_ProductMissing_Should_Return400` | `api:http_api::malformed_and_missing_inputs_return_400` | Missing product → 400 и reason содержит `product` (`180–182`). | Mapped |
| `TransportContractApiTests.Send_When_CorrelationTokenMissing_Should_Return400` | `api:http_api::malformed_and_missing_inputs_return_400` | Missing token → 400, `success=false`, reason `correlationToken` (`142–153`). | Mapped |

## 4. Chat.IntegrationTests — поимённая матрица

### AccessControl / Agents / legacy authorization

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `AccessControlPostgresTests.WriteGrant_When_Revoked_Should_ApplyToNextRequestWithSameToken` | `ac:auth_parity::write_read_grants_revoke_throttle_and_same_target_http_contract`† | Реальный AccessControl grant/revoke через production HTTP verdict client: один и тот же JWT даёт Messages send 200 затем 403 (`legacy_authorization_parity.rs:91–109`). | Mapped |
| `AccessControlPostgresTests.ReadGrantAndThrottle_When_Queried_Should_EnforceScopeAndEscalation` | `ac:auth_parity::write_read_grants_revoke_throttle_and_same_target_http_contract`† | Read grant/revoke даёт recent 200→403; write grant с throttle при `currentHourCount=1` возвращает `allowed=false`, `escalationRole=@LM` (`111–155`). | Mapped |
| `AccessControlPostgresTests.Delegation_When_ActiveExpiredAndRevoked_Should_ReturnExpectedVerdicts` | `ac:auth_parity::delegation_active_expired_revoked_and_missing_expiry_match_legacy`† | HTTP active=`allowed=true`, expired=`allowed=false` + reason `истекла`, revoked=false; `expiresAt=0` для новой delegation → 400 (`249–294`). | Mapped |
| `AccessControlPostgresTests.Grant_When_MissingOrExpiredDeadline_Should_Reject400AndExpireAccess` | `ac:auth_parity::grant_deadlines_existing_aggregate_and_expiry_reasons_match_legacy`† | Missing/past expiry → 400; `expiresAt>grantedAt`; второй grant на существующем aggregate → 200; future `now` даёт `allowed=false` + `истек` (`164–228`). | Mapped |
| `AccessControlPostgresTests.GrantRead_WhenWriteExistsForSameTargetAndLmOnExistingAggregate_Should_SucceedOnHttp` | `ac:auth_parity::write_read_grants_revoke_throttle_and_same_target_http_contract`† | Same-target write/read rights содержат ровно по одному `XDiary`, Messages recent 200, non-LM grant 403 (`111–127`). | Mapped |
| `AccessControlPostgresTests.GrantRead_WhenWriteWasIssuedWithoutExpiryBeforeAc3_Should_SucceedAfterRehydrate` | `ac:auth_parity::legacy_write_without_expiry_rehydrates_and_allows_read_and_reissue`† | Seeded real PG DomainEvent без `expiresAt` + MV: read grant 200, recent 200, write reissue 200 и один write target (`299–328`). | Mapped |
| `AccessControlPostgresTests.Grant_WhenLmOfAnotherProduct_Should_Return403OnHttpAndDomain` | `ac:auth_parity::foreign_product_lm_is_denied_but_owner_manager_and_same_product_lm_succeed`† | Foreign LM write/read/rights 403; same-product LM read grant 200; owner назначает `@PO`, explicit manager write grant 200 (`333–392`). | Mapped |
| `AgentRegistryEventsTests.AgentRegistry_When_RegisterAndDeregister_ShouldPublishAgentEvents` | `agents:http::registry_stream_live_replay_cursor_heartbeat_and_remove_match_baseline`†; `agents:http::full_registry_sequence_preserves_counts_and_distinct_registered_ids`† | Registered payload type/role/session (`http_api.rs:607–611`), product (`833–849`), deregistered event (`624–627`) и durable counts. | Mapped |
| `AgentSessionPostgresTests.Agent_When_ReregisterAndDeregister_Should_ReplaceAndClearSession` | `agents:http::register_query_auth_retry_noop_metrics_and_remove_work_over_real_postgres`†; `agents:http::deregister_reservation_concurrency_and_bypass_rules_match_baseline`† | Rebind до session-b и current-session replacement (`340–369`), public list `sessionId=null` (`285–293`), deregister 200, current-session cleared и resolve `registered=false` (`447–456`). | Mapped |
| `AgentSessionPostgresTests.Agents_WithoutProduct_Should_ListAllRegisteredProducts` | `agents:auth_parity::agents_without_product_lists_all_products_and_hides_sessions`† | GET `/agents` без product возвращает Chat и XDiary rows; у обеих public `sessionId=null` (`legacy_authorization_parity.rs:21–55`). | Mapped |
| `AgentSessionPostgresTests.Agent_WhenSessionBoundToAnotherIdentity_ShouldRejectWithoutRebind` | `agents:auth_parity::session_conflicts_preserve_owner_and_return_domain_body_for_race`† | Cross-product conflict 400 + `session bound to another identity`; повторный resolve подтверждает original Bound с прежним `shared-session` (`60–77`). | Mapped |
| `AgentSessionPostgresTests.Agent_WhenConcurrentRegisterSharesSession_Should_ReturnDomainConflictNot500` | `agents:auth_parity::session_conflicts_preserve_owner_and_return_domain_body_for_race`† | Два concurrent register не дают 5xx; ровно один response 400 и его body содержит `session bound to another identity` (`79–104`). | Mapped |
| `AgentSessionPostgresTests.Agent_WhenRejectedOrDeregistered_Should_ReleaseSessionReservation` | `agents:auth_parity::rejected_composite_and_deregister_release_session_for_reuse`† | Rejected composite 400 → тот же session успешно занят в XDiary; после deregister тот же session успешно занят другой ролью в Chat (`109–138`). | Mapped |
| `AgentSessionPostgresTests.Agent_WhenSessionIdEmpty_Should_RejectWithoutRebind` | `agents:auth_parity::empty_session_is_rejected_without_rebinding_existing_identity`† | Empty `sessionId` → 400 с `sessionId` в body; повторный resolve доказывает сохранение `session-old` (`143–159`). | Mapped |
| `AgentSessionUniquenessMigrationTests.AgentSessionUniqueness_Should_DeduplicateAndRejectNewActiveConflict` | `agents:auth_parity::legacy_session_duplicates_are_deduplicated_before_unique_index`† | Два production migrate на seeded legacy rows: old/composite=`Unbound,null`, current=`Bound,shared-session`; новый active conflict получает SQLSTATE `23505` (`215–275`). | Mapped |
| `AuthorizationPostgresTests.Authorization_When_PostgresHost_Should_EnforceIdentityServiceAndLmPolicy` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`† | PG composition: anonymous 401, LM foreign 403/own 200, impersonation/cross 403, service recent 200/send 403, LM→LM cross-product 200 (`auth_parity.rs:99–208`). | Mapped |
| `AuthorizationPostgresTests.ProductScopedToken_When_XDiary_Should_PassOwnAndRejectChatToken` | `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract`†; `agents:auth_parity::optional_mode_allows_anonymous_onboarding_and_product_scoped_registration`† | XDiary own send/inbox 200, Chat token в XDiary body 403 (`auth_parity.rs:164–191`); XDiary register 200 и anonymous open registration 200 в Agents (`legacy_authorization_parity.rs:164–210`). | Mapped |
| `OptionalAuthorizationPostgresTests.Optional_When_Anonymous_Should_AllowOnlyRegisterHealthMetrics` | `api:auth_parity::optional_jwt_postgres_keeps_business_routes_closed_and_service_push_alive`†; `agents:auth_parity::optional_mode_allows_anonymous_onboarding_and_product_scoped_registration`† | Anonymous Messages inbox/recent/search/send 401, `/hc` и `/metrics` 200, authenticated own 200/foreign 403/own send 200; anonymous Agents register 200 (`auth_parity.rs:256–321`; `legacy_authorization_parity.rs:164–175`). | Mapped |
| `OptionalAuthorizationPostgresTests.Optional_When_ServiceToken_Should_KeepPushCursorAndSseAlive` | `api:auth_parity::optional_jwt_postgres_keeps_business_routes_closed_and_service_push_alive`† | Service recent/read-cursor 200; SSE 200 с Content-Type `text/event-stream` в production optional Messages policy (`auth_parity.rs:323–351`). | Mapped |

### Commands, idempotency и result mapping

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `BusAdapterWarningTests.BusAdapter_When_ResultHasWarnings_Should_PublishEvent` | `domain-services:bus_adapter::tests::warning_result_publishes_event_and_completion` | WithWarnings подтверждён, adapter completion завершается успешно; subscriber получает ровно одно событие с исходными id/version/correlation token (`bus_adapter.rs:111–136`). | Mapped |
| `CommandHandlerIdempotencyTests.Send_retry_returns_original_id_without_loading_another_aggregate` | `tests:full::correlation_token_makes_send_idempotent` | Retry возвращает тот же messageId и `event_count=1` (`full_lifecycle.rs:141–156`); durable count заменяет mock-only provider assertion наблюдаемым отсутствием повторного применения. | Mapped |
| `CommandHandlerIdempotencyTests.AddAttachment_retry_does_not_apply_command_again` | `tests:full::attachment_and_read_retries_are_idempotent` | Оба responses success; first/second возвращают исходный `sent.message_id`; `correlation_event_count(attachmentToken)=1`, total events=3 (`full_lifecycle.rs:169–181`, `194–195`). | Mapped |
| `CommandHandlerIdempotencyTests.ReadMessage_retry_does_not_apply_command_again` | `tests:full::attachment_and_read_retries_are_idempotent` | Оба responses success; first/second возвращают исходный `sent.message_id`; `correlation_event_count(readToken)=1`, total events=3 (`182–195`). | Mapped |
| `CommandHandlerIdempotencyTests.Send_completion_race_reloads_original_id` | `tests:full::concurrent_retries_acknowledge_one_persisted_and_projected_message`; `api:budget_cqrs::budget_cqrs_concurrent_retries_commit_one_event_and_one_pointer`† | Оба lookup могут miss, но все replies имеют один id, Event Store=1, projection/journal=1 (`full_lifecycle.rs:159–185`; `budget_cqrs.rs:300–331`). | Mapped |
| `CommandHandlerIdempotencyTests.Send_completion_error_without_persisted_token_is_not_masked` | `api:budget_cqrs::budget_cqrs_event_store_failure_preserves_correlation_without_acknowledging`† | При отсутствии persisted token durable error не маскируется: HTTP 500 + correlation, 0 domain/journal rows; после устранения сбоя retry успешен и создаёт ровно одну запись (`358–389`). | Mapped |
| `CommandHandlerIdempotencyTests.AddAttachment_unknown_id_returns_not_found_before_provider` | `tests:full::invalid_command_and_missing_message_have_uniform_results`; `api:http_api::missing_message_commands_return_404_with_operation_result` | `is_not_found` + `event_count=0` (`199–210`) и HTTP 404/success=false (`219–232`); отсутствие durable apply закрывает смысл provider=0. | Mapped |
| `CommandHandlerIdempotencyTests.ReadMessage_unknown_id_returns_not_found_before_provider` | `domain:lifecycle::operations_on_missing_message_and_invalid_ids_fail`; `api:http_api::missing_message_commands_return_404_with_operation_result` | Missing read → domain Exception + reason (`63–71`), HTTP 404/success=false (`205–217`); нет события для invalid operation. | Mapped |
| `CommandIdempotencyPostgresTests.Send_retry_returns_original_id_writes_one_event_and_uses_unique_index` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`† | Same original id и one stored event (`54–75`); `pg_indexes.indexdef LIKE 'CREATE UNIQUE INDEX%'` для `IX_DomainEvents_CorrelationToken` (`76–82`). | Mapped |
| `CommandIdempotencyPostgresTests.Attachment_and_read_retries_do_not_write_additional_events` | `tests:full::attachment_and_read_retries_are_idempotent` | Add/read retries success и возвращают исходный `sent.message_id`; `correlation_event_count(attachmentToken)=1`, `readToken=1`, total events=3 (`169–195`). | Mapped |
| `ResultMapperTests.ResultMapper_When_SendMessageSucceeds_Should_MapEventId` | `application:commands::tests::result_mapper_preserves_success_empty_reasons_and_warnings` | `success=true`, `messageId` non-nil и reasons пусты (`commands.rs:282–290`). | Mapped |
| `ResultMapperTests.ResultMapper_When_SendMessageFails_Should_MapFailureWithReasons` | `api:http_api::malformed_and_missing_inputs_return_400`; `api:budget_auth::budget_cqrs_uses_jwt_and_http_verdicts_before_durable_write`† | Whitespace failure + non-empty reasons (`171–174`); exact invalid-text result содержит `success=false`, `messageId=nil`, reasons (`107–135`). | Mapped |
| `ResultMapperTests.ResultMapper_When_OperationHasWarnings_Should_MapSuccessAndWarning` | `application:commands::tests::result_mapper_preserves_success_empty_reasons_and_warnings` | WithWarnings маппится в `success=true` с exact reason `version: previous+1` (`commands.rs:291–300`). | Mapped |

### Projection, query, replay и concurrency

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `CrossProductCursorProjectionTests.ReadMessage_When_SameRoleInTwoProducts_Should_ProjectIndependentCursors` | `tests:projection::postgres_same_role_in_two_products_projects_independent_cursors`† | Одна роль получает Send+Read в двух products; real-PG `last_read` содержит ровно две изолированные строки со значениями 2000/2500 (`projection_parity.rs:709–765`). | Mapped |
| `CrossProductDialogTests.Dialog_When_RolesUseDifferentProducts_Should_RoundTripInBothInboxes` | `api:projection::postgres_cross_product_dialog_round_trips_both_inboxes_and_reply_chain`† | Real-PG HTTP chain A→B→C: inbox A содержит только B, inbox B — `[A,C]`; search подтверждает `B.replyTo=A` и `C.replyTo=B` (`projection_parity.rs:139–181`). | Mapped |
| `CrossProductDialogTests.Dialog_When_SameTagCrossesProducts_Should_ReplyAndRemainVisible` | `api:projection::postgres_same_tag_cross_product_reply_remains_visible_in_each_inbox`† | Same-role Chat/XDiary reply: каждый product-filtered inbox содержит ровно своё сообщение, а второе сохраняет `replyTo=first` (`projection_parity.rs:184–205`). | Mapped |
| `CrossProductProjectionTests.CrossProduct_SendMessage_FromTwoProducts_ToSameRole_Should_Project_Product_IntoEachInboxRow` | `tests:projection::cross_product_send_to_same_role_projects_product_into_each_inbox_row` | Одна роль @DO получает два сообщения; unfiltered projection rows содержат ровно Chat/chatId и XDiary/xdiaryId (`projection_parity.rs:121–152`). | Mapped |
| `CrossProductProjectionTests.CrossProduct_Inbox_When_Filtered_By_Product_Should_Return_Only_Matched_Project` | `tests:projection::cross_product_inbox_filters_return_only_the_matching_product` | Для одной @LM Chat filter возвращает single «только Chat», XDiary filter — single «только XDiary» (`projection_parity.rs:155–175`). | Mapped |
| `CrossProductProjectionTests.CrossProduct_IdempotentReplay_When_SameEvent_ProjectedTwice_Should_Not_Duplicate_Product_Field` | `tests:order::in_memory_out_of_order_projection_matches_clean_rebuild`; `tests:order::postgres_out_of_order_projection_matches_clean_rebuild`† | Duplicate delivery всех events не меняет полный snapshot messages/inbox/cursor (`projection_order.rs:23–29`, `45–64`); snapshot включает product-scoped rows. | Mapped |
| `EventStoreRehydrationTests.SendMessage_event_restores_full_state` | `tests:dotnet::dotnet_event_store_row_rehydrates_and_projects_in_rust`†; `serde:compat::reads_all_dotnet_chat_value_object_envelopes`; `serde:compat::raw_dotnet_dictionary_uses_explicit_key_registry` | Real .NET row rehydrate: id/product/text/addressee/version (`dotnet_event_store_compat.rs:51–57`); all 7 VOs, attachments/reply/extended/receipts и semantic roundtrip (`serialization_compat.rs:10–65`), root role (`77–89`). | Mapped |
| `EventStoreRehydrationTests.Events_are_folded_in_version_order` | `tests:projection::postgres_event_store_folds_send_add_read_in_version_order`† | Send+Add+Read реально записаны в PG и восстановлены repository: text, attachment, single @DO receipt moment=3000 и aggregate version=3000 (`projection_parity.rs:945–969`). | Mapped |
| `EventStoreRehydrationTests.Unknown_aggregate_yields_empty_event_list` | `tests:projection::postgres_unknown_aggregate_rehydrates_to_an_empty_event_list`† | Real-PG `get_by_id` для нового non-nil UUID возвращает пустой event/snapshot list (`projection_parity.rs:972–979`). | Mapped |
| `FullLifecycleProjectionTests.FullLifecycle_SendMessage_Then_AddAttachment_Then_ReadMessage_Should_ProjectAllMvs` | `tests:projection::full_lifecycle_send_add_read_projects_all_fields_and_all_mvs` | Полный message/inbox/cursor state: product/role/to/text, attachment, `priority=high`, @DO receipt=3000, две inbox rows с @DO ReadAt=3000 и @TE ReadAt=null, cursor=3000 (`projection_parity.rs:178–238`). | Mapped |
| `JsonbRegressionTests.Jsonb_SendMessage_Then_SearchByTo_Should_FindMessage` | `api:http_api::postgres_backend_serves_the_same_http_contract`† | На real PG search по text+to+limit возвращает ровно исходный id и exact text (`395–404`). | Mapped |
| `JsonbRegressionTests.Jsonb_SendMessage_Then_SearchByTo_WithMultipleAddressees_Should_FindMessage` | `tests:projection::postgres_jsonb_search_by_second_of_multiple_addressees_finds_message`† | Real-PG search по второму адресату @TE возвращает single исходный id, а decoded `To` содержит @TE (`projection_parity.rs:768–795`). | Mapped |
| `JsonbRegressionTests.Jsonb_SendMessage_Then_Verify_InboxRow_HasAllFields` | `tests:projection::postgres_jsonb_inbox_row_contains_role_product_and_text`† | Одна real-PG inbox row прямо проверена по messageId, Role=@DO, Product и exact Text (`projection_parity.rs:798–819`). | Mapped |
| `JsonbRegressionTests.Jsonb_SendMessage_With_Attachments_And_ExtendedFields_Should_Persist` | `tests:projection::postgres_jsonb_attachments_and_extended_fields_survive_projection`† | Real-PG JSONB round-trip сохраняет исходный attachment UUID и `extendedFields[key]=value` (`projection_parity.rs:822–846`). | Mapped |
| `MessageProjectionTests.SendMessage_projects_message_and_inbox_rows` | `tests:projection::send_message_projects_message_and_initially_unread_inbox_row` | Message Product/Role/To/Text и inbox Role/Text проверены сразу после projection без consuming query; исходный `inbox.ReadAt=null` сохранён (`projection_parity.rs:241–266`). | Mapped |
| `MessageProjectionTests.SendMessage_to_multiple_addressees_creates_row_per_addressee` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`† | Send `@DO@recipient + @TE`; snapshot содержит ровно 2 inbox rows (`48`, `138–143`). | Mapped |
| `MessageProjectionTests.ReadMessage_updates_inbox_read_at_and_cursor` | `tests:order::postgres_out_of_order_projection_matches_clean_rebuild`†; `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`† | ReadAt и cursor равны read moment (`projection_order.rs:154–165`); PG recipient row ReadAt и read_cursor равны receipt moment (`postgres_lifecycle.rs:113–143`). | Mapped |
| `MessageProjectionTests.Repeated_projection_of_same_event_is_idempotent` | `tests:order::in_memory_out_of_order_projection_matches_clean_rebuild`; `tests:order::postgres_out_of_order_projection_matches_clean_rebuild`† | Полный snapshot после duplicate delivery неизменен; одна message/одна inbox для fixture (`23–29`, `45–64`, `154–165`). | Mapped |
| `MessageProjectionTests.ReadDb_smoke_stores_and_loads_message_row` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`† | Real PG row сохраняется через lifecycle и читается прямым `SELECT to_jsonb(m)` (`166–193`). | Mapped |
| `NonSendCommandProjectionTests.AddAttachment_When_Projected_Should_UpdateMessageAttachments_And_NotTouchInbox` | `tests:projection::add_attachment_updates_message_without_touching_inbox_rows` | AddAttachment сохраняет attachment; inbox count и полные rows до/после равны, что сильнее исходного count-only assertion (`projection_parity.rs:269–294`). | Mapped |
| `PostgresEndToEndTests.Postgres_FullLifecycle_When_CommandsSent_Should_ReplayAndProjectAllState` | `api:projection::postgres_full_lifecycle_replays_three_events_and_projects_all_state`† | Real-PG HTTP lifecycle: searchByTo 200, empty attachment/read 400, valid add/read 200, attachment+single @DO receipt, ровно 3 Event Store rows и исходный inbox Product (`projection_parity.rs:251–352`). | Mapped |
| `PostgresEndToEndTests.Postgres_Rebuild_When_ReadStoreCleared_Should_MatchIncrementalProjection` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`† | Полный tuple `(message,inbox,cursors)` до incremental и после двух clean rebuilds сравнивается на равенство (`131–163`, `166–193`). | Mapped |
| `ProjectionFailureRecoveryTests.Projection_When_InboxWriteFailsOnce_Should_RollBackAndRepairOnRetry` | `tests:projection::postgres_inbox_failure_rolls_back_message_and_retry_repairs_projection`† | Message-scoped PG trigger падает один раз на inbox INSERT после message write: первая попытка оставляет 0 messages/0 inbox, повтор того же события завершается успешно и даёт 1/1 (`projection_parity.rs:982–1070`). | Mapped |
| `ReadCursorPostgresTests.ReadCursor_When_PostgresInboxRead_Should_MatchReadUpTo_AndRemainStable` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`†; `api:http_api::send_inbox_and_read_cursor_use_the_camel_case_http_contract`; `tests:cursor::postgres_inbox_cursor_does_not_regress_after_a_delayed_write`† | PG cursor равен receipt/inbox mark (`postgres_lifecycle.rs:113–129`), HTTP repeat cursor неизменен (`47–62`), PG cursor monotonic/stable при delayed writes (`inbox_cursor.rs:21–59`). | Mapped |
| `ReadInboxHandlerTests.ReadInbox_When_NewerProductIsFilteredFirst_ShouldKeepOlderChatUnread` | `tests:projection::read_inbox_newer_product_filtered_first_keeps_older_chat_unread`; `tests:projection::postgres_read_inbox_newer_product_filtered_first_keeps_older_chat_unread`† | Filtered XDiary→unfiltered: XDiary single, Since=null, ReadUpTo=200, Chat cursor отсутствует; затем `[Chat,XDiary]`, global cursor=200. Проверено на InMemory и real PG (`projection_parity.rs:297–347`, `532–535`, `612–623`). | Mapped |
| `ReadInboxHandlerTests.ReadInbox_When_ProductsShareRole_Should_AdvanceCursorsIndependently` | `tests:projection::read_inbox_products_sharing_role_advance_cursors_independently`; `tests:projection::postgres_read_inbox_products_sharing_role_advance_two_independent_cursors`† | Chat/XDiary/newChat sequence: `[oldChat,newChat]`, single XDiary, оба повторных inbox пусты, Chat ReadUpTo/StoreVersion=300 и XDiary=200; PG содержит ровно две cursor rows (`projection_parity.rs:349–411`, `538–541`, `626–651`). | Mapped |
| `ReadInboxHandlerTests.ReadInbox_When_MessageTargetsChat_Should_NotAppearInXdiary` | `tests:projection::read_inbox_chat_message_does_not_appear_in_xdiary`; `tests:projection::postgres_read_inbox_chat_message_does_not_appear_in_xdiary`† | Unfiltered и Chat queries возвращают исходный id, XDiary query пуст; одинаково проверено на InMemory и real PG (`projection_parity.rs:413–443`, `544–554`, `654–665`). | Mapped |
| `ReadInboxHandlerTests.ReadInbox_When_OnlyBroadcastExists_ShouldReturnItToBothRoles` | `tests:projection::read_inbox_only_broadcast_returns_it_to_both_roles`; `tests:projection::postgres_read_inbox_only_broadcast_returns_it_to_both_roles`† | Broadcast ALL доступен обеим ролям как single исходный id с ReadUpTo=300, а unfiltered direct-only inbox первой роли пуст (`projection_parity.rs:445–473`, `557–560`, `668–679`). | Mapped |
| `ReadInboxHandlerTests.ReadInbox_When_AllTargetsXDiary_Should_IsolateProductsAndCrossMode` | `tests:projection::read_inbox_all_targets_isolate_products_and_cross_mode`; `tests:projection::postgres_read_inbox_all_targets_isolate_products_and_cross_mode`† | XDiary @DO получает `[directXd,allXd]`, @TE — `allXd`, Chat @DO — `allChat`, unfiltered @DO — только `directXd`; InMemory + real PG (`projection_parity.rs:475–529`, `563–573`, `682–694`). | Mapped |
| `RebuildEquivalenceTests.Rebuild_When_SameEventsFedTwice_Should_ProduceIdenticalReadModel` | `tests:pg::postgres_full_lifecycle_idempotency_and_rebuild`†; `tests:order::postgres_out_of_order_projection_matches_clean_rebuild`† | Два clean rebuild дают неизменные полные snapshots (`postgres_lifecycle.rs:145–163`); rebuild после duplicates/out-of-order сохраняет messages/inbox/cursor (`projection_order.rs:62–64`). | Mapped |
| `RebuildEquivalenceTests.Idempotency_When_SameEventProjectedTwice_Should_NotChangeReadModel` | `tests:order::in_memory_out_of_order_projection_matches_clean_rebuild`; `tests:order::postgres_out_of_order_projection_matches_clean_rebuild`† | Snapshot equality до/после duplicate events (`23–29`, `45–49`) сильнее count-only исходника. | Mapped |
| `RecentPaginationTests.Recent_When_LimitLessThanTotal_Should_ReturnLatestN` | `tests:projection::postgres_recent_limit_returns_latest_n_in_chronological_order`† | При пяти PG messages `limit=3` возвращает именно msg-2/msg-3/msg-4, ids[2]/ids[4] и строго возрастающие timestamps (`projection_parity.rs:849–885`). | Mapped |
| `ScenarioS1Tests.S1_SendInboxRead_Should_RecordReceiptAndEmptyNextInbox` | `api:projection::postgres_s1_send_inbox_read_records_receipt_and_empties_next_inbox`† | Cross-product real-PG HTTP S1: первый inbox содержит исходный id, read 200, single @LM receipt имеет moment>0, второй inbox пуст (`projection_parity.rs:208–248`). | Mapped |
| `ScenarioS4Tests.S4_RecentWithInsertionsAndClockRollback_Should_NotLoseMessages` | `tests:projection::postgres_recent_insertions_and_clock_rollback_do_not_lose_messages`†; `domain:version::equal_or_older_versions_are_corrected_with_warning` | Recent initial/cursor/insert/rollback сохраняет `[second,third]`; rollback Success исправляет event до 3001, persisted Version и single ReadReceipt Moment равны 3001; legacy warning channel проверен domain test (`projection_parity.rs:888–942`). | Mapped |
| `SearchHandlerTests.Search_When_TimestampSpecified_ShouldReturnOnlyExactMatch` | `tests:projection::search_timestamp_returns_only_the_exact_match`; `tests:projection::postgres_search_timestamp_returns_only_the_exact_match`† | Среди timestamps 199/200/201 timestamp filter=200 возвращает single ожидаемый id с timestamp=200 на InMemory и real PG (`projection_parity.rs:576–602`, `605–608`, `697–706`). | Mapped |

### Notifications и serialization

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `NotificationIntegrationTests.Translation_When_MultiAddressee_Should_FanoutWithoutText_AndStableEventId` | `storage:integration_log::tests::explicit_recipients_match_dotnet_factory_and_web_json_golden` | Ровно 2 recipients @DO@Chat/@TE@XDiary через exact JSON golden, stable repeat eventIds, Version=1000, отсутствие text/attachments/extendedFields и stable translation после Event Store roundtrip (`integration_log.rs:409–437`). | Mapped |
| `NotificationIntegrationTests.IntegrationLog_When_ReplayAndRecovery_Should_BeIdempotentAndByteEquivalent` | `api:budget_cqrs::budget_cqrs_acknowledges_after_journal_before_projection_and_replays`† | Resume first→second (`175–183`); после delete+double repair journal count=2 и `restored_payload == expected_payload` по фактическому `Payload::text` (`186–215`); unknown/malformed cursor 400 (`47–53`). | Mapped |
| `NotificationIntegrationTests.Sse_When_ReconnectAfterFirst_Should_ReturnSecondFrame` | `api:budget_cqrs::budget_cqrs_acknowledges_after_journal_before_projection_and_replays`† | Content-Type/no-cache (`55–61`), resume по first eventId возвращает exactly second frame (`175–183`), `frame()` проверяет id/eventType/data (`510–533`). | Mapped |
| `NotificationIntegrationTests.Sse_When_IdleAndUnknownCursor_Should_HeartbeatAndRejectUnknown` | `api:notifications::idle_heartbeat_and_unknown_cursor_match_dotnet`† | Unknown cursor → 400, live stream → 200 и idle `: heartbeat` (`notifications.rs:82–91`). | Mapped |
| `NotificationIntegrationTests.IntegrationHub_When_SlowSubscriber_Should_CloseBoundedChannel` | `storage:integration_log::tests::slow_subscriber_closes_after_256_entries` | 300 publishes → ровно 256 buffered entries; после drain completion=true (`integration_log.rs:463–473`). | Mapped |
| `NotificationStreamPostgresTests.Stream_WhenLegacyEventCannotBeDeserialized_ShouldStayAliveAndSkipIt` | `api:notifications::broken_legacy_entry_is_skipped_and_live_frame_survives`† | Broken `[1,2,3]` domain entry + repair; stream 200 и heartbeat, затем live `chat.message-addressed.v1` в том же stream (`notifications.rs:96–112`). | Mapped |
| `NotificationStreamPostgresTests.Stream_ShouldLiveLongerThan60Seconds_WithHeartbeat15s` | `api:notifications::stream_lives_longer_than_sixty_seconds_with_heartbeat`† | Stream 200, 61-second read с heartbeat=15s и assertion `heartbeats >= 3` (`notifications.rs:117–133`). | Mapped |
| `ValueObjectSerializationTests.VO_MessageRoot_When_RoundTrip_Should_PreserveAllFields` | `serde:compat::reads_all_dotnet_chat_value_object_envelopes`; `serde:compat::raw_dotnet_dictionary_uses_explicit_key_registry` | Root Product=`Chat` (`14–20`), Role=`@BE` (`83–85`), full semantic JSON equality сохраняет timestamp и остальные поля (`60–65`). | Mapped |
| `ValueObjectSerializationTests.VO_MessageText_When_RoundTrip_Should_PreserveValue` | `serde:compat::reads_all_dotnet_chat_value_object_envelopes` | Text downcast/value `Привет 😀` (`21–24`) и full semantic roundtrip (`60–65`). | Mapped |

### Legacy migrations и metrics

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `AddresseeProductRoutingMigrationTests.AddresseeMigration_When_LegacyJsonExists_Should_ConvertTargetsAndReceipts` | `tests:migrations::addressee_and_inbox_backfills_convert_existing_legacy_rows`† | После legacy seed и `0002/0003/0004`: addressee Product=Chat/Role=@DO (`migrations.rs:40–43`), receipt Product/Role/Moment (`44–48`), inbox Product=SourceProduct=Chat (`49–51`). | Mapped |
| `GrantExpiryMigrationTests.GrantExpiry_When_LegacyJsonb_Should_BackfillFiniteExpiry` | `ac:migrations::grant_expiry_backfills_existing_legacy_write_and_read_targets`† | Legacy WriteTargets/ReadTargets без expiry после реальной migration получают exact `expiresAt=1796774399000` (`migrations.rs:18–33`); повторный migrate также выполнен (`25–27`). | Mapped |
| `InboxLegacyNullTests.Inbox_When_LegacyProductIsNull_Should_Return200AndEmptyProduct` | `tests:migrations::legacy_null_product_is_empty_unfiltered_and_hidden_from_chat`† | Seeded `Product=NULL`: unfiltered single message с исходным id и `product=""` (`migrations.rs:85–94`), filtered Chat empty (`95–96`). | Mapped |
| `InboxLegacyNullTests.InboxProductMigration_When_LegacyRowExists_Should_BackfillChat` | `tests:migrations::addressee_and_inbox_backfills_convert_existing_legacy_rows`† | Legacy inbox `Product=NULL` после `0002_inbox_product.sql` и routing migrations имеет Product=Chat (`28–38`, `49–51`); дополнительная orphan NULL row также backfilled Chat (`52–54`). | Mapped |
| `LastReadProductMigrationTests.LastReadProductMigration_When_LegacyCursorExists_Should_PreserveAndCloneGlobal` | `tests:migrations::last_read_migration_preserves_chat_and_clones_global_cursor`† | После двойного `0004` ровно 2 rows: Chat сохраняет legacy id и 123, global имеет другой id и 123 (`migrations.rs:61–75`). | Mapped |
| `MetricsPostgresTests.Metrics_When_RealPostgresUsed_Should_ExposeDbClientAndHttpMetrics` | `api:metrics::postgres_scrape_contains_only_real_portable_metric_families`† | Real PG send+recent/projection (`metrics_parity.rs:74–154`): обе pools имеют `db_client_connections_usage` и exact max=4/3 (`284–297`), HTTP server duration count (`300–312`), process working set (`275–282`), EventBus published и все три consumed/handler duration (`315–351`). Все исходные assertions перенесены без exclusion. | Mapped |

### `ScanSecretsTests.cs` — 19/19 Mapped

Route реализован: `api:http_api::malformed_and_missing_inputs_return_400` теперь проверяет `GET /messages/scan-secrets` → 200, пустые counts/findings и `incomplete=false` (`http_api.rs:196–200`). Четыре PG tests в `api:scan` покрывают historical Read Store scan; их фактический **4/4 PASS** зафиксирован в [scan-secrets-results.json](golden/scan-secrets-results.json). Старый тезис про 404 удалён как неактуальный. Ниже статус выставлен по фактическим assertions, а не по summary receipt.

| .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|
| `ScanSecretsTests.ScanSecrets_When_SecretPresent_Should_ReportWithMask` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `scannedCount=1`, `incomplete=false`, `findings.len==1`, messageId, `format.ghp`, high severity, marker `••••` и отсутствие token (`scan_secrets.rs:83–93`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_KeywordSecret_Should_ReportMedium` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `keyword.secret len==1`, medium severity и отсутствие `mySecret123` (`101–108`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_CleanText_Should_ReturnEmpty` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | Empty findings + `scannedCount=1` (`110–113`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_LimitExceeded_Should_SetIncomplete` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | Пять historical rows, limit=3 → `incomplete=true`, `scannedCount=3` (`115–120`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_PasswordWithSpaces_Should_MaskEntireValue` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `keyword.secret len==1`; все слова correct/horse/battery/staple отсутствуют, marker `••••` присутствует (`122–136`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_QuotedApiKey_Should_MaskEntireValue` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `keyword.secret len==1`; AbC123/XyZ789/QqR456 отсутствуют в excerpt, marker `••••` присутствует (`138–147`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_ColonPassword_Should_Detect` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `password: mySecret123` → `keyword.secret len==1` (`149–153`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_JsonPassword_Should_Detect` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | JSON password → `keyword.secret len==1` (`154–158`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_ShortJwtSignature_Should_Detect` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | Short JWT signature → `format.jwt len==1` (`159–168`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_ContextAfterValue_Should_PreserveContext` | `api:scan::report_counts_severity_and_individual_masking_match_dotnet`† | `keyword.secret len==1`; `Short1` отсутствует, `deploy` сохранён (`170–182`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_TwoSecretsInOneMessage_Should_ReportBoth` | `api:scan::cross_pattern_masks_and_pem_body_match_dotnet`† | Ровно два keyword findings; password/token contexts присутствуют; каждый excerpt не содержит First1/Second2 (`189–202`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_ThreeSecrets_Should_MaskAllInEachExcerpt` | `api:scan::cross_pattern_masks_and_pem_body_match_dotnet`† | Ровно два findings password+token; A1/C3 отсутствуют в каждом excerpt (`204–211`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_CrossPatternSecrets_Should_MaskAllInAllExcerpts` | `api:scan::cross_pattern_masks_and_pem_body_match_dotnet`† | Для каждого finding оба значения KwSecret1/ghp отсутствуют в excerpt (`213–223`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_BearerAndPassword_Should_MaskAll` | `api:scan::cross_pattern_masks_and_pem_body_match_dotnet`† | Для каждого finding `PwSecret3` отсутствует в excerpt при Bearer JWT рядом (`225–234`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_PemKeyWithBody_Should_MaskEntireBody` | `api:scan::cross_pattern_masks_and_pem_body_match_dotnet`† | `format.ssh_key len==1`, PEM body отсутствует в excerpt (`236–243`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_Base64BlockWithoutHeader_Should_Detect` | `api:scan::base64_blocks_boundaries_and_hex_exclusion_match_dotnet`† | Headerless base64 → `format.base64 len==1` (`248–254`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_Sha256Hex_Should_NotDetect` | `api:scan::base64_blocks_boundaries_and_hex_exclusion_match_dotnet`† | Чистый sha256 hex → `format.base64` empty (`255–261`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_Base64ContainsPlusSlashOrPadding_Should_Detect` | `api:scan::base64_blocks_boundaries_and_hex_exclusion_match_dotnet`† | Все 4 variants (`+`, `/`, padding, hex prefix) имеют `len==1` и не раскрывают исходный text (`262–275`). | Mapped |
| `ScanSecretsTests.ScanSecrets_When_LongPrefixBeforePassword_Should_NotDetect` | `api:scan::letter_prefix_before_password_is_not_a_keyword_finding`† | 60 `X` + `password=` → `keyword.secret` empty (`280–289`). | Mapped |

## 5. Отдельные missing contracts и остаточные gaps

### 5.1 `scan-secrets` — закрыт: 19/19 Mapped

- Route и historical Read Store scan реализованы; четыре PG suites после усиления assertions имеют фактический **4/4 PASS** в [scan-secrets-results.json](golden/scan-secrets-results.json).
- Все 19 исходных cases сопоставлены по фактическим assertions. Прежние пять gaps закрыты: overall/keyword `len==1` (`scan_secrets.rs:88`, `103`, `129`, `140`, `177`), marker `••••` для spaces/quoted (`136`, `147`) и `deploy` context (`182`).
- Send-time secret rejection не использовалось как замена post-scan evidence. Другие legacy gaps этот результат не закрывает.

### 5.2 Notifications / SSE

- Messages `NotificationIntegrationTests` + `NotificationStreamPostgresTests`: **7 methods = 7 Mapped / 0 Missing** по фактическим assertions.
- Подтверждены multi-addressee fanout+stable ids, полный payload exclusion, exact `Payload::text` recovery, reconnect, idle heartbeat+unknown cursor, bounded slow subscriber, broken legacy event survival и 61s heartbeat. Фактический [notification-results.json](golden/notification-results.json): storage unit PASS, notifications **3/3 PG PASS**, budget recovery **4/4 PASS**.
- `OptionalAuthorizationPostgresTests.Optional_When_ServiceToken_Should_KeepPushCursorAndSseAlive` — **Mapped** через `api:auth_parity::optional_jwt_postgres_keeps_business_routes_closed_and_service_push_alive`: recent/read-cursor 200 и SSE 200 `text/event-stream`; общий auth receipt — 5/5 PG PASS.
- Agents register/deregister registry event case **Mapped** и не включён в Messages notification gap. Agents cursor 409 не подменяет Messages cursor 400: это разные baseline contracts.

### 5.3 Migrations / legacy data

Пять migration-specific methods: **5/5 Mapped, 0 Missing**:

1. `AddresseeProductRoutingMigrationTests.AddresseeMigration_When_LegacyJsonExists_Should_ConvertTargetsAndReceipts` — **Mapped** (`tests:migrations::addressee_and_inbox_backfills_convert_existing_legacy_rows`);
2. `AgentSessionUniquenessMigrationTests.AgentSessionUniqueness_Should_DeduplicateAndRejectNewActiveConflict` — **Mapped** (`agents:auth_parity::legacy_session_duplicates_are_deduplicated_before_unique_index`);
3. `GrantExpiryMigrationTests.GrantExpiry_When_LegacyJsonb_Should_BackfillFiniteExpiry` — **Mapped** (`ac:migrations::grant_expiry_backfills_existing_legacy_write_and_read_targets`);
4. `InboxLegacyNullTests.InboxProductMigration_When_LegacyRowExists_Should_BackfillChat` — **Mapped** (`tests:migrations::addressee_and_inbox_backfills_convert_existing_legacy_rows`);
5. `LastReadProductMigrationTests.LastReadProductMigration_When_LegacyCursorExists_Should_PreserveAndCloneGlobal` — **Mapped** (`tests:migrations::last_read_migration_preserves_chat_and_clones_global_cursor`).

Runtime legacy NULL inbox (`InboxLegacyNullTests.Inbox_When_LegacyProductIsNull...`) теперь также **Mapped**. Фактический [migration-results.json](golden/migration-results.json) подтверждает **3+1 PG PASS** на legacy-seeded данные, а не только from-scratch schema. Seeded PG legacy AccessControl rehydrate (`GrantRead_WhenWriteWasIssuedWithoutExpiryBeforeAc3...`) — **Mapped** через `ac:auth_parity` (5/5 PG PASS); AgentSessionUniqueness migration — **Mapped** с отдельным повторным **1/1 PG PASS**.

### 5.4 Authorization / AccessControl

Выделенный auth/access набор (`AuthorizationApiTests` 9 + `AuthorizationPostgresTests` 2 + `OptionalAuthorizationPostgresTests` 2 + `AccessControlPostgresTests` 7): **20 methods = 20 Mapped / 0 Missing**.

Закрытые ранее пробелы:

- JWT product isolation и LM foreign-inbox/LM-to-LM bridge покрыты `api:auth_parity`;
- полный optional-auth mode Messages+Agents, включая service SSE и anonymous registration, покрыт совместно `api:auth_parity` + `agents:auth_parity`;
- реальный Rust Messages ↔ Rust AccessControl grant/revoke→allow/deny без смены JWT подтверждён `ac:auth_parity`;
- read/write/delegation/throttle HTTP scenarios и фактические Messages side effects сопоставлены по assertions;
- legacy grant rehydrate и foreign-LM/manager combined matrix закрыты и имеют повторный 5/5 PG PASS.

Mock verdict в `api:budget_auth` полезен для fail-closed и auth adapter tests, но не заменяет реальный cross-service scenario. Собственные AccessControl tests доказывают свой HTTP/domain контракт, не все legacy combined-host assertions.

### 5.5 Projection / Rebuild / concurrency

- Выделенный projection/read-model набор (`CrossProductCursorProjectionTests`, `CrossProductProjectionTests`, `FullLifecycleProjectionTests`, `JsonbRegressionTests`, `MessageProjectionTests`, `NonSendCommandProjectionTests`, `ProjectionFailureRecoveryTests`, `ReadInboxHandlerTests`, `RebuildEquivalenceTests`): **23 methods = 23 Mapped / 0 Missing**.
- Explicit rebuild equivalence (`PostgresEndToEndTests.Postgres_Rebuild...` + два `RebuildEquivalenceTests`): **3/3 Mapped** на полных snapshots.
- Projection idempotency трёх named cases (`CrossProduct...IdempotentReplay`, `MessageProjectionTests.Repeated...`, `RebuildEquivalenceTests.Idempotency...`): **3/3 Mapped**.
- Cross-product cursor/filter/dialog, broadcast, extendedFields, initial unread null, AddAttachment inbox non-interference и fail-after-partial-write rollback закрыты точными `api:projection`/`tests:projection` tests; фактический run — 12 in-memory/API + 19 PostgreSQL PASS с повторным green run.
- Command/idempotency набор (`CommandHandlerIdempotencyTests` 7 + `CommandIdempotencyPostgresTests` 2 + ScenarioS4, без concurrent agent case): **10 methods = 10 Mapped / 0 Missing**. Original-id, per-token counts и exact UNIQUE indexdef подтверждены; BusAdapter warning и оба ResultMapper gaps также закрыты. Lead execution после усиления: full lifecycle 5/5, PG lifecycle 1/1, application lib 2/2 PASS.

### 5.6 Другие существенные gaps

- **Text integrity:** **13/13 cases Mapped** семью tests в `api:text`; фактический run **7/7 PG PASS**. Закрыты все lengths, Recent/Inbox, whitespace, Unicode, exact 32 KiB и 32 KiB+1 HTTP 400.
- **Correlation token:** **3/3 прежних gaps Mapped** тремя tests в `api:correlation`; фактический run **3/3 PG PASS**. Общий targeted run двух suites — **10/10 PG PASS**. `Other_domain_violations_remain_400` остаётся Mapped через прежний `api:http_api` test.
- **Search timestamp:** оба API/handler cases Mapped через `api:projection::search_timestamp_exact_returns_matching_id_and_next_timestamp_is_empty` и два `tests:projection` exact-timestamp tests.
- **Recent pagination:** latest-N и chronological ordering Mapped через `tests:projection::postgres_recent_limit_returns_latest_n_in_chronological_order`; фактический PG run PASS.
- **Metrics/trace:** `MetricsEndpointTests` — **Covered by Mapped + Approved exclusion** для ровно двух families `process_runtime_dotnet_` и `kestrel_`; все portable process/db/HTTP/EventBus/outbound assertions и `target_info` absence проверены `api:metrics` + двумя unit tests. `MetricsPostgresTests` — полностью **Mapped** без exclusion. CLR/Kestrel не выдаются за Rust port. TraceRule **Mapped** через 500 + X-Correlation-Id + structured log.
- **Transport:** malformed JSON/missing parameters и GET send→405 **Mapped**; 405 проверен `api:auth_parity::required_jwt_postgres_enforces_legacy_identity_target_and_transport_contract` с общим 5/5 PG PASS.

## 6. Итог

Зелёный .NET baseline **47/47 + 101/101** подтверждает исходные оракулы. На базовом Rust snapshot `a7ab616` плюс просмотренных текущих изменениях **142/142 methods и 148/148 cases Covered**: **141 methods / 147 cases Mapped** плюс **1 method / 1 case Covered by approved exclusion** (`MetricsEndpointTests`). **Missing=Unreviewed=Unexecuted=0**. Owner-approved exclusions — ровно **2 platform-specific families**: `process_runtime_dotnet_` и `kestrel_`; других exclusions нет. Metrics имеет фактический **1/1 real PG PASS**, messages-api lib **11/11 PASS** и targeted clippy `-D warnings` PASS. Это завершает source/assertion TC-FULL; excluded families не выдаются за Rust port, а равенство количества тестов само по себе доказательством не использовалось.

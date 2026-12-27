# Board test-case parity: .NET inventory → будущий Rust

## 1. Baseline и правила чтения

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`,
`src/Board.IntegrationTests`, namespace `Board.IntegrationTests`.

Инвентарь содержит **12 test Type.Method** и **15 исполняемых cases**: два `[Theory]` по
два входа (`SupersededBuild`, `NonCanonicalStatus`, `BareVerdict` — фактически три Theory,
см. развёртку ниже), остальные `[Fact]`. Helpers без `[Fact]/[Theory]` не считаются tests.

Точная арифметика: 9 `[Fact]` + 3 `[Theory]` methods; cases =
`9 + 2 + 2 + 2 = 15`. Методы с вариантами занимают одну строку Type.Method и имеют один
будущий parameterized Rust test либо эквивалентный набор cases под одним parity ID.

Lead передал **baseline 15/15 direct PASS** и подтвердил сохранение parser/cursor golden.
Этот discovery subagent тесты не запускал и не воспроизводит PASS самостоятельно. Golden
остаются в их существующем расположении; этот файл не выдумывает путь или новый формат.

**Rust Board пока отсутствует.** Поэтому каждый proposed Rust test имеет текущий статус
**Missing**. Имена ниже — будущие acceptance IDs, а не утверждение о существующих файлах,
crate, package или зелёных запусках.

## 2. Полный Type.Method inventory и acceptance oracle

| ID | Фактический .NET Type.Method | Cases | Предлагаемый Rust test | Текущий статус | Исходный acceptance oracle |
|---|---|---:|---|---|---|
| P01 | `BoardConcurrencyTests.SupersededBuild_CannotOverwriteOrMarkNewSnapshotStale` | 2: `oldBuildFails=false,true` | `superseded_build_cannot_overwrite_or_mark_new_snapshot_stale` | **Missing** | Старый publisher блокируется после HEAD; новый commit публикуется первым. После release старого (success или `IOException`) GET возвращает latestSha, `fresh`, `generation=1`, ровно одну card `Новое`; старый failure не делает новый snapshot stale |
| P02 | `BoardEpochTests.RulesEpoch_FencesOldWorker_RejectsEqualConflict_AndAllowsExplicitRollback` | 1 | `rules_epoch_fences_old_worker_rejects_equal_conflict_and_allows_explicit_rollback` | **Missing** | epoch1: одна card. epoch2 на том же SHA + новый path: другой rulesVersion, generation+1, две cards, maxEpoch2. Старый epoch1 success/failure не меняет active/timestamps/`ok`. Тот же epoch2 с другими rules — `BoardRulesConflictException` без state change. epoch3 со старым manifest: прежний SHA/rules, generation+1, одна card, maxEpoch3; epoch2 уже не откатывает |
| P03 | `BoardLiveSmokeTests.IsolatedDevService_PollsGit_AndServesAuthenticatedSnapshot` | 1 | `isolated_live_smoke_polls_git_and_serves_authenticated_snapshot` | **Missing** | Только isolated fixture: disposable PostgreSQL/Git, prebuilt service, отдельный process на свободном loopback port, poller enabled. До успеха допускается исходный bounded retry; затем my-actions содержит fixture SHA и одну card `@BE`; без Bearer — 401; process завершается и fixtures очищаются. Opt-in правила ниже обязательны для Rust |
| P04 | `BoardSnapshotTests.PublishedSnapshot_IsAtomicAndProductScoped_WhileUnbuiltIsNotEmpty` | 1 | `published_snapshot_is_atomic_product_scoped_while_unbuilt_is_not_empty` | **Missing** | Без JWT cards=401; valid JWT до build=503. Chat/XDiary с одинаковым cardId, но разными manifest/roles публикуются независимо. Chat my-actions: fixture SHA, fresh, одна BE-001 `@BE`, exact sourcePath, total1. Повторный publish сохраняет generation и одну DB row. Detail возвращает SHA/title. Chat token к XDiary card=403. XDiary token видит только свой title/path. POST close=404/405 |
| P05 | `BoardSnapshotTests.InvalidManifestAfterPublication_LeavesPreviousGenerationStale_ThenRetries` | 1 | `invalid_manifest_after_publication_leaves_previous_generation_stale_then_retries` | **Missing** | Начальная `На проверке` назначается `@AR`. Unsupported status вызывает publish failure; прежний SHA/generation/items остаются, freshness=stale. Исправление новым commit `В работе @BE` даёт new SHA, generation+1, fresh, `@BE`; очередь `@AR` пуста |
| P06 | `BoardSnapshotTests.MissingManifestPathBeforeFirstPublish_IsUnbuilt_NotEmpty` | 1 | `missing_manifest_path_before_first_publish_is_unbuilt_not_empty` | **Missing** | Missing `cards/BE-404.md` при первом publish вызывает exception; GET=503, sync.ActiveGeneration=null, LastAttemptResult=`error`; никакого successful empty 200 |
| P07 | `BoardSnapshotTests.DuplicateIdsAndSymlinkAreRejected_WithoutPublishingPartialGeneration` | 1 | `duplicate_ids_and_symlink_are_rejected_without_publishing_partial_generation` | **Missing** | Два manifest paths с одинаковым `BE-001` отклоняются, active=null. Замена regular file на Git mode `120000` symlink также отклоняется, active=null; частичной generation нет |
| P08 | `BoardSnapshotTests.CursorIsBoundToGeneration_AndRejectsCrossProductAndTampering` | 1 | `cursor_rejects_filter_change_tampering_and_generation_change` | **Missing** | Две ToDo, limit1: total2, первая BE-001, nextCursor не null; вторая page BE-002. Тот же cursor на my-actions=400 (фактически filter mismatch); добавление `x`=400; после нового commit/publish старый cursor=409. Название .NET упоминает cross-product, но тело его не проверяет — см. G-03 |
| P09 | `BoardSnapshotTests.RoleOutsideTrustedProjectRegistry_DoesNotBecomePersonalAction` | 1 | `role_outside_trusted_project_registry_does_not_become_personal_action` | **Missing** | `Исполнитель=@UNKNOWN` вне KnownRoles → nextRole=null и diagnostic != null; `@BE` из KnownRoles → nextRole=`@BE` |
| P10 | `BoardSnapshotTests.NonCanonicalStatus_IsRejectedRatherThanMisreportedAsValid` | 2: `Статус: ToDo`, `**Статус**: ToDo` | `non_canonical_status_is_rejected_rather_than_misreported_as_valid` | **Missing** | Оба варианта вызывают `InvalidDataException`; ни один не публикуется как valid ToDo. Canonical `**Статус:** ToDo` не входит в negative inputs |
| P11 | `BoardSnapshotTests.BareVerdict_CannotAssignEitherReviewerDecisionToCurrentDelivery` | 2: `принято`, `доработка` | `bare_verdict_cannot_assign_reviewer_decision_to_current_delivery` | **Missing** | Для `На проверке` с `@BE`, `@AR` и любым из двух bare verdict: nextRole=null, diagnostic != null; положительное/отрицательное решение не привязывается к текущей сдаче |
| P12 | `BoardSnapshotTests.EmptyPublishedSnapshot_DiffersFromUnbuilt_AndManifestChangeRebuildsSameSha` | 1 | `empty_published_snapshot_differs_from_unbuilt_and_manifest_change_rebuilds_same_sha` | **Missing** | Первый manifest публикует одну card. Пустой manifest с epoch2 на том же SHA: rulesVersion изменился, generation+1, fresh, items=[], total0. Это successful empty, не unbuilt 503 |

Сумма: **12 methods / 15 cases**, пропусков Type.Method нет.

## 3. Test support inventory

| Файл / тип | Роль, не отдельный test |
|---|---|
| `BoardApiFactory` | WebApplicationFactory, JWT fixture claims `product/role/kind`, poller disabled для in-process tests; tests не parallel |
| `BoardTestDatabase` | Реальный PostgreSQL, создаёт/удаляет unique DB; исходный fallback `localhost/postgres` |
| `BoardGitFixture` | Изолированный temporary Git repo в test output, commits и безопасная cleanup |
| `BlockingGitReader` | Управляемая пауза/failure для concurrency race |

Исходный test stack — xUnit 2, ASP.NET Core Mvc.Testing, Npgsql. Это inventory, не требование
копировать C# fixture API в Rust.

## 4. Isolated LiveSmoke — обязательный opt-in для будущего Rust

Исходный P03 уже изолирует runtime: отдельный Kestrel process, dynamic loopback port,
unique DB и Git fixture, finally kill/cleanup. Но на pinned SHA это обычный `[Fact]` без
собственного opt-in gate. Сохранить изоляцию и исправить только test activation contract:

- Rust test должен быть `#[ignore = "requires explicit isolated Board LiveSmoke"]` **и**
  проверять явный `BOARD_LIVE_SMOKE=1`; ignored или отсутствие env нельзя считать PASS;
- при explicit run обязателен отдельный disposable PostgreSQL через явный test DSN
  (`DTF_TEST_POSTGRES` для Rust), без исходного localhost fallback и без shared DB;
- разрешены только созданным test process на `127.0.0.1`/loopback и собственный temporary
  Git repo; внешний base URL, dev/prod endpoint, deployed namespace и production secrets
  запрещены;
- bounded polling остаётся ограниченным; failure является hard failure с sanitized diagnostics,
  process и ресурсы очищаются;
- обычный default test run не запускает P03. Запуск — отдельное осознанное действие после
  реализации, не часть этого документа.

**Этот discovery не запускал LiveSmoke и не обращался к dev/prod.**

## 5. Пробелы исходного набора, не скрытые названиями

Это дополнительные будущие acceptance cases, тоже **Missing**, а не ложные существующие
tests. Они не заменяют 12/15 parity inventory.

| Gap | Нужный oracle |
|---|---|
| G-01 Query statuses | Invalid `limit=0/101`, unsupported/empty status=400; unknown card=404; unbuilt detail=503; default limit=50 и exact DTO casing |
| G-02 JWT boundary | Неверные issuer/audience/signature/expired token=401; exact product/role rules, optional kind; отсутствие bypass. KnownRoles не считать API allowlist без нового решения |
| G-03 Cursor completeness | Истинные cross-product и cross-subject cursor=400, status/filter mismatch, malformed payload/signature; стабильный total; сверка сохранённых .NET cursor golden |
| G-04 Health/metrics | `/hc` фактический status/body и независимость от snapshot freshness; `/metrics` отсутствует до отдельного контракта |
| G-05 Git/parser edges | Invalid branch/path/UTF-8, gitlink, mode 100644/100755, duplicate metadata/path, filename mismatch, metadata после `## `; полный eight-status table и paused external condition |
| G-06 Rules golden | Сохранённые parser/cursor golden + отдельные rulesVersion vectors: path/branch/order/default JSON, исключение epoch/commit/Poll/MaxAge |
| G-07 PostgreSQL/migrations | Clean migrate + repeated startup/migrate, exact keys/indexes/nullability, transaction rollback; dedicated disposable DB, explicit opt-in без shared/dev/prod |
| G-08 Poller/config | Immediate first pass, sequential configured products, enable flag, min Poll/MaxAge, freshness boundary и no auto-onboard |

## 6. Критерий будущей приёмки

1. Все P01–P12 реализованы и пройдены на одном зафиксированном Rust SHA; 15 source cases
   имеют явное отображение, включая оба значения каждого Theory.
2. Parser/cursor golden сравниваются с сохранёнными .NET fixtures; ignored/0 tests не PASS.
3. PostgreSQL assertions идут против реальной disposable DB; in-memory не заменяет SQL,
   lock, isolation и migration tests.
4. P03 запускается отдельно только как isolated opt-in; отчёт различает default suite,
   PostgreSQL suite и LiveSmoke.
5. Ни один write route, aggregate или auto-onboard не добавлен ради достижения parity.

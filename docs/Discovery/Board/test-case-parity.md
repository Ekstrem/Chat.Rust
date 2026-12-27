# Board test-case parity: .NET inventory → фактический Rust

## 1. Baseline, статусы и execution evidence

Исходный inventory: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`,
`src/Board.IntegrationTests`, namespace `Board.IntegrationTests` — **12 Type.Method /
15 cases**: 9 `[Fact]` и 3 `[Theory]` по два входа. Helpers без test attributes не считаются.

Переданный lead .NET baseline — **15/15 direct PASS**. Переданный lead общий Rust regression —
**13/13 PASS**; также ранее подтверждены **полные Board gates PASS**. Состав regression:

- 3 HTTP tests;
- 3 Git/indexer tests;
- 3 PostgreSQL storage tests;
- 1 isolated standalone opt-in LiveSmoke.
- 3 concurrency tests.

Этот discovery subagent тесты **не запускал**. Ниже статусы выставлены по фактическим
assertions в исходниках Rust, а не по названиям или одному числу PASS.

Общий путь всех указанных ниже Rust tests:
`services/board/crates/board-tests/tests/`. Запись `http_api.rs::test_name` означает точный
файл и функцию внутри этого каталога.

- **Mapped** — все исходные cases метода закрыты по смыслу фактическими assertions;
  эквивалентная декомпозиция concurrency/race допустима, несколько Rust tests могут закрывать
  один .NET method.
- **Missing (partial)** — часть assertions есть, но исходный case целиком не закрыт.
- **Missing** — фактического покрытия исходного case нет.

`golden_parser.rs` (3 tests) и `golden_cursor.rs` (1 test) дополнительно использованы при
сверке. Они не добавлены к переданному счёту 13/13 и не представлены как новый запуск.

## 2. Полный P01–P12 inventory

| ID | Фактический .NET Type.Method | Cases | Фактический Rust evidence | Статус | Проверенное покрытие / оставшийся gap |
|---|---|---:|---|---|---|
| P01 | `BoardConcurrencyTests.SupersededBuild_CannotOverwriteOrMarkNewSnapshotStale` | 2: `oldBuildFails=false,true` | `concurrency.rs::superseded_build_success_or_failure_cannot_overwrite_or_mark_new_snapshot_stale`; дополнительно `postgres_storage.rs::superseded_worker_cannot_overwrite_or_mark_new_snapshot_stale` | **Mapped** | Реальный `BlockingGit` повторяет оба исходных variants: old success=`Superseded`, old failure=`Err`. Новый snapshot сохраняет latestSha, generation=1, `fresh`, ровно одну card `Новое`; activeGeneration, оба check timestamps и `LastAttemptResult=ok` не меняются старым worker |
| P02 | `BoardEpochTests.RulesEpoch_FencesOldWorker_RejectsEqualConflict_AndAllowsExplicitRollback` | 1 | `concurrency.rs::rules_epoch_fences_old_worker_rejects_equal_conflict_and_allows_explicit_rollback` | **Mapped** | Полная исходная последовательность на sameSha: epoch1 одна card → epoch2 с двумя cards, другой rulesVersion, generation+1, maxEpoch2. Old success и old missing-path failure возвращают/сохраняют `EpochFenced`/error без изменения activeGeneration, LastCheckedAt и `ok`; same-epoch other rules даёт `RulesConflict` без state/timestamp change. Epoch3 восстанавливает first rulesVersion на sameSha, generation+1, одну card, maxEpoch3; последующий epoch2=`EpochFenced`, activeGeneration остаётся restored |
| P03 | `BoardLiveSmokeTests.IsolatedDevService_PollsGit_AndServesAuthenticatedSnapshot` | 1 | `live_smoke.rs::isolated_standalone_process_polls_git_and_serves_authenticated_snapshot` | **Mapped** | Фактические `#[ignore]`, `BOARD_LIVE_SMOKE=1`, `BOARD_API_BIN`, disposable PostgreSQL через `DTF_TEST_POSTGRES`, temporary Git, separate process на dynamic `127.0.0.1` port, enabled 1 s poller, bounded 60×200 ms retry. Assertions: fixture commitSha, `@BE` nextRole, no Bearer→401, `/health`→200. `ChildGuard` и `Repo::Drop` завершают/очищают fixtures |
| P04 | `BoardSnapshotTests.PublishedSnapshot_IsAtomicAndProductScoped_WhileUnbuiltIsNotEmpty` | 1 | `http_api.rs::standalone_http_git_product_isolation_health_and_no_write`; `git_indexer.rs::real_git_invalid_snapshot_stays_stale_then_recovers`; `postgres_storage.rs::atomic_publication_unbuilt_empty_unchanged_and_keyset_reads` | **Mapped** | HTTP: no JWT→401, unbuilt→503 + exact error; реальные Chat/XDiary manifests с одинаковым BE-001, Chat commitSha/fresh/total=1/@BE/sourcePath, detail title, cross-product→403, XDiary title, POST close→404. Повторный одинаковый вход отдельно даёт `Unchanged(1)`; storage подтверждает unchanged и generation_count=1, поэтому repeat не создаёт поколение/дубли |
| P05 | `BoardSnapshotTests.InvalidManifestAfterPublication_LeavesPreviousGenerationStale_ThenRetries` | 1 | `git_indexer.rs::real_git_invalid_snapshot_stays_stale_then_recovers`; `postgres_storage.rs::failure_is_stale_and_rules_epoch_fences_preserve_active_generation` | **Mapped** | Начальная постановка `@AR`; invalid status→error; stale сохраняет generation=1, `commit_sha == first_sha`, item `@AR`, freshness=`stale`. Recovery публикует generation=2, `commit_sha == recovered_sha`, freshness=`fresh`, item `@BE`; очередь `@AR` имеет total=0 |
| P06 | `BoardSnapshotTests.MissingManifestPathBeforeFirstPublish_IsUnbuilt_NotEmpty` | 1 | `git_indexer.rs::missing_duplicate_and_symlink_never_publish_partial_generation`; `http_api.rs::standalone_http_git_product_isolation_health_and_no_write` | **Mapped** | Missing manifest path→error, activeGeneration=null, lastAttemptResult=`error`, generation_count=0, storage card→`NotBuilt`. HTTP boundary отдельно подтверждает unbuilt→503, а не successful empty 200 |
| P07 | `BoardSnapshotTests.DuplicateIdsAndSymlinkAreRejected_WithoutPublishingPartialGeneration` | 1 | `git_indexer.rs::missing_duplicate_and_symlink_never_publish_partial_generation` | **Mapped** | Duplicate path и два разных files с duplicate BE-001 отклоняются; Git mode `120000` symlink отклоняется. generation_count остаётся 0 после duplicate/symlink, финальный read=`NotBuilt`; частичная generation отсутствует |
| P08 | `BoardSnapshotTests.CursorIsBoundToGeneration_AndRejectsCrossProductAndTampering` | 1 | `http_api.rs::cursor_pagination_validation_and_generation_conflict_match_contract`; `golden_cursor.rs::dotnet_cursor_is_byte_compatible_and_tampering_is_rejected` | **Mapped** | limit=1: total=2, BE-001→non-null cursor→BE-002; cards→my-actions cursor=400; appended `x`=400; новый publish→generation 2 и старый cursor=409. Дополнительно HTTP закрывает настоящий cross-product=400, golden — exact .NET cursor и malformed/tampered decode |
| P09 | `BoardSnapshotTests.RoleOutsideTrustedProjectRegistry_DoesNotBecomePersonalAction` | 1 | `golden_parser.rs::unknown_role_and_both_bare_verdicts_keep_safe_diagnostics` | **Mapped** | `Исполнитель=@UNKNOWN` даёт `next_role=None` и diagnostic; KnownRoles `@BE` в том же test даёт `next_role=Some(@BE)`. Оба исходных утверждения закрыты |
| P10 | `BoardSnapshotTests.NonCanonicalStatus_IsRejectedRatherThanMisreportedAsValid` | 2: `Статус: ToDo`, `**Статус**: ToDo` | `golden_parser.rs::dotnet_parser_cards_and_rejections_match_exactly` | **Mapped** | Оба исходных non-canonical варианта переданы parser и rejected; error strings сравниваются с .NET golden exact, а не только `is_err()` |
| P11 | `BoardSnapshotTests.BareVerdict_CannotAssignEitherReviewerDecisionToCurrentDelivery` | 2: `принято`, `доработка` | `golden_parser.rs::unknown_role_and_both_bare_verdicts_keep_safe_diagnostics`; дополнительно `golden_parser.rs::dotnet_parser_cards_and_rejections_match_exactly` для golden accepted case | **Mapped** | Цикл фактически вызывает parser для обоих `принято` и `доработка`; каждый даёт `next_role=None` и diagnostic. Accepted дополнительно сверен с полным .NET golden `BoardSourceCard` |
| P12 | `BoardSnapshotTests.EmptyPublishedSnapshot_DiffersFromUnbuilt_AndManifestChangeRebuildsSameSha` | 1 | `postgres_storage.rs::atomic_publication_unbuilt_empty_unchanged_and_keyset_reads` | **Mapped** | Initial `NotBuilt`; changed rules/epoch на том же `sha('a')`→Published(2). Empty response assertions: items empty, total=0, generation=2, `commit_sha == sha('a')`, `rules_version == rules-2` и отличается от first `rules-1`, freshness=`fresh`. Successful empty отличается от unbuilt |

### Итог parity по исходным cases

- **Mapped: 12/12 Type.Method, 15/15 source cases** — все P01–P12; Theory variants P01,
  P10 и P11 закрыты обоими входами.
- **Missing = 0, Unreviewed = 0, Unexecuted = 0** — строго для исходных 12 methods/15 cases,
  по проведённому source review и переданным lead execution results.
- Rust **13/13 regression PASS** покрывает закрытый исходный parity inventory. Дополнительные
  gaps из раздела 5 находятся вне исходных 15 и этим утверждением не закрываются.

## 3. Фактический Rust test inventory

| Файл | Tests в переданном regression evidence | Назначение |
|---|---|---|
| `http_api.rs` | `standalone_http_git_product_isolation_health_and_no_write`; `cursor_pagination_validation_and_generation_conflict_match_contract`; `jwt_boundaries_and_known_roles_are_not_an_auth_allowlist` | HTTP/JWT/product/read-only/cursor |
| `git_indexer.rs` | `real_git_invalid_snapshot_stays_stale_then_recovers`; `missing_duplicate_and_symlink_never_publish_partial_generation`; `head_guard_and_poller_failure_isolation_preserve_consistency` | Real Git/parser/indexer/poller |
| `postgres_storage.rs` | `atomic_publication_unbuilt_empty_unchanged_and_keyset_reads`; `failure_is_stale_and_rules_epoch_fences_preserve_active_generation`; `superseded_worker_cannot_overwrite_or_mark_new_snapshot_stale` | Real PostgreSQL/publication/fences |
| `live_smoke.rs` | `isolated_standalone_process_polls_git_and_serves_authenticated_snapshot` | Отдельный isolated opt-in standalone process |
| `concurrency.rs` | `superseded_build_success_or_failure_cannot_overwrite_or_mark_new_snapshot_stale`; `rules_epoch_fences_old_worker_rejects_equal_conflict_and_allows_explicit_rollback`; `parallel_same_commit_and_restart_keep_one_consistent_generation` | BlockingGit success/failure, полный epoch lifecycle, parallel/restart consistency |

Дополнительные golden sources:

- `golden_parser.rs::dotnet_parser_cards_and_rejections_match_exactly`;
- `golden_parser.rs::dotnet_rules_version_is_byte_compatible_and_epoch_is_not_hashed`;
- `golden_parser.rs::unknown_role_and_both_bare_verdicts_keep_safe_diagnostics`;
- `golden_cursor.rs::dotnet_cursor_is_byte_compatible_and_tampering_is_rejected`.

## 4. LiveSmoke activation boundary

P03 больше не предложение: фактический Rust test имеет
`#[ignore = "requires BOARD_LIVE_SMOKE=1, BOARD_API_BIN and disposable PostgreSQL"]` и
явный `assert_eq!(BOARD_LIVE_SMOKE, Ok("1"))`. Binary задаётся через `BOARD_API_BIN`;
внешний base URL не принимается. Используются только собственный process на loopback,
unique DB и temporary Git. Это соответствует isolated opt-in ограничению.

Этот discovery LiveSmoke и остальные tests не запускал, dev/prod не использовались.
Переданный PASS не отменяет правило: ignored/не-selected test нельзя считать новым PASS.

## 5. Дополнительные пробелы вне исходных 15 cases

| Область | Что уже подтверждено | Что не закрыто |
|---|---|---|
| Query/JWT | limit 0/101, bad status, unknown card 404, unbuilt detail 503; bad issuer/audience/key/expired→401; product/role/kind rules; KnownRoles не auth allowlist | Default limit=50 как отдельный boundary и исчерпывающая exact DTO schema |
| Cursor | Cross-product HTTP, cross-subject storage, filter mismatch, tamper/malformed, stable total, .NET golden | Никаких остатков для исходного P08; дальнейшие fuzz/property cases не являются блокером этого parity |
| Health/metrics | `/hc` body=`Healthy`, `/health.status=ok`, `/metrics`=404 | Независимость health от stale/unbuilt отдельно не проверена |
| Git/parser | Missing/duplicate/symlink, changed HEAD, canonical/invalid golden cases, unknown role и оба bare verdicts | Полная восьмистатусная матрица, gitlink/UTF-8/path/branch и остальные edge cases |
| Rules golden | Byte-compatible rulesVersion vector и изменение epoch без изменения hash | Отдельные exclusion/ordering/path vectors сверх существующего golden |
| PostgreSQL/migrations | Реальные disposable DB, migrate, transactions/fences и reads | Repeated startup/migrate и exact physical keys/indexes/nullability assertions |
| Poller/config | `poll_once` изолирует failure одного product; LiveSmoke включает реальный poller | Immediate first pass, min Poll/MaxAge, exact freshness time boundary и default config |

## 6. Итог полного исходного parity

Исходный parity достигнут: **12/12 methods и 15/15 cases Mapped; Missing = 0,
Unreviewed = 0, Unexecuted = 0**. Execution evidence передан lead как **13/13 regression
PASS**; этот subagent запуск не воспроизводил.

Это заключение ограничено исходными .NET tests. Оно не объявляет закрытыми дополнительные
Query/JWT, health, parser/Git, rules, migrations или poller gaps из раздела 5 и не требует
write route, aggregate или auto-onboard.

Дополнительное внешнее подтверждение поведения: реальный двухпроцессный
`tools/compare_board.py` — **22/22 cases PASS**, DB counts `4|6|3`; receipt —
`golden/differential-results.json`. Он не заменяет поимённую матрицу выше.

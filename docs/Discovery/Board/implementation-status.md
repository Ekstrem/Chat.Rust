# Board — статус BD-01 baseline

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, фактические `Board.Api` и `Board.IntegrationTests`.

- Board — read-only Git snapshot projection. Отдельного Domain aggregate и command/write API нет; не добавлять их из canvas.
- Исходный suite содержит **12 Type.Method / 15 cases** с Theory rows. Прямой runner выполнил **15/15 PASS** на изолированных PostgreSQL fixtures.
- LiveSmoke поднял настоящий Kestrel `Board.Api` с изолированным Git/PostgreSQL и проверил authenticated snapshot; внешний dev/prod не использовался.
- Обычный VSTest отдельно упал до тестов с `Win32Exception(5)` в parent-process callback; это не assertion failure и не замена direct PASS.
- Golden получены реальными `BoardCardParser` и `BoardCursorCodec`: 6 parser cases, 4 rejection, exact HMAC cursor + tamper rejection.
- Независимая Python проверка HMAC-SHA256 и PascalCase payload совпала с .NET cursor.

Доказательства: `golden/baseline-results.json`, `golden/parser-cards.json`, `golden/cursor.json`, `golden/provenance.json`. Rust Board ещё не реализован; внешняя приёмка и основная адресация не заявляются.

## Projection-only design BD-02

- Пять discovery-документов описывают фактический контекст, ReadModel/projection вместо aggregate, отсутствие command API, три query routes + `/hc` и три PostgreSQL tables.
- `drift-register.md` фиксирует 15 пунктов: explicit CardPaths, KnownRoles не auth allowlist, bare verdict safe diagnostic, epoch/rules hash, unbuilt/stale semantics, отсутствие `/metrics`, Git timeout и retention risks.
- `traceability.md` связывает routes/Git/config/parser/publisher/SQL с исходными и будущими acceptance oracles.
- `test-case-parity.md` содержит все 12 Type.Method / 15 cases без пропусков и дополнительные gaps. Rust IDs предложены, текущий статус каждого — Missing.
- Board-first, write API, auto-onboard и внешняя эксплуатационная приёмка не заявляются.

## BoardDb Storage BD-03

- Создан отдельный projection-only `services/board` workspace: contracts, storage и tests. Aggregate/Event Store отсутствуют.
- Перенесены физические `board_sync`, `board_generation`, `board_card` и exact .NET advisory project key `SHA256("board:"+product)`.
- Publisher реализует observed-generation fence, epoch/rules conflict, optional HEAD guard, full generation + ActiveGeneration одной транзакцией и unchanged no-op.
- Reads используют Repeatable Read, unbuilt/empty/fresh/stale semantics, list/detail DTO, total до cursor и keyset pages.
- Cursor codec byte-compatible с .NET: PascalCase escaped JSON + HMAC-SHA256 base64url; golden строка совпала полностью.

## Доказательства BD-03

- **3/3 PostgreSQL suites PASS**: atomic publication/read, failure/stale/epoch/rules, superseded worker.
- Golden cursor encode/decode/tamper PASS; cross-product/subject cursor и limit/status validation проверены.
- Квитанция — `golden/storage-results.json`. Git reader/poller и HTTP API ещё не реализованы.

## Git Indexer и Parser BD-04

- `GitSnapshotReader` использует только read-only `rev-parse`, `ls-tree`, `cat-file`; strict branch/path/SHA/regular-blob/UTF-8 checks, shell и выполнение кода repo отсутствуют.
- Strict parser повторяет восемь statuses, canonical front matter, duplicate rejection, project KnownRoles, pause/review diagnostics и safe bare verdict.
- `BoardRulesVersion` byte-compatible с .NET: full path, исходная branch, UTF-16 Ordinal sorting, parser/nextAction/coordinator; epoch в hash не входит.
- `BoardIndexer` связывает observed generation, parse, second HEAD guard и storage publication. Git/parser errors вызывают mark_failure без частичного поколения.
- `poll_once` сортирует products и продолжает после ошибки одного product.

## Доказательства BD-04

- Parser 6 valid + 4 invalid golden и RulesVersion exact hash PASS.
- **3/3 Git+PG suites PASS**: stale→recovery, missing/duplicate/symlink no partial, HEAD guard+poller isolation.
- 3/3 storage regression повторно PASS. Квитанция — `golden/indexer-results.json`. HTTP API следующий этап.

## Standalone HTTP API BD-05

- `board-api` реализует три GET routes, JWT issuer/audience/signature/lifetime, exact product authorization и optional kind в cursor subject. Bypass отсутствует.
- Сохранены 400/401/403/404/409/503, limit/status validation, Repeatable Read DTO/cursor и отсутствие write/metrics routes.
- Standalone env config включает Board Projects/CardPaths/KnownRoles/RulesEpoch, порт 8080 по умолчанию, `/hc` + `/health` и optional poller.
- KnownRoles не используется как auth allowlist; валидный token с ролью вне registry читает обзор, но не создаёт personal action.

## Доказательства BD-05

- **3 HTTP + 3 Git + 3 storage = 9/9 PG suites PASS**.
- Отдельный opt-in LiveSmoke: **1/1 PASS** на настоящем `board-api` процессе, dynamic loopback, disposable Git/PostgreSQL и poller enabled.
- Итого **10/10 PASS**; квитанция — `golden/api-results.json`. Dev/prod и Board-first не активировались.

## Concurrency и RulesEpoch BD-06

- BlockingGit race воспроизведён после HEAD до card read: старый success возвращает Superseded, старый failure обрабатывается mark_failure, но оба сохраняют latest SHA, generation=1, fresh и timestamps новой публикации.
- Полный P02 lifecycle перенесён: epoch1→2, old success/failure fence, same-epoch rules conflict, epoch3 rollback с прежним rulesVersion и запрет epoch2 после rollback.
- Parallel same-commit создаёт ровно одно поколение/карточки; новый store/indexer после restart выполняет unchanged no-op.

## Доказательства BD-06

- **3/3 concurrency PG suites PASS**; общий regression **13/13 PASS** с прежними HTTP/Git/storage/LiveSmoke.
- Квитанция — `golden/concurrency-results.json`. Исходный Board test inventory покрыт; следующий этап — двухпроцессный .NET↔Rust differential.

## Двухпроцессный Differential BD-07

- `tools/compare_board.py` запускает фактические .NET `Board.Api` и Rust `board-api` на одном Git fixture, разных изолированных БД и dynamic loopback ports.
- Сравнены anonymous/unbuilt, Chat/XDiary DTO, detail, cards/actions, exact cursor pages, tamper/filter/product mismatch, limit/status, JWT, 404, generation 409, no write/metrics.
- Dynamic исключения зафиксированы явно: только `snapshot.publishedAt`, `snapshot.lastCheckedAt`, `traceId`. Commit SHA, generation, rulesVersion, items, total и cursor сравниваются.
- Найденный .NET 404 contract (`section-15.5.5`, без `detail`) исправлен; malformed cursor сохраняет `(Parameter 'cursor')`.
- После синхронизации второго snapshot для обоих products: **22/22 cases PASS**, DB counts `.NET = Rust = 4|6|3`.

Квитанция — `golden/differential-results.json`. Это локальная parity, не dev/prod приёмка и не Board-first switch.

## CI, OCI и rollback BD-08

- Board CI включает fmt/clippy/build/tests, 3 storage + 3 Git + 3 concurrency + 3 HTTP PG suites, opt-in LiveSmoke, 22-case differential и AMD64 OCI.
- CI run `52166252540`: verify, differential и image полностью PASS.
- AMD64 OCI manifest `sha256:cacc8fa0468c832e37dc8d793b0a86f881ff37a28fe3b7883a8e790f623fd17e`; 3 слоя, revision и DTF labels независимо проверены.
- Runtime config подтверждён: nonroot `65532:65532`, `board-api` entrypoint, git, `8080/tcp`.
- `DEPLOYMENT.md` фиксирует .NET Npgsql/Rust URL config, BoardDb additive migration, poller stop, сохранение поколений и rollback только новым большим epoch.

Квитанция — `golden/artifact-results.json`. Выкладка, registry promotion, dev/prod и Board-first не выполнялись.

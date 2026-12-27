# Board golden fixtures

Источник: фактический `Board.Api` из `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.

- `parser-cards.json` — шесть валидных состояний/действий и четыре parser rejection, полученные реальным `BoardCardParser`.
- `cursor.json` — точный подписанный .NET cursor, decoded Generation/Product/Subject/Filter/CardId и подтверждённое отклонение tampering.
- `provenance.json` — исходный SHA, типы parser/cursor и точный payload.
- `baseline-results.json` — **15/15 Integration cases PASS** через прямой runner на PostgreSQL, включая изолированный Kestrel LiveSmoke; отдельный VSTest infrastructure error.
- `storage-results.json` — Rust BoardDb **3/3 PostgreSQL suites PASS** и exact .NET cursor byte compatibility.
- `rules-version.json` — фактический .NET canonical rules hash вход/результат.
- `indexer-results.json` — **3/3 Git+PostgreSQL suites PASS**, parser/RulesVersion golden и 3/3 storage regression.
- `api-results.json` — **3 HTTP + 3 Git + 3 storage + 1 standalone LiveSmoke = 10/10 PASS**.
- `concurrency-results.json` — **3 concurrency + прежние 10 = 13/13 PASS**, включая полный P02 epoch lifecycle.
- `differential-results.json` — реальные .NET/Rust процессы: **22/22 cases PASS**, DB counts `4|6|3`.
- `artifact-results.json` — Board CI `52166252540` зелёный; AMD64 OCI и 3 слоя независимо проверены.

Board read-only: DomainEvents отсутствуют. Источником snapshot являются явный manifest + read-only Git HEAD; generation/epoch/rulesVersion хранятся в собственной PostgreSQL Read Store. Эти fixtures — вход будущего Rust parity, а не доказательство его готовности.

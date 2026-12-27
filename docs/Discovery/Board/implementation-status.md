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

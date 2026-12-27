# Board drift register и риски миграции

## Метод и статус источников

Фактический AS-IS — `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.
`src/Board.Api` и `src/Board.IntegrationTests` на этом срезе совпадают с pinned HEAD.
Канвасы `03-ddd/BC-Board` — draft; `pilot/.../1-bounded-context-canvas.md` и
`pilot/.../2-aggregate-design-canvas.md` имеют uncommitted edits и не относятся к pinned
SHA как неизменяемые источники. Ниже draft никогда не перекрывает код.

Lead сообщил о **15/15 direct PASS** исходного набора и сохранённых parser/cursor golden.
Это зафиксировано как переданный baseline evidence, не как повторный запуск данным
discovery subagent. Rust Board отсутствует; PASS .NET не меняет статус Rust **Missing**.

## Drift и решения для переноса

| ID | Тип / severity | Draft или ожидание | Факт на pinned SHA | Решение / остаточный риск |
|---|---|---|---|---|
| BD-01 | Draft drift | Корневой `01-context-canvas.md` оставляет inbound/outbound TOBE пустыми | Уже есть три JWT GET, `/hc`, poller, Git reader и PostgreSQL Read Store | Стратегический канвас исторически отстаёт; AS-IS инвентарь ведёт от кода |
| BD-02 | Schema drift, high | Draft MV перечисляет generation без `RulesEpoch`, sync без `MaxPublishedEpoch` | Обе колонки существуют и управляют fencing | Переносить physical schema и epoch algorithm; не сводить всё к rulesVersion |
| BD-03 | Parser drift, high | Draft MV предлагает `Вердикт=принято` → владелец, `доработка` → исполнитель при «свежей» сдаче | Любой bare verdict не назначает решение; для двух known values nextAction=`Уточнить вердикт по текущей сдаче` | Сохранить safe AS-IS. Новое решение требует отдельной версии правил и настоящей delivery binding |
| BD-04 | Input drift, high | В `5-materialized-views.md` остались слова о выбранных папках/непосредственных файлах; ранний aggregate draft допускал обсуждение selector | Реализация принимает только explicit `CardPaths`; нет scan/glob/status_lint fallback | Только trusted manifest. Не индексировать произвольный Markdown |
| BD-05 | Delete semantics, high | Общая фраза draft: удаление файла убирает карточку из следующего снимка | При сохранённом manifest missing path — ошибка и unbuilt/stale, не удаление | Удаление/rename только через manifest change и допустимый новый epoch; missing source никогда не маскировать пустой доской |
| BD-06 | Product scope | Pilot draft говорит об одном выбранном product | Код поддерживает много configured products и последовательно обходит их; тесты используют Chat/XDiary | Сохранить multi-product isolation; фактический rollout/выбор product остаётся отдельным решением. Auto-onboard по-прежнему запрещён |
| BD-07 | Auth gap, high | Можно ошибочно прочитать project `KnownRoles` как access allowlist | Controller требует только configured product, exact product claim и непустой role; KnownRoles использует parser | Зафиксировать AS-IS и отдельно решить, нужна ли role authorization. Не выдавать текущий код за такую защиту |
| BD-08 | Failure semantics | Draft обобщает: ошибка оставляет прошлый snapshot и показывает stale | Обычная ошибка делает stale, но superseded/fenced old worker и same-epoch rules conflict намеренно не меняют `LastAttemptResult`/timestamps новой публикации | Переносить fence-ветки, не помечать успешный новый snapshot stale из-за старого worker |
| BD-09 | Ops gap, high | Draft не определяет health/metrics | `/hc` есть без DB/Git/snapshot probes; `/metrics` отсутствует | Не выдумывать `/metrics`. Не считать `/hc` доказательством fresh/built. Любое расширение — новый контракт и тест |
| BD-10 | Test naming drift | `CursorIsBoundToGeneration_AndRejectsCrossProductAndTampering` заявляет cross-product | Тело проверяет paging, filter mismatch (`cards`→`my-actions`), tampering и generation conflict; cross-product cursor request отсутствует | Oracle отражает фактические assertions; true cross-product и cross-subject cases остаются Missing |
| BD-11 | Live smoke gating, high | Требуемый режим миграции — isolated opt-in LiveSmoke | В исходнике это обычный `[Fact]`, отдельный opt-in env/Skip отсутствует; остальные PG tests имеют localhost fallback | Сохранить изоляцию сценария, но будущий Rust LiveSmoke сделать ignored + explicit env; запретить dev/prod и silent skip |
| BD-12 | Cursor detail, medium | Draft называет cursor непрозрачным и привязанным, но не фиксирует format/key | HMAC-SHA256, base64url payload.signature, ключ совместно используется с JWT; payload не зашифрован | Использовать сохранённые cursor golden. Rotation/смена формата может инвалидировать pages; не обещать конфиденциальность payload |
| BD-13 | Rules hash portability, medium | Draft описывает canonical rules абстрактно | Hash зависит от full path, исходной branch string, Ordinal sorting, default System.Text.Json и coordinator; epoch не входит | Сверять .NET golden до совместимости; эквивалентный смысл конфигурации не гарантирует равный hash |
| BD-14 | Operational risk, medium | Poll/MaxAge задают периодичность и freshness, но не timeout | Git process не имеет собственного per-call timeout; второй HEAD read удерживает DB project lock | Долгий Git может задержать другие builds. Timeout/recovery требуют явного решения и теста, не скрытого изменения AS-IS |
| BD-15 | Storage risk, low | Draft требует rebuild equivalence, но не retention | Старые generations/cards не удаляются | Рост storage неограничен кодом; retention — отдельная политика, не часть silent parity |

## Подтверждённые совпадения, которые не являются drift

- Read-only Git и отсутствие доменного aggregate/write/Event Store.
- Нет command routes, auto-onboard и записи в Chat.
- Восемь exact statuses, project role registry для nextRole, diagnostic вместо угадывания.
- Полная атомарная публикация, product isolation, unchanged-input no-op.
- Unbuilt 503 отличается от успешно опубликованного empty 200.
- Stale остаётся читаемым; cursor generation conflict даёт 409.
- Пара duplicate ID/symlink отвергается без частичной публикации.

## Расхождения, найденные и исправленные differential BD-07

- `NotFound()` .NET возвращает `type=https://tools.ietf.org/html/rfc9110#section-15.5.5`, `title=Not Found`, `status=404` без `detail`. Первый Rust RFC9110 variant был отклонён реальным двухпроцессным сравнением и исправлен.
- Malformed cursor ArgumentException включает `(Parameter 'cursor')`; Rust error body приведён к точному тексту. Filter/product mismatch этого suffix не имеет.
- Historical counts сравниваются только после ожидания нового HEAD для всех configured products: XDiary тоже получает новое поколение при commit в общем repo.

## Приоритетные риски приёмки Rust

1. **Не создать неявный write/aggregate** ради шаблона CEQRS.
2. **Не потерять stale/unbuilt различие** и fence от старого worker.
3. **Не ослабить manifest/Git path/mode/UTF-8 проверки**.
4. **Не присваивать bare verdict текущей сдаче** и не выводить роль вне KnownRoles.
5. **Не выдать исходные 15/15 Rust Mapped за закрытие дополнительных gaps** из test-case-parity раздела 5.
6. **LiveSmoke только isolated opt-in**; фактический Rust LiveSmoke использует disposable Git/PostgreSQL и loopback, внешний dev/prod не запускался.

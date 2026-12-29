# ReadModel / Projection Design Canvas: Board (вместо Aggregate Design)

Baseline: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.

## 0. Явное решение вместо выдуманного агрегата

**Aggregate/Task/Write Model в Board отсутствует.** Нельзя вводить `Task`,
`AggregateOperation`, handled commands, Task Event Store или события `TaskClosed` для
заполнения шаблона. Согласованный бизнес-вход — содержимое полного Git commit; запись
разрешена только внутреннему projector/publisher в собственный Read Store.

Поэтому этот файл описывает **границу согласованности ReadModel/projection**, а не
доменный агрегат. Публичных команд и созданных доменных событий нет.

## 1. Имя и жизненный цикл единицы проекции

**Published Product Snapshot** — полное поколение карточек одного `product`.

Идентичность публикации:

- key строки: `(Product, Generation)`;
- содержательный вход: `(product, commitSha, rulesVersion, rulesEpoch)`;
- строки карточек: `(Product, Generation, CardId)`;
- активный указатель: одна строка `board_sync(Product)`.

Жизненный цикл:

1. `unbuilt`: sync может быть создан с `ActiveGeneration=null`, `LastAttemptResult=unbuilt`
   или `error`; ни одного активного поколения.
2. `building`: читаются HEAD и все manifest blobs вне публикационной транзакции; скрытого
   частично видимого поколения ещё нет.
3. `published`: generation и все card rows вставлены, pointer переключён в одной транзакции.
4. Повтор с теми же `commitSha`, `rulesVersion`, `rulesEpoch` — no-op для generation/cards,
   обновляются только check timestamps и `LastAttemptResult=ok`.
5. Изменение HEAD или допустимое изменение правил — новое полное поколение `active+1`.
   Старые строки не перезаписываются и не удаляются этим кодом.

## 2. Состояние ReadModel

| ReadModel | Состояние | Назначение |
|---|---|---|
| `BoardGeneration` | Product, Generation, CommitSha, RulesVersion, RulesEpoch, PublishedAt | Метаданные неизменяемого поколения |
| `BoardCard` | Product, Generation, CardId, Title, Status, SourcePath, NextAction, NextRole, BlockReason, UnblockCondition, Diagnostic | Полная строка проекции, независимая от других поколений |
| `BoardSync` | Product, ActiveGeneration?, MaxPublishedEpoch?, LastCheckedAt?, LastSuccessfulCheckAt?, LastAttemptResult | Pointer, epoch fence и freshness evidence |

В DTO попадают не все служебные поля: `RulesEpoch`, `MaxPublishedEpoch`,
`LastSuccessfulCheckAt` и `LastAttemptResult` напрямую не возвращаются. `Freshness`
вычисляется на Query, а не хранится в generation.

## 3. Входной адаптер: Git snapshot reader

`IGitSnapshotReader` имеет ровно две операции: `ReadHeadAsync` и `ReadCardTextAsync`.
`GitSnapshotReader` запускает Git без shell и только с trusted arguments:

1. `rev-parse --verify --end-of-options refs/heads/{name}^{commit}`; branch `main` и
   `refs/heads/main` нормализуются к локальному branch, remote refs и revision expressions
   не принимаются. Результат должен быть full 40/64-hex SHA и приводится к lowercase.
2. `ls-tree -r -z --full-tree <sha> -- <relativePath>`; требуется ровно один exact-path
   entry типа `blob`, mode `100644` или `100755`. Symlink `120000` и gitlink отвергаются.
3. `cat-file blob <objectSha>`; строгий UTF-8 без replacement fallback.

Repository — существующий абсолютный trusted path. Card path — непустой относительный `/`
path без `\`, `:`, `..`, control chars, `* ? [ ]`, пустых/`.`/`..` segments и абсолютного
префикса. Эти проверки, exact tree match и `--` исключают пользовательский pathspec как
способ выбрать другой файл. Service code не вызывает Git write commands.

## 4. Parser как детерминированная projection function

Для каждого path из manifest вызывается
`BoardCardParser.Parse(path, text, CoordinatorRole, KnownRoles)`; автоматического discovery
нет. Parser принимает только strict heading `# <ID> <—|–|-> <title>`, согласованное имя
`<ID>.md` или `<ID>-*.md`, точный статус и metadata до первой секции `## `.

Canonical status — `**Статус:** <точное значение>`. Варианты `Статус: …` и
`**Статус**: …` отклоняются. Дубликаты известных metadata fields отклоняются. Полная
таблица next-action rules находится в [05-materialized-views.md](05-materialized-views.md).

Функция не читает автора commit, папку роли, дату, Chat, session или схожий title и не
сшивает историю карточек без явного ID.

## 5. Инварианты согласованности

1. Query никогда не смешивает `board_sync`/generation/cards разных активных поколений:
   чтение идёт в `RepeatableRead` transaction с одним snapshot pointer.
2. Publication generation + все cards + pointer sync атомарны; частичный snapshot не виден.
3. Все cards одной генерации прочитаны из одного первоначального `commitSha`; перед
   публикацией HEAD читается повторно и обязан совпасть.
4. `Generation = (ActiveGeneration ?? 0) + 1` per product; нет сравнения SHA «больше/меньше».
   Force-push/откат — обычный новый SHA для полной сборки.
5. Одинаковые SHA/rules/epoch не добавляют поколение или card rows.
6. Любой невалидный обязательный файл или duplicate ID прекращает сборку до новой публикации.
7. `RulesEpoch <= 0` недопустим. Epoch ниже `MaxPublishedEpoch` отсекается; одинаковый epoch
   с другим `rulesVersion` при существующей публикации вызывает `BoardRulesConflictException`.
8. Старый worker не может перезаписать более новый pointer или пометить его stale.
9. Пропавший manifest path не означает пустой список; удаление файла из индексируемого
   дерева при сохранённом manifest — ошибка, а не автоматическое `Закрыта`.
10. Query GET не вызывает reader/parser/publisher и не меняет sync.

## 6. Handled Commands и Created Events

| Раздел шаблона агрегата | Фактическое содержимое Board |
|---|---|
| Handled Commands | **Нет** |
| Created domain events | **Нет** |
| Command/Event Store | **Нет** |
| Внутренний триггер | `BoardPoller` → `BoardPublisher.PublishAsync` |
| Внутренний результат | PostgreSQL rows/pointer, не domain event |

Смена `ActiveGeneration`, `LastAttemptResult` или `Freshness` — служебный lifecycle
проекции, не бизнес-переход задачи. См. [03-command-api.md](03-command-api.md).

## 7. Snapshot rebuild и concurrency protocol

`BoardPublisher.PublishAsync` фактически выполняет:

1. Проверяет наличие product в `BoardOptions.Projects`, положительный epoch, уникальность
   и валидность paths; вычисляет `rulesVersion`.
2. **До долгого Git read** запоминает `observedGeneration` из sync.
3. Читает HEAD, последовательно читает/парсит весь manifest, проверяет duplicate `cardId`.
4. Открывает `ReadCommitted` transaction с Npgsql execution strategy; берёт
   `pg_advisory_xact_lock` от первых 64 бит big-endian SHA-256 строки `board:<product>`.
5. `EnsureSync` делает `INSERT … ON CONFLICT DO NOTHING`, затем `SELECT … FOR UPDATE`.
6. Повторно читает active generation, применяет epoch fence/conflict и сравнивает текущий
   pointer с `observedGeneration`. Если другой indexer уже опубликовал — текущий worker
   завершается без изменения pointer/freshness.
7. Под блокировкой повторно читает HEAD. При изменении бросает ошибку для следующего retry.
8. При неизменным входе обновляет только `LastCheckedAt`, `LastSuccessfulCheckAt`, `ok`.
   Иначе вставляет новое поколение/cards, затем переключает pointer и epoch, коммитит.

При обычной ошибке `MarkFailureAsync` повторно сериализуется на project lock. Она ставит
`LastCheckedAt=now`, `LastAttemptResult=error`, только если pointer/epoch всё ещё позволяют
этому worker отметить свой вход. Успешная новая публикация и fenced old worker не затираются.
`LastSuccessfulCheckAt` при ошибке не меняется.

Это **полный snapshot rebuild из Git**, а не event replay. Incremental domain-event
projection отсутствует; сравнение `incremental == event-sourced rebuild` неприменимо.
Эквивалентность для Board проверяется как одинаковые упорядоченные Card rows для одного
`product + commitSha + rulesVersion`, независимо от generation/timestamps.

## 8. Corrective policies

| Условие | Фактическая политика |
|---|---|
| Ошибка до первой публикации | `ActiveGeneration=null`, `LastAttemptResult=error`; Query 503 |
| Обычная ошибка после публикации | Сохранить прежний snapshot; следующий Query `stale` |
| Исправленный следующий проход | Новое поколение при новом SHA/правилах, `fresh` |
| HEAD изменился во время сборки | Не публиковать смешанный вход; ошибка и повторный цикл |
| Другой worker выиграл | Не перезаписывать и не ставить stale |
| Старый epoch | Тихий no-op, включая его failure path |
| Тот же epoch, другой rulesVersion | Conflict, не молча принимать новую интерпретацию |
| Откат rules | Только с большим epoch; новое поколение даже при прежнем SHA |

## 9. Нагрузка, размер и retention

- Poll interval по умолчанию 30 s, effective minimum 1 s; products обходятся Ordinal и
  последовательно одним hosted service.
- TPS, размер manifest и SLA не определены pinned code — не выдумывать.
- Каждое изменённое поколение сохраняет полный набор cards. Удаления/retention старых
  поколений нет; это эксплуатационный риск, а не разрешение добавить незаметное удаление.
- Git reader не задаёт per-operation timeout кроме внешней cancellation; повторный HEAD read
  выполняется при удерживаемой DB project lock. См. drift/risks.

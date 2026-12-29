# Materialized Views: Board (PostgreSQL snapshot Read Store)

Baseline: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.
Это обычные PostgreSQL tables в schema `board`, не SQL `MATERIALIZED VIEW` и не projection
domain events. Источник проекции — Git commit + trusted config; Event Bus/Event Store нет.

## 1. Обзор

| Table | Тип | Query usage | .NET entity |
|---|---|---|---|
| `board.board_sync` | Меняемый active pointer/sync state | Все Q1–Q3, freshness | `BoardSync` |
| `board.board_generation` | Неизменяемая metadata полного поколения | `snapshot` всех Q1–Q3 | `BoardGeneration` |
| `board.board_card` | Полный immutable набор cards поколения | `items`/`item`, filters/paging | `BoardCard` |

```json qg-601
["BoardGeneration","BoardSync","BoardCard"]
```

Startup выполняет EF Core `Database.Migrate()`. Схема ниже взята из migration
`20261214000000_InitialBoardReadStore`, а не предложена заново. Foreign keys в исходной
migration не объявлены.

## 2. `board.board_sync`

PK: `Product`. Одна строка создаётся publisher через `INSERT … ON CONFLICT DO NOTHING`,
затем блокируется `FOR UPDATE`.

| Column | PostgreSQL type | Null | Семантика / Query DTO |
|---|---|---|---|
| `Product` | varchar(64) | No | PK, product scope |
| `ActiveGeneration` | bigint | Yes | Выбор generation; null = unbuilt |
| `MaxPublishedEpoch` | bigint | Yes | Fence старых workers/config epochs |
| `LastCheckedAt` | timestamptz | Yes | `snapshot.lastCheckedAt` |
| `LastSuccessfulCheckAt` | timestamptz | Yes | Возраст для freshness; не expose |
| `LastAttemptResult` | varchar(1000) | No | `unbuilt`/`ok`/`error`; участвует в freshness, не expose |

`unbuilt` задаётся приложением при insert; миграция не объявляет SQL default. При обычной
ошибке меняются `LastCheckedAt` и `LastAttemptResult=error`; successful timestamp сохраняется.

## 3. `board.board_generation`

PK: `(Product, Generation)`. Строки только добавляются publisher; update/delete отсутствуют.

| Column | PostgreSQL type | Null | Источник / Query DTO |
|---|---|---|---|
| `Product` | varchar(64) | No | Trusted product key |
| `Generation` | bigint | No | `(previous active ?? 0)+1` → `snapshot.generation` |
| `CommitSha` | varchar(64) | No | Полный Git HEAD SHA → `snapshot.commitSha` |
| `RulesVersion` | varchar(64) | No | SHA-256 config → `snapshot.rulesVersion` |
| `RulesEpoch` | bigint | No | Положительный trusted epoch; не expose |
| `PublishedAt` | timestamptz | No | `TimeProvider.GetUtcNow()` → `snapshot.publishedAt` |

## 4. `board.board_card`

PK: `(Product, Generation, CardId)`. Каждая строка принадлежит одному полному поколению;
Query не смешивает поколения.

| Column | PostgreSQL type | Null | Источник | JSON `BoardCardDto` |
|---|---|---|---|---|
| `Product` | varchar(64) | No | Publisher | Не expose |
| `Generation` | bigint | No | Publisher | Не expose |
| `CardId` | varchar(128) | No | Strict heading | `cardId` |
| `Title` | text | No | Strict heading | `title` |
| `Status` | varchar(64) | No | Canonical `Статус` | `status` |
| `SourcePath` | varchar(1024) | No | Exact manifest path | `sourcePath` |
| `NextAction` | text | Yes | Rules table ниже | `nextAction` |
| `NextRole` | varchar(64) | Yes | Verified project role | `nextRole` |
| `BlockReason` | text | Yes | `Пауза`, whitespace → null | `blockReason` |
| `UnblockCondition` | text | Yes | `Разблокирует`, whitespace → null | `unblockCondition` |
| `Diagnostic` | text | Yes | Parser uncertainty/error description | `diagnostic` |

Индексы:

- PK `(Product, Generation, CardId)`;
- `IX_board_card_status` `(Product, Generation, Status, CardId)`;
- `IX_board_card_next_role` `(Product, Generation, NextRole, CardId)`.

Токены, session IDs, тела сообщений и Chat read cursors не хранятся.

## 5. Trusted BoardProjects configuration

Global `BoardOptions`:

| Key | Default | Влияние |
|---|---|---|
| `Board:EnablePoller` | `true` | Регистрация hosted poller |
| `Board:PollSeconds` | `30` | Effective minimum 1 s |
| `Board:MaxAgeSeconds` | `120` | Effective minimum 1 s для freshness |
| `Board:ParserVersion` | `board-card-v1` | Входит в rulesVersion |
| `Board:NextActionVersion` | `board-next-v1` | Входит в rulesVersion |
| `Board:Projects` | пустой dictionary | Exact Ordinal configured products |

Каждый `BoardProjectOptions`:

| Key | Назначение |
|---|---|
| `RepositoryPath` | Существующий absolute trusted local repository path |
| `Branch` | Только настроенный local branch; нормализация к `refs/heads/...` |
| `CardPaths` | Explicit unique manifest, никакого Markdown discovery |
| `RulesEpoch` | Должен быть >0 при publish; монотонный activation/fence |
| `KnownRoles` | Exact project registry для parser nextRole; не API authorization |
| `CoordinatorRole` | Доверенная роль для `Идея`, также обязана быть в KnownRoles |

`PollSeconds`, `MaxAgeSeconds` и `RulesEpoch` не входят в rulesVersion hash. Первые два не
меняют карточки; epoch хранится отдельным fence.

## 6. RulesVersion и RulesEpoch

`BoardRulesVersion.Compute` сериализует `System.Text.Json` object со свойствами:

1. `repository = Path.GetFullPath(project.RepositoryPath)`;
2. `branch` exactly as configured;
3. `paths = CardPaths` sorted Ordinal;
4. `knownRoles = KnownRoles` sorted Ordinal;
5. `parser = ParserVersion`;
6. `nextAction = NextActionVersion`;
7. `coordinator = CoordinatorRole`.

Затем UTF-8 bytes → SHA-256 → 64 lowercase hex chars. `commitSha` и `RulesEpoch` не входят.
Для переносимого parity нужны сохранённые .NET golden vectors: full-path normalization,
default JSON encoding и точный branch string не заменять «эквивалентным» Rust форматом без
проверки. Сообщённые lead parser/cursor golden сохранены; их файлы этот документ не
переопределяет и не дублирует.

Epoch rules:

- `< MaxPublishedEpoch` — no-op даже для нового цикла старого process;
- `== MaxPublishedEpoch`, но другой rulesVersion при active publication — conflict;
- `>` — разрешает новую конфигурацию и явный rollback старого rulesVersion с большим epoch;
- одинаковые SHA/rules/epoch — не новое поколение, только successful sync metadata.

## 7. Parser и next-action projection rules

Metadata читается только после первой heading line и до первого raw `## ` section.
Распознаются `Статус`, `Исполнитель`, `Вердикт`, `Прорабатывает`, `Проверяет`, `Пауза`,
`Разблокирует`; duplicate known key — ошибка. Roles принимаются только при regex
`@[A-Za-z][A-Za-z0-9_-]*` и exact membership в `KnownRoles`.

| Status | nextAction | nextRole | diagnostic / особые правила |
|---|---|---|---|
| `Идея` | `Решить о проработке` | Валидный `CoordinatorRole` | Если нет: `Не задана роль координатора.` |
| `На проработке` | `Подготовить решение` | `Прорабатывает` | Если нет: `Не указана явная роль Прорабатывает.` |
| `ToDo` | `Доступна к взятию` | null | Не назначать всем и не считать взятой |
| `В работе` | `Исполнить` | `Исполнитель` | Если нет: `Не указан явный Исполнитель.` |
| `В паузе` | `Разблокировать` | Валидный `Разблокирует` | Требует reason и unblock; внешнее условие даёт null + diagnostic |
| `На проверке`, нет поля `Вердикт` | `Проверить` | `Проверяет` | Если нет: `Не указана явная роль Проверяет.` |
| `На проверке`, `Вердикт=принято` или `доработка` | `Уточнить вердикт по текущей сдаче` | null | Нет delivery binding; оба решения не назначаются |
| `На проверке`, другой/пустой verdict | null | null | `Неизвестный вердикт; адресат не определён.` |
| `Закрыта` / `Отклонена` | null | null | Терминальное представление, Board сам не закрывает |

Невалидная роль не попадает в personal queue, но остаётся в общем обзоре с diagnostic.
Это не auto-onboard роли или product.

## 8. Publication / rebuild / concurrency

Полный алгоритм описан в [02-aggregate-design-canvas.md](02-aggregate-design-canvas.md#7-snapshot-rebuild-и-concurrency-protocol).
Ключевые свойства:

- каждый проход читает весь explicit manifest по одному SHA;
- второй HEAD check не позволяет опубликовать смешанный commit;
- advisory transaction lock + `FOR UPDATE` сериализуют publisher per product;
- `observedGeneration` и epoch fences предотвращают stale overwrite и stale error marking;
- generation/cards/pointer атомарны;
- Query `RepeatableRead` читает один pointer и соответствующие rows;
- unchanged snapshot — no-op для cards/generation;
- changed rules требуют совместимого epoch и создают полное поколение даже на прежнем SHA;
- прежние поколения сохраняются, retention не реализован.

Missing file при неизменном manifest — ошибка, не DELETE и не закрытие. Плановое удаление
или rename требует изменить manifest и rules activation. Повторный publish не дублирует rows.

## 9. Корреляция без Command API

| Source | Projection action | Query |
|---|---|---|
| Git commit + trusted config | Полная вставка `board_generation` + `board_card`, pointer update `board_sync` | Q1 `cards` |
| То же | Те же rows, `NextRole=verified role` | Q2 `my-actions` |
| То же | Тот же generation, key `(product,generation,cardId)` | Q3 `cards/{cardId}` |
| Poll success/failure | Update sync metadata только по fence rules | `snapshot.lastCheckedAt/freshness` во всех Q1–Q3 |

Команда → domain event → MV корреляции нет; не добавлять её для формального CEQRS.

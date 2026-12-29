# Bounded Context Canvas: Board (фактический .NET AS-IS)

Статус: discovery для миграции, не новый утверждённый продуктовый контракт.
Фактический baseline — `Ekstrem/Chat@af970aeb3aaa2ea550213a4a21487460711341fb`,
каталоги `src/Board.Api` и `src/Board.IntegrationTests`. На этом SHA оба каталога не
имели рабочих изменений. Rust Board на момент среза отсутствует; все будущие Rust
тесты в этом комплекте — предложения со статусом **Missing**, а не существующий код.

Вторичный вход — неутверждённые канвасы `Chat/03-ddd/BC-Board`, включая
`pilot/Docs/Discovery`. Они описывают намерение пилота, а не доказывают выбор проекта,
Board-first или живой запуск. Два pilot-канваса в исходном рабочем дереве изменены и не
принадлежат pinned SHA; расхождения вынесены в [drift-register.md](drift-register.md).
При конфликте ниже приоритет у фактического кода pinned SHA.

## 1. Имя

**Board / Доска** — read-only витрина задач, статусов, владельцев следующего действия
и оснований в Git для явно настроенных продуктов.

## 2. Назначение

Публиковать в собственном PostgreSQL Read Store полные неизменяемые снимки явно
перечисленных Markdown-карточек из выбранного Git branch и отдавать через HTTP обзор,
карточку и персональную очередь роли.

Board **не является источником истины задачи**. Источник — дерево конкретного Git commit.
`BoardPublisher` означает публикацию снимка в Read Store, а не публикацию доменного
события в шину.

## 3. Стратегическая классификация

- [ ] Core Domain
- [x] Supporting — витрина поддерживает выполнение работы, но не выполняет её
- [ ] Generic
- [x] Analysis — чтение и диагностика состояния
- [ ] Execution — переходы задач находятся вне Board

## 4. Границы и запреты

Внутри:

- доверенная конфигурация `Board:Projects`;
- read-only чтение Git objects по явному manifest `CardPaths`;
- строгий parser и вычисление `nextAction` / `nextRole` / `diagnostic`;
- полная сборка и атомарная публикация поколения;
- собственные таблицы `board.board_sync`, `board.board_generation`, `board.board_card`;
- три authenticated Query HTTP endpoints и anonymous `/hc`.

Вне границы:

- создание, взятие, возврат, проверка, пауза, закрытие или отклонение задачи;
- запись в Git, Chat или чужие таблицы;
- Command DB, Task Event Store, доменные события задачи и публичная шина;
- обход backlog, автоматическое распознавание произвольного Markdown как карточки;
- пользовательские repository URL/ref/path и универсальный Git executor;
- каталог сессий, доставка сообщений, read cursor Chat и автоматическое пробуждение;
- auto-onboard по JWT, HTTP или содержимому репозитория;
- публичный rebuild/webhook/admin-write endpoint.

## 5. Входящая коммуникация (Inbound)

| Источник | Фактический вход | Правила |
|---|---|---|
| UI / agent client | `GET /api/boards/{product}/cards` | JWT + product authorization; `status`, `limit`, `cursor` |
| UI / agent client | `GET /api/boards/{product}/my-actions` | JWT + product authorization; роль только из claim `role` |
| UI / agent client | `GET /api/boards/{product}/cards/{cardId}` | JWT + product authorization |
| Operations | `GET /hc` | Без `[Authorize]`; shallow health, см. Query API |
| Внутренний scheduler | `BoardPoller.ExecuteAsync` → `BoardPublisher.PublishAsync(product)` | Не HTTP и не доменная команда; сразу первый проход, затем `PollSeconds` |
| Git | `rev-parse`, `ls-tree`, `cat-file` через `IGitSnapshotReader` | Только trusted repository/branch/manifest из конфигурации |

`/metrics` в `Board.Api` **не зарегистрирован**. Нельзя переносить его как фактический
endpoint или считать внешний proxy/metrics частью этого контракта.

## 6. Исходящая коммуникация (Outbound)

| Получатель | Выход | Ограничение |
|---|---|---|
| HTTP client | `BoardListDto`, `BoardItemDto`, ошибки 400/401/403/404/409/503 | GET читает только PostgreSQL snapshot, не Git/Chat |
| PostgreSQL | Внутренняя запись полного поколения и sync-указателя | Только схема `board`; не бизнес-команда клиента |
| Git CLI | Аргументы read-only команд | `git --no-optional-locks -C <trusted repo> ...` |

Исходящих доменных событий, вызовов Chat API, записей в Git и уведомлений нет.

## 7. Ubiquitous Language

- **Product** — ключ `BoardOptions.Projects` и одновременно область авторизации/данных;
  сравнение Ordinal, регистр значим.
- **Card** — один явно выбранный обычный Git blob с строгим ID/title heading и статусом.
- **Manifest** — доверенный `CardPaths` продукта; не поиск файлов и не glob.
- **Generation** — неизменяемый полный снимок `(product, generation)`; нумерация per product.
- **Active generation** — единственный указатель `board_sync.ActiveGeneration`, по которому
  Query выбирает metadata и все строки.
- **Commit SHA** — фактический локальный branch HEAD, прочитанный как полный 40/64-hex SHA.
- **RulesEpoch** — монотонный fence конфигурации правил; хранится отдельно и не входит в
  `rulesVersion`.
- **RulesVersion** — lowercase SHA-256 канонического описания доверенных правил; SHA commit
  в него не входит.
- **Unbuilt** — `ActiveGeneration == null`; Query отвечает 503, а не пустой доской.
- **Empty snapshot** — успешно опубликованное поколение без строк; 200, `items=[]`, `total=0`.
- **Fresh / stale** — вычисляемый на чтении признак успешности и возраста последней сверки;
  stale snapshot остаётся доступным со статусом 200.
- **Next action / next role** — производная интерпретация карточки, а не переход и не факт
  принятия работы. `nextRole=null` не создаёт персонального поручения.
- **Diagnostic** — объяснение неопределённого адресата/правила; не изменяет Git status.

Восемь точных status strings: `Идея`, `На проработке`, `ToDo`, `В работе`, `В паузе`,
`На проверке`, `Закрыта`, `Отклонена`.

## 8. Бизнес-решения

1. Все изменения задачи выполняются уполномоченной ролью в Git; Board только замечает их
   в следующем успешно опубликованном снимке. Прочтение карточки ничего не подтверждает.
2. Публикуются только полные валидные данные. Обычная ошибка после публикации сохраняет
   прошлое поколение и делает его stale; ошибка до первой публикации даёт unbuilt/503.
3. Missing manifest path — ошибка источника, а не удаление карточки. Плановое исключение
   или rename требует изменить доверенный manifest и пройти rules epoch/version rules.
4. Дубли manifest paths или `cardId`, symlink, gitlink/submodule, необычный mode, невалидный
   UTF-8, path traversal/pathspec и нестрогая карточка отвергаются без частичной публикации.
5. `KnownRoles` и `CoordinatorRole` принадлежат продукту. Parser не назначает роль вне
   `KnownRoles`; `KnownRoles` **не используется QueryController как allowlist доступа**.
6. `Идея` назначается только валидному coordinator; `На проработке` — `Прорабатывает`;
   `В работе` — `Исполнитель`; `В паузе` — валидный `Разблокирует`; `На проверке` без поля
   `Вердикт` — `Проверяет`. `ToDo` доступна к взятию без персонального адресата;
   `Закрыта`/`Отклонена` не имеют next action.
7. Любое присутствующее значение `Вердикт`, включая `принято` и `доработка`, не назначает
   решение текущей сдаче: привязки к delivery ID нет. Для двух известных значений действие
   — `Уточнить вердикт по текущей сдаче`, `nextRole=null`.
8. Продукт появляется только через trusted configuration. Код поддерживает несколько
   configured products, но не доказывает, какие из них включены в живой среде.

Полная таблица parser rules — в [05-materialized-views.md](05-materialized-views.md).

## 9. Предположения и неподтверждённые обстоятельства

- Repository path, branch, manifest, roles и epoch доверены эксплуатацией; карточка не может
  переопределить их.
- Git и PostgreSQL доступны процессу, но это не проверяется данным документом запуском.
- Нагрузка, допустимая задержка публикации и фактически настроенные products в pinned code
  не заданы; не выдумывать SLO/TPS.
- Документ не подтверждает Board-first, конкретный production pilot, auto-onboard или
  успешный live run. Это отдельные решения/доказательства вне discovery.

## 10. Зависимости / интеграции

| Зависимость | Тип | Фактическая связь |
|---|---|---|
| Git | Anti-corruption/read-only source adapter | `GitSnapshotReader`; immutable commit objects |
| PostgreSQL | Собственный Read Store | EF Core/Npgsql, startup `Database.Migrate()` |
| Chat identity | JWT issuer/audience compatibility | `iss=aud=chat`, claims `product`, `role`, optional `kind` |
| Agents / процесс задач | Conceptual source of roles and transitions | Нет вызова Agents API; изменения остаются в Git |
| Messages / Chat | Separate Way в runtime Board | Нет таблиц Chat, сообщений, session/read-cursor state |

## Главные source anchors

- `Board.Api/Program.cs` — composition, JWT, migrations, `/hc`, poller registration.
- `Board.Api/Controllers/QueryController.cs` — все business HTTP routes и product checks.
- `Board.Api/Indexing/{GitSnapshotReader,BoardPoller,BoardCardParser,BoardPublisher,BoardRulesVersion}.cs`.
- `Board.Api/Queries/BoardReadService.cs` — read transaction, filters, freshness, pagination.
- `Board.Api/Storage/Migrations/InitialBoardReadStore.cs` — физическая схема.

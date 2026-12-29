# Query API: Board (фактический HTTP AS-IS)

Baseline: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.
Источники: `Controllers/QueryController.cs`, `Program.cs`, `Queries/*.cs`.

## 1. Полный HTTP route inventory

| # | Method | Path | Query parameters | Auth | Success |
|---|---|---|---|---|---|
| Q1 | GET | `/api/boards/{product}/cards` | `status?`, `limit=50`, `cursor?` | JWT + product check | 200 `BoardListDto` |
| Q2 | GET | `/api/boards/{product}/my-actions` | `limit=50`, `cursor?` | JWT + product check | 200 `BoardListDto` |
| Q3 | GET | `/api/boards/{product}/cards/{cardId}` | — | JWT + product check | 200 `BoardItemDto`; unknown card 404 |
| H1 | GET | `/hc` | — | Нет `[Authorize]` | Стандартный HealthChecks response |

В `Board.Api` больше нет controller actions или `Map*` endpoints. **`/metrics` не
зарегистрирован**: при непосредственном обращении к этому приложению это отсутствующий
route (404), а не скрытый Prometheus API. Поведение внешнего proxy в этот инвентарь не
входит. Не выдумывать metrics contract при миграции.

```json qg-601
[
  {"id":"Cards","path":"/api/boards/{product}/cards"},
  {"id":"MyActions","path":"/api/boards/{product}/my-actions"},
  {"id":"Card","path":"/api/boards/{product}/cards/{cardId}"}
]
```

Health — operational route, не доменный Query; поэтому не входит в `qg-601` list.

## 2. Authentication и product rules

`Program.cs` включает JWT Bearer без anonymous bypass:

- symmetric key из обязательного `Jwt:SigningKey`, минимум 32 UTF-8 bytes;
- `ValidateIssuer=true`, `ValidIssuer="chat"`;
- `ValidateAudience=true`, `ValidAudience="chat"`;
- `ValidateIssuerSigningKey=true`, `ValidateLifetime=true`;
- `ClockSkew=30 seconds`, `MapInboundClaims=false`.

`[Authorize]` на `QueryController` выполняется до action. Отсутствующий/невалидный token —
401. Затем `AuthorizedFor(product)` требует одновременно:

1. route `product` является exact Ordinal key `BoardOptions.Projects`;
2. claim `product` точно равен route `product` (Ordinal);
3. claim `role` существует и не whitespace.

Иначе 403, включая валидный token другого/ненастроенного product. Это скрывает существование
cards за product boundary. Claim `kind` не обязателен для доступа, но входит в cursor subject.

**Важно:** `KnownRoles` не проверяется в `AuthorizedFor`; это parser registry для
`nextRole`, а не authorization allowlist. Любая непустая role с правильным product claim
может читать обзор. Не описывать `KnownRoles` как фактическую защиту endpoint.

Products задаются только `Board:Projects` в trusted startup configuration. JWT, Git content
или HTTP request не создают project: **auto-onboard отсутствует**.

## 3. Общие правила Query

- GET читает только собственный PostgreSQL Read Store; никаких обращений к Git, Chat,
  session другого агента или publisher на request path.
- `BoardReadService` открывает `RepeatableRead` transaction, читает active pointer, generation
  и cards в одном snapshot и использует Npgsql execution strategy.
- Нет `ActiveGeneration` — 503 `{"error":"snapshot not built"}`.
- Stale snapshot возвращается 200 с прежними данными и `snapshot.freshness="stale"`.
- Успешный пустой snapshot — 200, `items=[]`, `total=0`, а не 503.
- ASP.NET Core Web JSON использует camelCase для response DTO.

## 4. Response DTO и источники полей

### `BoardListDto`

| JSON field | Тип | Источник |
|---|---|---|
| `snapshot` | `BoardSnapshotDto` | `board_generation` + `board_sync` + freshness calculation |
| `items` | array `BoardCardDto` | Строки `board_card` только активного generation |
| `total` | int | COUNT всего product/generation/filter **до применения cursor** |
| `nextCursor` | string/null | Подписанный cursor последней возвращённой строки, если есть следующая |

### `BoardItemDto`

| JSON field | Тип | Источник |
|---|---|---|
| `snapshot` | `BoardSnapshotDto` | Тот же active snapshot |
| `item` | `BoardCardDto` | Ровно `(product, activeGeneration, cardId)` |

### `BoardSnapshotDto`

| JSON field | Тип | Источник |
|---|---|---|
| `generation` | int64 | `board_generation.Generation` |
| `commitSha` | string | `CommitSha` |
| `rulesVersion` | string | `RulesVersion` |
| `publishedAt` | DateTimeOffset | `PublishedAt` |
| `lastCheckedAt` | DateTimeOffset/null | `board_sync.LastCheckedAt` |
| `freshness` | `fresh` / `stale` | Вычисление ниже |

`RulesEpoch`, `MaxPublishedEpoch`, `LastSuccessfulCheckAt`, `LastAttemptResult` не expose.

### `BoardCardDto`

`cardId`, `title`, `status`, `sourcePath`, `nextAction`, `nextRole`, `blockReason`,
`unblockCondition`, `diagnostic` соответствуют одноимённым `BoardCard` columns. Последние
пять полей nullable. Snapshot ссылка на источник должна строиться клиентом из доверенного
repository + `snapshot.commitSha` + `sourcePath`, не из пользовательского URL.

## 5. Lists, statuses и per-role queue

### Q1 `cards`

- Без `status`: все cards активного поколения.
- Со `status`: exact case-sensitive membership в восьми значениях: `Идея`,
  `На проработке`, `ToDo`, `В работе`, `В паузе`, `На проверке`, `Закрыта`, `Отклонена`.
- Другое значение, включая пустую строку, — 400 `error="Неподдерживаемый status"`.

### Q2 `my-actions`

- Фильтр строго `NextRole == role` из verified claims.
- `status` не является параметром action и не заменяет identity.
- `ToDo` без nextRole не попадает в персональную очередь; чужая/неизвестная parser role
  не попадает ни в одну очередь через назначение.
- GET не снимает и не подтверждает action.

### Q3 `cards/{cardId}`

Неизвестный ID в доступном built product — 404 без custom body. Cross-product request —
403 до lookup. Unbuilt product с правильным access — 503.

## 6. Cursor pagination

- `limit` default 50, допустимый диапазон 1..100; иначе 400 с limit error.
- Сортировка `CardId` ascending через PostgreSQL query; после cursor используется строгий
  keyset predicate `CardId > cursor.CardId`.
- Читаются `limit+1` rows. Лишняя строка удаляется из response; `nextCursor=null`, если её
  нет. `total` остаётся полным COUNT фильтра, а не остатком страниц.
- Cursor — `base64url(payload) + "." + base64url(HMACSHA256(payload))`; ключ — тот же
  UTF-8 `Jwt:SigningKey`. Payload содержит `Generation`, `Product`, `Subject`, `Filter`,
  `CardId` и сериализуется `JsonSerializer` defaults. Подпись не шифрует payload.
- `Subject = product + "|" + role + "|" + kind`; `kind` может быть пустым.
- `Filter`: для `my-actions` — literal `my-actions`; для `cards` — `status` или `""`.
- Смена active generation — 409 `{"error":"snapshot changed; reread list"}`. Нельзя
  смешивать страницы старого/нового snapshot.
- Другой product/subject/filter, неверный HMAC, malformed base64url/JSON/payload — 400
  `error="Cursor привязан к другому запросу"` или `Некорректный cursor` (с деталями
  `ArgumentException` где они есть).

Исходный cursor test реально проверяет filter mismatch, tampering и generation conflict;
его название упоминает cross-product, но такого запроса в теле нет. Пробел не превращать в
доказанное покрытие — см. parity и drift.

## 7. Freshness

`fresh`, только если одновременно:

1. `LastAttemptResult == "ok"`;
2. `LastSuccessfulCheckAt` не null;
3. `now - LastSuccessfulCheckAt <= TimeSpan.FromSeconds(max(1, Board:MaxAgeSeconds))`.

Иначе `stale`. Default `MaxAgeSeconds=120`. `LastCheckedAt` отражает последнюю попытку,
а `LastSuccessfulCheckAt` используется для возраста, но сам не возвращается.

## 8. Status/error matrix

| Условие | Q1/Q2 | Q3 |
|---|---|---|
| Нет/невалидный JWT | 401 | 401 |
| Ненастроенный/чужой product, пустой role | 403 | 403 |
| Snapshot unbuilt | 503 | 503 |
| Stale, но active snapshot есть | 200 + `freshness=stale` | 200 + `freshness=stale` |
| Unknown card | Неприменимо | 404 |
| Invalid status/limit/cursor | 400 | Неприменимо |
| Cursor от другого generation | 409 | Неприменимо |
| Успешный empty list | 200 + `[]`, `total=0` | Неприменимо |

## 9. Health и metrics

`Program` вызывает `AddHealthChecks()` и `MapHealthChecks("/hc")` без регистрации named
DB/Git probes. При работающем pipeline ожидается стандартный 200 `Healthy`, но он не
доказывает built/fresh snapshot, доступность Git или актуальность БД. Миграции выполняются
до `app.Run`; отсутствие connection string/JWT key останавливает startup.

`/metrics` отсутствует. Будущее добавление health probes или metrics — отдельное изменение
контракта с тестами, а не фактический parity item.

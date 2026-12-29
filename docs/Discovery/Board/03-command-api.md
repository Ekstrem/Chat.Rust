# Command API: Board — команд нет, write запрещён

Baseline: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, прежде всего
`Controllers/QueryController.cs` и `Indexing/BoardPublisher.cs`.

## HTTP endpoints

**Отсутствуют.** В Board.Api нет `POST`, `PUT`, `PATCH`, `DELETE` или универсального
command controller. `QueryController` содержит только три GET actions.

```json qg-601
[]
```

Пустой инвентарь выше — фактический command surface, а не пропуск проектирования.

## Намерения и фактический владелец изменения

| Намерение | Где выполняется | Поведение Board |
|---|---|---|
| Создать/взять/вернуть/исполнить задачу | Уполномоченная роль меняет карточку в Git | Нет команды; отразить только в следующем snapshot |
| Проверить/принять/вернуть на доработку | Git-процесс и его доказательства | Нет `Approve`, `Reject`, `Close`; bare verdict не привязан к delivery |
| Поставить/снять паузу | Изменение `Статус`, `Пауза`, `Разблокирует` в Git | Нет write endpoint и автоматического перехода |
| Закрыть/отклонить | Git, закрытие по процессу владельца | Board не подтверждает решение |
| Открыть список/карточку | GET Query API | Не receipt, не accept, не движение read cursor/status |
| Изменить project/repository/branch/manifest/roles | Trusted deployment configuration | Нет self-service/onboard API |
| Пересобрать snapshot | Приватный `BoardPoller`/`BoardPublisher` | Не публичная команда и не доменное событие |

## Запрещённые расширения

Без отдельного нового контракта нельзя добавлять:

- `/close`, `/assign`, `/approve`, `/pause`, `/reopen`, `/rebuild` и аналоги;
- PATCH status/role/verdict, bulk import или generic command endpoint;
- endpoint произвольной Git команды, пользовательский repository URL/ref/path;
- запись в Git/Chat, Chat read cursors или чужие БД;
- auto-onboard product из claims или файла в индексируемом дереве;
- административный write, скрытый под Query route.

## Контрпример приёмки

Исходный тест `BoardSnapshotTests.PublishedSnapshot_IsAtomicAndProductScoped_WhileUnbuiltIsNotEmpty`
с валидным XDiary token отправляет:

```http
POST /api/boards/XDiary/cards/BE-001/close
```

и принимает только 404 или 405. Главный oracle — отсутствие обработчика и любого изменения
Git/projection. Для будущего Rust все write-методы к business surface должны оставаться
404/405, никогда не 2xx; конкретный вариант зависит от наличия route для другого метода.

## Внутренняя запись не является Command API

`BoardPublisher` вставляет `board_generation`/`board_card` и обновляет `board_sync` только
внутри приватного snapshot pipeline. Это запись Read Store, а не Request → Command →
Aggregate → Event. Request DTO, Command DTO, Command Response, Aggregate ID/version,
command events и correlation/idempotency API у Board отсутствуют.

Публичного rebuild endpoint нет. Poller можно только включить/выключить конфигурацией
`Board:EnablePoller` (default `true`); это не разрешение на HTTP-triggered write.

# Agents — rollback и переключение писателя

Локальная реализация и CI-артефакт не являются dev/prod выкладкой. Переключение выполняется только отдельным полномочием после внешней приёмки.

## До переключения

1. Зафиксировать backup и остановить dual-write: одновременно только один writer Agents.
2. Drain in-flight HTTP/gRPC/SSE producers и записать high-watermarks:
   - `Commands.DomainEvents`: aggregate Id, Version, CorrelationToken;
   - `ReadModel.agents`: Product/Role/State/Version и активный SessionId;
   - `ReadModel.agent_session_reservations`: владелец каждой SessionId;
   - `ReadModel.registry_events`: Id и глобальный Sequence.
3. Подтвердить `.NET → Rust` и `Rust → .NET` replay на одних fixtures, incremental == clean Rebuild и отсутствие conflict по CorrelationToken/SessionId.
4. Выполнить resync потребителей через `/agents/session-bindings`; registry SSE cursor не заменяет полный snapshot. При 503 повторять только чтение. Не регистрировать роль повторно для восстановления.

При остановке запуска из-за расхождения журнала, уведомлений, владельцев или версий **не переключать трафик**. Сохранить исходник, сверить независимую копию с полным журналом в изоляции. Не выбирать владельца по времени, не запускать очистку, не создавать уведомления или резервы вручную. При неподтверждённой истории требуется отдельное решение о восстановлении.

[Разбор отказа до HTTP на PG16](STARTUP.md): как отличить потерю проекции от потери уведомлений, проверить прежние курсоры и определить, когда требуется отдельное согласование новой эпохи.

Тот же порядок действует при устойчивом пустом 503 после сбоя записи уведомления или удаления резерва. `200` на `/hc` либо при повторе POST не означает, что снимок готов. Прекратить изменения, сверить четыре набора данных из п. 2. Снятие запрета записи и пересборка проекции сами по себе не устраняют разрыв. Не возобновлять обслуживание до успешной проверки при запуске и сверки полного снимка.

## Переключение и rollback

После переименования сервис называется `agents`, HTTP-маршруты прежние. Перед переключением проверить, что DNS, ссылки на существующие БД и Secret соответствуют [плану переименования](../../service-naming-plan.md). В overlay использовать проверенный AMD64 digest. HTTP слушает 8080, `/hc` и `/health` проверяются перед трафиком. gRPC остаётся opt-in Development pilot и не является production dependency.

Rollback — возврат предыдущего .NET image после drain нового writer. Не выполнять деструктивный EF `Down`. Новые записи `registry_events` используют PascalCase, как и .NET. Не менять существующие `Payload`, `Id` или `Sequence`.

**Граница совместимости:** Rust читает оба формата, но .NET `af970aeb` может пропускать старые строки Rust в camelCase даже при HTTP 200. До переключения проверить на изолированной копии курсоры и весь диапазон, который понадобится потребителям при откате. Если в нём есть такие строки, не считать откат с полным replay подтверждённым. Сверка через `/agents/session-bindings` восстанавливает текущие привязки, не пропущенные события.

В CI [проверка общей БД](../../../tools/check_agents_replay.py) запускает по одному писателю .NET → Rust → .NET → Rust на новой PostgreSQL БД. Проверяются точные кадры до первого heartbeat, фильтрация второго продукта, повторы команд и неизменность старых записей обоих журналов. Отдельный Rust-тест `mixed_registry_replays_both_cursor_formats_and_keeps_camel_case_sse` проверяет и старые строки camelCase.

Режим `--check-restart` проверяет и обычный старт, и запуск с отставшей проекцией после смены, снятия и первого назначения. Сверяются первый успешный снимок, итоговая проекция, оба журнала и резервы до и после повтора тех же команд. Проверка выполняется только на сгенерированных данных.

Режим `--check-registry-failure` по отдельности отклоняет запись уведомления и удаление резерва. Для уже записанного снятия проверяет пустой 503 сразу, после снятия запрета и после повтора с тем же токеном, без дублей в журналах.

Если включён `CHAT_CONTRACT_MODE=legacy`, rollback на standalone .NET/Rust split меняет missing deregister с 200/no-op на 400. До вывода таких consumers сохранять legacy mode на всём rollback window; отсутствие события/no-op не требует data reconciliation.

## Немедленные rollback triggers

- auth/status/differential mismatch, 2xx при deny или раскрытие SessionId в public list;
- duplicate SessionId, CorrelationToken conflict или второй `(Id,Version)`;
- потеря/дубль registry event сверх documented replay/live duplicate;
- incremental projection != clean Rebuild, reservation не совпадает с активной session;
- любой необъяснимый crash-gap `DomainEvents → registry_events`.

Известный baseline crash-gap и отсутствие registry event при Remove не объявляются автоматическим recovery. Перед повторным включением нужны отдельный audit и resync потребителей.

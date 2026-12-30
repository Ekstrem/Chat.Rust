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
4. Выполнить resync потребителей через `/agents/session-bindings`; registry SSE cursor не заменяет полный snapshot.

## Переключение и rollback

После переименования сервис называется `agents`, HTTP-маршруты прежние. Перед переключением проверить, что DNS, ссылки на существующие БД и Secret соответствуют [плану переименования](../../service-naming-plan.md). В overlay использовать проверенный AMD64 digest. HTTP слушает 8080, `/hc` и `/health` проверяются перед трафиком. gRPC остаётся opt-in Development pilot и не является production dependency.

Rollback — возврат предыдущего .NET image после drain нового writer. Не выполнять деструктивный EF `Down`. Schema должна оставаться additive/backward-compatible; данные Rust replay-ятся .NET без преобразования.

Если включён `CHAT_CONTRACT_MODE=legacy`, rollback на standalone .NET/Rust split меняет missing deregister с 200/no-op на 400. До вывода таких consumers сохранять legacy mode на всём rollback window; отсутствие события/no-op не требует data reconciliation.

## Немедленные rollback triggers

- auth/status/differential mismatch, 2xx при deny или раскрытие SessionId в public list;
- duplicate SessionId, CorrelationToken conflict или второй `(Id,Version)`;
- потеря/дубль registry event сверх documented replay/live duplicate;
- incremental projection != clean Rebuild, reservation не совпадает с активной session;
- любой необъяснимый crash-gap `DomainEvents → registry_events`.

Известный baseline crash-gap и отсутствие registry event при Remove не объявляются автоматическим recovery. Перед повторным включением нужны отдельный audit и resync потребителей.

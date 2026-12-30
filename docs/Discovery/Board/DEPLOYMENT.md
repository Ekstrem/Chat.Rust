# Board deployment и rollback (artifact only)

Board остаётся read-only projection. Этот документ описывает запуск проверенного OCI, не разрешение выкатки или Board-first переключения.

## Runtime contract

- ExInfra: `labels.service: board`, `labels.job: agents-communication`. Это метки конфигурации, не новый endpoint. Имя ресурса остаётся прежним до [переключения платформой](../../service-naming-plan.md); ссылки `role: chat-board` и `secret: chat-connections` сохраняются.
- `CHAT_BIND_ADDR=0.0.0.0:8080` по умолчанию; anonymous `/hc` (`Healthy`) и `/health` (`{"status":"ok"}`).
- `CHAT_BOARD_POSTGRES_URL=postgres://user:password@host:5432/BoardDb?sslmode=disable` или `ConnectionStrings__BoardDb` в .NET `Host=...;Port=...;Database=...;Username=...;Password=...;SSL Mode=Disable` форме.
- `CHAT_JWT_SIGNING_KEY` или `Jwt__SigningKey`: минимум 32 UTF-8 bytes; issuer/audience `chat`; bypass отсутствует.
- `Board__EnablePoller`, `Board__PollSeconds`, `Board__MaxAgeSeconds`, `Board__ParserVersion`, `Board__NextActionVersion`.
- Для каждого trusted product: `Board__Projects__{product}__RepositoryPath`, `Branch`, `RulesEpoch`, `CardPaths__N`, `KnownRoles__N`, optional `CoordinatorRole`.
- RepositoryPath — абсолютный trusted local mount. OCI содержит `git`; safe.directory разрешает mounted repo, но reader выполняет только `rev-parse`, `ls-tree`, `cat-file` и не запускает код/рабочее дерево.
- `/metrics` и write routes отсутствуют. Board не использует DTF Event Store; DTF revision label фиксирует общую платформенную baseline, а не скрытую зависимость.

## Startup and publish

1. Миграция BoardDb additive/idempotent: `board_sync`, `board_generation`, `board_card`; destructive Down отсутствует.
2. Poller читает только configured refs и explicit CardPaths. Ошибка Git/parser оставляет прежний snapshot stale; unbuilt не превращается в пустую очередь.
3. Full generation и ActiveGeneration переключаются одной транзакцией. Epoch rollback — только новым большим RulesEpoch с прежним manifest.

## Rollback .NET ↔ Rust

1. Зафиксировать одинаковые trusted projects, rulesEpoch и JWT config. Не уменьшать epoch для отката правил.
2. Остановить новый Rust poller (`Board__EnablePoller=false`) и дождаться завершения текущего процесса/build. Прерванная транзакция откатывается без частичной генерации.
3. Вернуть .NET poller/routing или оставить Rust только для чтения. Данные BoardDb не удалять; старые поколения нужны для аудита.
4. Для возврата прежних правил создать новый больший epoch с прежним CardPaths/roles, а не изменять старый epoch retroactively.
5. Проверить `/hc`, authenticated cards/my-actions, freshness и generation. Ошибка чтения — не empty queue.
6. Одновременные publishers допустимы технически через project lock/fences, но для эксплуатационного rollback сначала останавливают новый writer, затем включают старый, чтобы не создавать лишние поколения.

Локальные CI/OCI receipts не являются dev/prod smoke, разрешением на deployment или подтверждением Board-first адресации.

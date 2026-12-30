# План: имена микросервисов и namespaces в Chat.Rust

Статус: **имена Rust и метрики согласованы с @DO; переключение имён ресурсов и DNS — отдельный этап платформы** · дата 2026‑12‑30 · автор: @MRD (Rust)

## 1. Решение по именам

| Уровень | Имя |
|---|---|
| Логическое имя приложения | **AgentsCommunication** |
| Репозиторий, продукт ExInfra и пространства имён Kubernetes | `Chat.Rust`, `chat`, `chat-*` — без изменений |
| Общий `job` в Prometheus | `agents-communication` |
| Префикс образов GHCR | `ghcr.io/ekstrem/agentscommunication/` |
| Идентификаторы сервисов, `labels.service`, суффикс образа и целевые имена ресурсов | **messages**, **agents**, **access-control**, **board** |

Правила:

1. Имя микросервиса = имя ограниченного контекста (`03-ddd/README.md`) без префикса `BC-`; без продуктовых префиксов (`chat-*`, `loopmaker-*`).
2. Единое написание идентичности — kebab‑case в нижнем регистре (`access-control`). Оно одинаково валидно в k8s/DNS, в имени образа GHCR и в значении метки Prometheus. Для имён БД‑ролей и Secret это правило **не** применяется (см. §2).
3. В Rust аналог namespace — имя крейта: `<контекст>_<слой>` (`messages_domain`, `messages_api`). Правило уже соблюдено для `agents_*`, `access_control_*`, `board_*`; меняются только крейты чат‑канала.
4. Изменяются только идентификаторы. Логика, контракты и доменные типы не меняются.

## 2. Что меняется в Rust

| Объект | Сегодня | После |
|---|---|---|
| Крейты чат‑канала (7): domain, domain-services, internal-contracts, application, storage, api, tests | `crates/chat-*`, пути `chat_*` | `crates/messages-*`, пути `messages_*` |
| Бинарник чат‑канала | `chat-api` | `messages-api` |
| Крейты Agents / AccessControl / Board | `services/{agents,access-control,board}` | без изменений |
| `service_name` в `metrics.rs` (3 сервиса) | `chat-messages`, `chat-agents`, `chat-access` | `messages`, `agents`, `access-control` |
| Identity‑метрика `chat_service_info` | одинаковая для всех | `messages_service_info`, `agents_service_info`, `access_control_service_info` |
| Прочие family чат‑канала (`chat_sse_events_sent_total`, `chat_process_cpu_time_seconds_total`) | префикс `chat_` | префикс `messages_` |
| Фильтры лога | `chat_api=info` (`crates/chat-api/src/main.rs`, `tools/run_cqrs_fixture.py`) | `messages_api=info` |
| `#[bounded_context = "chat_domain::Chat"]` (internal-contracts) | `chat_domain` | `messages_domain` |
| `exinfra.yaml` ×4: `labels` | `labels: { service: chat-*, job: chat }` | `labels: { service: <имя>, job: agents-communication }` |
| `exinfra.yaml` ×4: `name` | `chat-messages` / `chat-agents` / `chat-accesscontrol` / `chat-board` | **Без изменений в Rust-релизе.** Платформа переключает `name` вместе с фиксацией прежних БД и Secret (§5). |
| `exinfra.yaml` ×4: БД и Secret (`db.connections` — `role:`/`database`, `secret: chat-connections`) | `chat-messages`, `chat-messages-read`, `chat-agents(-read)`, `chat-accesscontrol(-read)`, `chat-board`; `chat-connections` | **без изменений** — переименование БД‑ролей/баз и Secret требует переноса данных; @DO после merge фиксирует старые `db.role`/`database` и `chat-connections` явно |
| `Services__AccessControl` в `services/messages/exinfra.yaml` и prod overlay | `http://chat-accesscontrol:8092/` | **Без изменений до переключения DNS.** Затем @DO одновременно ставит `http://access-control:8092/` в обоих местах. |
| Образы GHCR (4 workflow, job `ghcr`) | `ghcr.io/ekstrem/agentscommunication/{messages,access-control,agents,board}:sha-<7>` (main 90875d8, PR #6) | **без изменений** — пути уже работают, все 4 main‑CI success, digest'ы получены |
| Тесты, ссылающиеся на строки identity | `metrics_parity`, `budget_cqrs`, `auth_parity`, agents `http_api` | обновляются на новые значения |
| `README.md`, `DOTNET_TO_RUST_MIGRATION.md`, `docs/*` (упоминания `chat-api`/`chat-messages` как имен сервиса) | старые имена | новые имена |

Объём кода: 7 каталогов крейтов, ≈95 строк путей/`use`, `Cargo.lock` (root), cross‑workspace зависимости `access-control-tests` → `messages_api`/`messages_storage`, 4 workflow, 4 `exinfra.yaml`, `services/messages/Dockerfile`.

### Что не меняется (домен и контракты, не namespaces)

- Доменные типы `Chat`, `ChatCommands`, `ChatQueries`, `ChatAnemicModel`, `ChatResult`.
- Имена интеграционных событий `chat.*` (например, `chat.message-addressed.v1`), gRPC‑пакет `chat.agents.v1`, JWT‑issuer `"chat"`, claim `product: "Chat"`.
- Схемы БД `Commands` / `ReadModel`, HTTP‑маршруты, формат ответов.
- Persisted‑имена Event Store (`BoundedContext`, `CommandName`, `SubjectName`) — строковые имена интерфейсов агрегатов, от имён крейтов не зависят: чтение исторических событий не затрагивается.

## 3. Как имена будут видны в Prometheus

| Метка / метрика | Сегодня | После |
|---|---|---|
| `service` и `service_name` на метрике идентичности | `chat-messages` / `chat-agents` / `chat-access` | `messages` / `agents` / `access-control`. У Board нет `/metrics`; новые метрики не добавляются. |
| `job` (scrape job из `labels.job`) | `chat` | `agents-communication` |
| `service` (`labels.service`) | `chat-*` | имя микросервиса |
| Семейства метрик | `chat_service_info`, `chat_sse_events_sent_total`, `chat_process_cpu_time_seconds_total`, `chat_process_memory_working_set_bytes` | `messages_service_info`, `agents_service_info`, `access_control_service_info`, `messages_sse_events_sent_total`, `messages_process_cpu_time_seconds_total`, `messages_process_memory_working_set_bytes` |

Имена семантических метрик OTel не меняются — меняются только значения меток и имена кастомных family. Дашборды и алерты, ссылающиеся на `chat_service_info` / `service="chat-*"`, в этом репозитории отсутствуют (платформенный репозиторий) — обновить при переименовании метрик.

## 4. Оценка и порядок работ

| Этап | Содержание | Оценка |
|---|---|---|
| 1 | Скрипт переименования и dry‑run отчёт: diff содержит только идентификаторы, 0 изменений в логике | 0,5 д |
| 2 | Крейты `chat-*` → `messages-*`: 7 каталогов, пути/`use`, `Cargo.lock`, cross‑deps, identity‑строки, тесты | 1 д |
| 3 | `labels` в четырёх `exinfra.yaml`, `services/messages/Dockerfile` и документация. Имена пакетов GHCR и привязки инфраструктуры не меняются | 0,5 д |
| 4 | Gates: `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build`, `cargo test` в 4 workspace; PostgreSQL‑suite в CI | 0,5 д |
| **Итого** | | **2–2,5 чел‑дня** |

Порядок: валидация имён → [dry-run](service-naming-dry-run-report.md) → переименование → проверки локально и в ветке → fast-forward в main → CI и проверка GHCR.

Отчёт воспроизводится командой `python tools/service_rename_dry_run.py --root <каталог экспорта 90875d8>`. Без `--root` проверяется текущая версия. Сравнение метрик проверяется отдельно: `python -B -m unittest discover -s tools -p test_service_metrics.py`.

## 5. Границы поставки

1. Rust: имена, метрики, сборка и выпуск образов в существующие пакеты GHCR. Домен и внешние контракты не меняются.
2. Платформа (@DO): до доставки закрепить прежние `db.role`/`database` и Secret, проверить сгенерированные имена (например, `chat-test-chat-messages` и `chat-messages-db`, а не `chat-test-messages` и `messages-db`). Сохранение ссылок в исходных карточках само по себе этого не гарантирует.
3. Платформа: проверить, не созданы ли дубликаты карточек по промежуточным ревизиям `761c2c5` и `49d2a64`. Переключать имена ресурсов, DNS, `Services__AccessControl` и маршруты согласованно; обновить дашборды и алерты. Выпуск образов не означает выкладку.

## 6. Решение по меткам

@DO подтвердил единый `job: agents-communication` для четырёх сервисов и отдельное значение `labels.service` для каждого (`d5e64a3c`). В самих сервисах метки идентичности относятся к `*_service_info`, не ко всем рядам HTTP, БД или процесса.

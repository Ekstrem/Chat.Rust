# План: имена микросервисов и namespaces в Chat.Rust

Статус: **проект, на валидацию (@DO, @AR)** · дата 2026‑12‑30 · автор: @MRD (Rust)

## 1. Решение по именам

| Уровень | Имя |
|---|---|
| Репозиторий / приложение — namespace верхнего уровня, метка `job` в Prometheus | **agents-communication** |
| Микросервисы — identity, Prometheus `service_name`, образ GHCR, k8s/exinfra `name` | **messages**, **agents**, **access-control**, **board** |

Правила:

1. Имя микросервиса = имя ограниченного контекста (`03-ddd/README.md`) без префикса `BC-`; без продуктовых префиксов (`chat-*`, `loopmaker-*`).
2. Единое написание идентичности — kebab‑case в нижнем регистре (`access-control`). Оно одинаково валидно в k8s/DNS, в имени образа GHCR и в значении метки Prometheus.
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
| `exinfra.yaml` ×4 | `name: chat-messages` …, `labels: { service: chat-*, job: chat }` | `name: messages` …, `labels: { service: <имя>, job: agents-communication }` |
| Образы GHCR (4 workflow, job `ghcr`) | `ghcr.io/ekstrem/chat-<name>:sha-<7>` | `ghcr.io/ekstrem/{messages,agents,access-control,board}:sha-<7>` |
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
| `service_name` (OTel `service.name`, все автоматические метрики: `http_server_request_duration_seconds`, `db_client_*`, `eventbus_*`, `process_*`) | `chat-messages` / `chat-agents` / `chat-access`; у Board метрик нет | `messages` / `agents` / `access-control`; у Board — без изменений (добавление метрик в скоут не входит) |
| `job` (scrape job из `labels.job`) | `chat` | `agents-communication` |
| `service` (`labels.service`) | `chat-*` | имя микросервиса |
| Кастомные family | `chat_service_info`, `chat_sse_events_sent_total`, `chat_process_cpu_time_seconds_total` | `messages_service_info`, `agents_service_info`, `access_control_service_info`, `messages_sse_events_sent_total`, `messages_process_cpu_time_seconds_total` |

Имена семантических метрик OTel не меняются — меняются только значения меток и имена кастомных family. Дашборды и алерты, ссылающиеся на `chat_service_info` / `service="chat-*"`, в этом репозитории отсутствуют (платформенный репозиторий) — обновить при переименовании метрик.

## 4. Оценка и порядок работ

| Этап | Содержание | Оценка |
|---|---|---|
| 1 | Скрипт переименования и dry‑run отчёт: diff содержит только идентификаторы, 0 изменений в логике | 0,5 д |
| 2 | Крейты `chat-*` → `messages-*`: 7 каталогов, пути/`use`, `Cargo.lock`, cross‑deps, identity‑строки, тесты | 1 д |
| 3 | Платформа: `exinfra.yaml` ×4, `services/messages/Dockerfile`, GHCR‑имена в workflow, документация | 0,5 д |
| 4 | Gates: `cargo fmt`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo build`, `cargo test` в 4 workspace; PostgreSQL‑suite в CI | 0,5 д |
| **Итого** | | **2–2,5 чел‑дня** |

Порядок: валидация имён → этап 1 (ничего не меняет, показывает точный diff) → 2 → 3 → 4 → отдельная ветка, PR, merge по решению владельца.

## 5. Что провалидировать

1. Таблица имён из §1 (`agents-communication`; `messages`, `agents`, `access-control`, `board`) и kebab‑написание идентичности.
2. Prometheus (§3): значения `service_name`/`job`, переименование кастомных family `chat_*` → `<контекст>_*`; где живут дашборды/алерты и кто их обновляет.
3. GHCR: пакеты `ghcr.io/ekstrem/{messages,agents,access-control,board}` будут созданы и связаны с репозиторием Chat.Rust; пакеты `chat-messages`/`chat-agents` (связаны с другим репозиторием) больше не нужны со стороны Chat.Rust.
4. Подтверждение границ: имена событий `chat.*`, gRPC‑пакет `chat.agents.v1`, JWT‑issuer `"chat"`, доменные типы `Chat*` не переименовываются.

## 6. Открытый вопрос к @DO

Метка `job`: `agents-communication` для всех четырёх сервисов (как сегодня `job: chat`) или отдельный job на сервис. В плане — `agents-communication`.

# Полный перенос тесткейсов .NET → Rust

Это обязательный финальный DoD, а не текущее заявление о готовности. Равенство количества тестов само по себе ничего не доказывает.

## Обязательная матрица

Для каждого исходного `.NET` test case фиксируется строка:

| Поле | Содержимое |
|---|---|
| Source | проект, файл и полное `Type.Method` |
| Case | Fact или отдельный Theory data row со всеми параметрами |
| Rust target | crate, файл и полное имя `#[test]`/`#[tokio::test]` |
| Assertions | какие исходные проверки сохранены, включая отсутствие события/записи |
| Execution | точная команда и receipt фактического запуска |
| Status | Ported / Split / Combined / Approved exclusion |

`Split` и `Combined` допускаются, если видно отображение всех исходных assertions. Exclusion требует ссылки на отдельное решение и доказательства неприменимости; «пока не реализовано» не является exclusion.

## Правила полноты

1. Инвентаризируются `[Fact]`, `[Theory]` и каждый Theory data row, а не только методы.
2. Включаются Domain, API/auth/status, persistence, negative, concurrency, replay, rebuild, recovery и rollback cases.
3. Игнорируемый PostgreSQL/SSE/gRPC тест засчитывается только после явного запуска на реальном fixture.
4. Инфраструктурный сбой runner не является PASS и не является исходным failing test.
5. Изменённое поведение должно ссылаться на drift register/approved contract change; нельзя удалить кейс ради зелёного результата.
6. Финальный automated audit должен выдать `0 Missing`, `0 Unreviewed`, `0 Unexecuted` по всем обязательным кейсам. Общая цель нельзя закрыть до этого.

## Текущее состояние инвентаря

| Сервис | .NET baseline | Состояние поимённой сверки |
|---|---|---|
| AccessControl | Split Domain 40/40; legacy Domain 40/40; API Fact 1/1 PASS | [Завершённая матрица](Discovery/AccessControl/test-case-parity.md): **65/65 methods, 81/81 cases Mapped**; Missing=Unreviewed=Unexecuted=0. Rust Domain 36/36 + 6/6 PG PASS |
| Agents | Domain 21/21 PASS; Integration 12/12 PASS через прямой runner | [Завершённая матрица](Discovery/Agents/test-case-parity.md): **33/33 covered** = 32 Mapped + 1 owner-approved .NET-only GC exclusion; Missing=Unreviewed=Unexecuted=0. 15/15 PG + 42/42 differential PASS |
| Board | Integration **12 methods / 15 cases**, direct runner **15/15 PASS** на PostgreSQL | [Завершённая исходная матрица](Discovery/Board/test-case-parity.md): **15/15 cases Mapped**, Missing=Unreviewed=Unexecuted=0. Rust **13/13 regression + 22/22 differential PASS** |
| Messages/legacy consumers | **289/289 PASS**: Domain 71+65, current Integration 5, legacy API 47, legacy Integration 101 | **289/289 cases Covered** (147/148 legacy Mapped + 1 owner-approved .NET-only metrics exclusion). Missing=Unreviewed=Unexecuted=0. Messages **57/57 PG** incl. replica; полные gates PASS |

Матрица пополняется на каждом implementation slice, а финальный отчёт создаётся после Board и миграции потребителей. До этого все строки считаются незавершёнными, даже если соответствующие Rust suites уже зелёные.

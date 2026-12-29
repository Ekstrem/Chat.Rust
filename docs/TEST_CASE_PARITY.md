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
| AccessControl | Split Domain 40/40; legacy Domain 40/40; API Fact 1/1 PASS | [Завершённая матрица](Discovery/AccessControl/test-case-parity.md): **65/65 methods, 81/81 cases Mapped**; Missing=Unreviewed=Unexecuted=0. Rust Domain 36/36 + **12/12 PG** PASS |
| Agents | Standalone Domain 21/21 + Integration 12/12; legacy Domain 21/21 PASS | [Standalone](Discovery/Agents/test-case-parity.md): **33/33 Covered** = 32 Mapped + 1 GC exclusion. [Legacy](Discovery/Agents/legacy-test-case-parity.md): **21/21 Covered** = 19 Mapped + 2 CLR Assert.Same exclusions. **23/23 PG** + 42/42 differential PASS |
| Board | Integration **12 methods / 15 cases**, direct runner **15/15 PASS** на PostgreSQL | [Завершённая исходная матрица](Discovery/Board/test-case-parity.md): **15/15 cases Mapped**, Missing=Unreviewed=Unexecuted=0. Rust **13/13 regression + 22/22 differential PASS** |
| Messages/legacy consumers | **289/289 PASS**: Domain 71+65, current Integration 5, legacy API 47, legacy Integration 101 | **289/289 cases Covered** = 288 Mapped + 1 owner-approved metrics exclusion. Missing=Unreviewed=Unexecuted=0. Messages **56/56 PG + 1/1 replica**; полные gates PASS |

## Финальный source-case итог

Инвентаризированы ровно **12 .NET test projects** по `<IsTestProject>`, xUnit и `Microsoft.NET.Test.Sdk`; дополнительных test projects в pinned `src/` не найдено. Source cases включают normalized duplicate legacy suites как отдельные исходные строки, а не как независимые требования.

**439/439 Covered = 435 Mapped + 4 owner-approved exclusions**: AccessControl 81, Agents standalone 33 + legacy 21, Board 15, Messages 289. По всем обязательным строкам **Missing=Unreviewed=Unexecuted=0**. Exclusions: один .NET GC, два CLR `Assert.Same`, один case с CLR/Kestrel metric families; fictitious Rust values не создаются.

Полные Cargo gates четырёх workspaces PASS. Все ignored suites выполнены: Messages 56 + AccessControl 12 + Agents 23 + Board 13 = **104/104**, отдельная 3-node replica **1/1**, итого **105/105 PASS**. Machine summary — [test-parity-results.json](Discovery/test-parity-results.json).

Consumer migration/cutover не подменяется этим результатом: фактический source inventory и rollback ограничения находятся в [legacy-consumer-inventory.md](Discovery/legacy-consumer-inventory.md); внешние smoke/front-e2e и cutover выполняет CD по отдельным полномочиям.

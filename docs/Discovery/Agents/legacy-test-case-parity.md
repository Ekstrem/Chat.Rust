# Agents / legacy `Chat.Agents.Domain.Tests` — test-case parity .NET → Rust

## 1. Границы, источники и единицы подсчёта

Это **additive source audit только legacy domain suite**. Он дополняет завершённый [основной AG-09 audit](test-case-parity.md), но не заменяет его и не повторяет standalone `Agents.Domain.Tests` / `Agents.IntegrationTests` матрицы и execution receipts. Основной audit остаётся источником standalone summary **15 методов / 21 case, все Mapped**; эти 21 case не складываются с legacy cases как независимые требования.

- .NET pin: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`.
- Standalone source для сравнения: `src/Agents.Domain.Tests`.
- Legacy source этой матрицы: `src/Chat.Agents.Domain.Tests`; все `Fact` / `Theory` находятся в `AgentLifecycleTests.cs`. `AgentFixture.cs` содержит setup/helper assertions, но не самостоятельные test cases; csproj также не содержит cases.
- Инвентарь legacy: **15 test methods = 11 Fact + 4 Theory; 21 source row = 11 Fact + 10 отдельных `InlineData` rows**. Рабочие копии обоих .NET test projects не отличаются от pinned commit.
- Rust source snapshot: `8c3f9307992350aa01c63220c360d91118620e84` плюс reviewed working-tree изменения legacy mode; окончательный опубликованный SHA фиксируется после полных gates. Прежние blob ids до legacy mode не используются как receipt текущего кода.
- .NET legacy baseline повторно выполнен `dotnet run --project src/Chat.Agents.Domain.Tests/Chat.Agents.Domain.Tests.csproj --configuration Release`: **21/21 PASS**, Errors/Failed/Skipped/Not Run = 0. Rust execution указывается отдельно после реализации owner-approved legacy mode; source mapping сам по себе не является Rust PASS.

Обозначения:

- `domain` — [`services/agents/crates/agents-domain/tests/domain.rs`](../../../services/agents/crates/agents-domain/tests/domain.rs).
- `golden` — [`services/agents/crates/agents-tests/tests/golden_compat.rs`](../../../services/agents/crates/agents-tests/tests/golden_compat.rs).
- `ALT` — pinned `Chat.Agents.Domain.Tests.AgentLifecycleTests` в `src/Chat.Agents.Domain.Tests/AgentLifecycleTests.cs`; номера `L…` ниже относятся к этому pinned файлу.
- `assert_exception(expected)` — фактический helper `domain.rs:31–43`: `Exception`, `!is_publishable()`, `try_event().is_err()` и хотя бы один reason содержит `expected`. Перечисление helper в строке включает все четыре assertion.

Статусы соответствуют правилам основного Agents audit:

- **Mapped** — каждый observable assertion конкретной legacy Fact/Theory row сохранён одним или явно перечисленными Rust tests. Различие произвольных session/role/version values допустимо только при сохранении validation class и assertions.
- **Missing** — связанного Rust test для сценария нет.
- **Unreviewed** — связанный Rust test есть и просмотрен, но часть legacy assertions не перенесена либо фактический Rust oracle противоположен legacy. Такая строка **не Covered** и требует отдельного решения/уточнения, а не молчаливого exclusion.
- **Covered by Approved exclusion** — все переносимые observable assertions выполнены; конкретный platform-only assertion исключён прямым решением владельца, без утверждения о буквальном Rust port.

## 2. Normalized source identity и фактический legacy drift

Нормализация ограничена только textual replacement `Chat.Agents.Domain` → `Agents.Domain`; имена методов, Theory rows и assertions не переписывались и не удалялись. Сравнение выполнено по содержимому pinned blobs, case-sensitive.

| Source pair после namespace normalization | Фактический результат |
|---|---|
| `AgentFixture.cs` | Полностью идентичны. |
| `Agents.Domain.Tests.csproj` / `Chat.Agents.Domain.Tests.csproj` | Полностью идентичны после normalization, включая `RootNamespace` и ProjectReference. |
| `AgentLifecycleTests.cs` | Одинаковые 238 строк, класс, 15 методов и 21 row; отличаются **ровно три assertion pairs**, перечисленные ниже. Raw Git blob ids различны: standalone `963c5534…`, legacy `332d9bba…`. |

| Drift | Legacy assertion | Standalone assertion на той же normalized позиции | Значение для parity |
|---|---|---|---|
| **LD-01**, repeated same binding, legacy `L128` | `Assert.Same(previous, Model(result))` | Равенство `previous.Version` и returned Version | Owner разрешил exclusion только CLR reference identity; observable Success/empty diff/Version/correlation обязательны и выполнены. |
| **LD-02**, repeated deregister Unbound, legacy `L177` | `Assert.Same(unbound, Model(result))` | Равенство `unbound.Version` и returned Version | Аналогичный owner-approved exclusion только CLR reference identity; остальные assertions не исключены. |
| **LD-03**, deregister missing agent, legacy `L199` | `Success` и empty changed-VO diff | `Exception` и empty changed-VO diff | Прямой конфликт oracle. Standalone choice также зафиксирован в [AG-D-02](drift-register.md), но это не превращает legacy `Success` в Mapped. |

Таким образом, legacy нельзя молча исключить как «полный namespace duplicate»: **18/21 rows normalized-identical и сохраняют исходные assertions**, а **3/21 rows содержат явный drift**.

## 3. Поимённая legacy matrix — каждая Fact/Theory row

Для normalized-identical строк подробное сравнение со standalone находится в [основной матрице](test-case-parity.md); ниже не дублируется её .NET narrative, а указываются те же фактические Rust tests и их конкретные assertions. Для LD-01…LD-03 перечислены также недостающие/конфликтующие legacy expectations.

| # | Legacy Fact / отдельная Theory row | Фактический Rust test и assertions | Status |
|---:|---|---|---|
| 1 | **Fact** `ALT.RegisterSession_WhenFirstRegistration_ShouldCreateBoundAgent` (`L9–30`) | `domain::first_register_creates_bound_state_and_registered_at_is_version` (`domain.rs:46–61`): `Success`; Root=`Chat/@BE`; Bound; `version=1000`; session=`session-a`; `registered_at=1000`; наличие `Root/SessionBinding/State`. `golden::rust_lifecycle_emits_the_same_changed_vo_envelopes_as_dotnet` (`golden_compat.rs:64–107`) дополнительно сравнивает полный sorted register envelope с golden и тем закрывает точный набор из трёх ключей/payload. | **Mapped** |
| 2 | **Theory** `ALT.RegisterSession_WhenSessionIdEmpty_ShouldReject`, `sessionId=""` (`L33`) | `domain::strict_role_product_identity_and_session_rules_match_dotnet`: точный empty input (`domain.rs:161–164`) проходит `assert_exception("sessionId")`. | **Mapped** |
| 3 | **Theory** тот же метод, `sessionId="   "` (`L34`) | Тот же Rust test: точный three-spaces input (`domain.rs:165–168`) проходит `assert_exception("sessionId")`. | **Mapped** |
| 4 | **Fact** `ALT.RegisterSession_WhenSubjectDiffersFromRole_ShouldAllowOpenRegistration` (`L44–55`) | `domain::first_register_creates_bound_state_and_registered_at_is_version` + `registered()` (`domain.rs:22–29,46–53`): actor=`@BE@Chat` отличается от aggregate Role=`@BE`; проверены `Success` и сохранённый Root.Role=`@BE`. | **Mapped** |
| 5 | **Theory** `ALT.RegisterSession_WhenIdentityPartEmpty_ShouldReject`, `(product="", role=@BE)` (`L58`) | `domain::strict_role_product_identity_and_session_rules_match_dotnet` (`domain.rs:157–160`): точный Product empty / Role=`@BE`; `assert_exception("product/role")`. | **Mapped** |
| 6 | **Theory** тот же метод, `(product=Chat, role="")` (`L59`) | Тот же Rust test (`domain.rs:153–156`): Product=`Chat` / точный Role empty; `assert_exception("product/role")`. | **Mapped** |
| 7 | **Theory** `ALT.RegisterSession_WhenRoleNotAtomic_ShouldReject`, `role="@DO@DigiTFactory"` (`L70`) | `domain::strict_role_product_identity_and_session_rules_match_dotnet` (`domain.rs:147–152`): эквивалентный composite input `@BE@Chat`; `assert_exception("composite role not allowed")`. | **Mapped** |
| 8 | **Theory** тот же метод, `role="@X@Y"` (`L71`) | Тот же composite branch и assertions (`domain.rs:147–152`); Rust `@BE@Chat` сохраняет тот же two-`@` validation class, хотя arbitrary role value другое. | **Mapped** |
| 9 | **Theory** тот же метод, `role="DO"` (`L72`) | Тот же Rust test: missing-`@` input `BE`; `assert_exception("composite role not allowed")` (`domain.rs:147–152`). | **Mapped** |
| 10 | **Theory** тот же метод, `role="@DO "` (`L73`) | Тот же Rust test содержит **точное** значение `@DO ` и `assert_exception("composite role not allowed")` (`domain.rs:147–152`). | **Mapped** |
| 11 | **Theory** `ALT.RegisterSession_WhenRoleHasDigitsOrUnderscore_ShouldAllow`, `role="@R2"` (`L84`) | `domain::strict_role_product_identity_and_session_rules_match_dotnet` (`domain.rs:169–174`): точный `@R2`; `Success` и returned Root.Role равен input. | **Mapped** |
| 12 | **Theory** тот же метод, `role="@DO_2"` (`L85`) | Тот же loop (`domain.rs:169–174`): точный `@DO_2`; `Success` и returned Root.Role равен input. | **Mapped** |
| 13 | **Fact** `ALT.RegisterSession_WhenNewSession_ShouldReplaceBindingWithoutChangingIdentity` (`L94–114`) | `domain::rebind_replaces_only_session_binding` (`domain.rs:80–97`): `Success`; Root равен previous; previous сохраняет `session-a`; returned имеет `session-b`, `registered_at=2000`; changed-VO `len==1` и единственный ключ `SessionBinding`. | **Mapped** |
| 14 | **Fact** `ALT.RegisterSession_WhenSameBindingRepeated_ShouldReturnNoOpSuccess` (`L116–130`, **LD-01**) | `domain::same_binding_is_successful_noop_without_event_or_new_correlation` (`domain.rs:64–77`): `Success`, empty changed-VO diff, равные Version и correlation token. Только legacy `Assert.Same(previous, Model(result))` исключён прямым решением владельца как CLR reference identity; helper `model()` клонирует result model (`domain.rs:14–16`), поэтому value equality не выдаётся за `Assert.Same`. | **Covered by Approved exclusion** |
| 15 | **Fact** `ALT.RegisterSession_WhenIdentityChanged_ShouldReject` (`L132–145`) | `domain::strict_role_product_identity_and_session_rules_match_dotnet` (`domain.rs:175–184`): product-only change на `OtherProduct`, Role остаётся `@BE`; `assert_exception("неизменна")`. | **Mapped** |
| 16 | **Fact** `ALT.DeregisterSession_WhenBound_ShouldBecomeUnboundAndClearBinding` (`L147–163`) | `domain::deregister_and_existing_unbound_follow_distinct_noop_rules` (`domain.rs:100–108`): `Success`, Unbound, binding=`None`, `SessionBinding` присутствует. `golden::rust_lifecycle_emits_the_same_changed_vo_envelopes_as_dotnet` (`golden_compat.rs:79–106`) сравнивает полный deregister envelope: ровно `SessionBinding/State`, без `Root`, что сохраняет identity/diff assertion. | **Mapped** |
| 17 | **Fact** `ALT.DeregisterSession_WhenAlreadyUnbound_ShouldReturnNoOpSuccess` (`L165–179`, **LD-02**) | `domain::deregister_and_existing_unbound_follow_distinct_noop_rules` (`domain.rs:109–113`): repeated deregister даёт `Success`, empty changed-VO diff и Version равен Unbound Version. Только `Assert.Same(unbound, Model(result))` исключён владельцем как CLR reference identity; `model()` возвращает clone (`domain.rs:14–16`), fictitious identity assertion не создаётся. | **Covered by Approved exclusion** |
| 18 | **Fact** `ALT.DeregisterSession_WhenSubjectDiffersFromRole_ShouldAllowOpenDeregistration` (`L181–191`) | Первый deregister в `domain::deregister_and_existing_unbound_follow_distinct_noop_rules` (`domain.rs:100–108`): actor=`@BE@Chat` отличается от Root.Role=`@BE`, созданного `registered()` (`22–29`); проверены `Success` и Unbound. | **Mapped** |
| 19 | **Fact** `ALT.DeregisterSession_WhenAgentDoesNotExist_ShouldReturnNoOpSuccess` (`L193–201`, **LD-03**) | `domain::legacy_missing_identity_deregister_is_an_exact_successful_noop` (`domain.rs:68–88`): Split остаётся Exception, Legacy возвращает Success, exact equal model, empty reasons/diff, not publishable и `try_event().is_err()`; Removed остаётся Exception. Реальный PG `http_api::missing_identity_deregister_defaults_to_split_400_and_legacy_200_without_writes` (`http_api.rs:246–294`): default Split 400, explicit Legacy 200, deterministic nonnil agentId, empty reasons, retry equality и нулевые DomainEvents/registry/reservations/agents. Execution: domain **11/11 PASS**, targeted PG **1/1 PASS**. | **Mapped (Split + Legacy opt-in)** |
| 20 | **Fact** `ALT.RemoveAgent_WhenBound_ShouldBecomeRemovedAndClearBinding` (`L203–216`) | `domain::remove_is_terminal_for_every_command` (`domain.rs:120–125`): `Success`, Removed, binding=`None`. `golden::rust_lifecycle_emits_the_same_changed_vo_envelopes_as_dotnet` (`golden_compat.rs:86–106`) требует exact remove envelope только с `State`; `golden::replays_dotnet_full_lifecycle_and_exact_guid_layout` (`110–127`) подтверждает финальные Product=`Chat`, Role=`@BE`, Removed и binding=`None`. | **Mapped** |
| 21 | **Fact** `ALT.AgentCommands_WhenRemoved_ShouldRejectEveryCommand` (`L218–237`) | `domain::remove_is_terminal_for_every_command` (`domain.rs:126–142`): после Removed каждый RegisterSession, DeregisterSession и RemoveAgent отдельно проходит `assert_exception("Removed")`; следовательно, для всех трёх проверены `Exception`, not publishable, no event и reason. | **Mapped** |

## 4. Counts и открытые gaps

Одна case-строка = один Fact или один отдельный `InlineData`; Combined Rust evidence остаётся одним исходным case и не увеличивает counts.

| Единица | Mapped | Approved exclusion | Missing | Unreviewed | Всего |
|---|---:|---:|---:|---:|---:|
| Legacy source rows | **19** | **2** | **0** | **0** | **21** |
| Legacy test methods | **13** | **2** | **0** | **0** | **15** |
| Fact rows | 9 | 2 | 0 | 0 | 11 |
| Theory `InlineData` rows | 10 | 0 | 0 | 0 | 10 |

**Итог: 21/21 Covered = 19 Mapped + 2 Approved exclusions; Missing=Unreviewed=Unexecuted=0.** Оба contract modes фактически выполнены; exclusions не выдаются за Rust reference identity.

Открытые gaps, которые нельзя закрыть ссылкой на standalone 21/21:

1. **LD-01/LD-02 RESOLVED BY OWNER:** только два CLR `Assert.Same` исключены прямым ответом «Разрешить 2 exclusions». Все observable no-op assertions остаются обязательными и выполнены; это не буквальный Rust reference-identity port.
2. **LD-03 RESOLVED:** owner выбрал **Split 400 + legacy opt-in**. Реализация и domain/PG execution подтверждают оба режима; default поведение standalone не изменено.

Никакие legacy assertions не исключены молча; разрешены ровно два указанных CLR `Assert.Same`. Основной standalone/integration summary не изменяется и не используется для завышения legacy counts.

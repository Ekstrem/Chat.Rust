# Messages Domain — поимённый test-case parity .NET → Rust

## 1. Baseline, текущий scope и статусы

- .NET source: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`; просмотрены `src/Messages.Domain.Tests`, legacy `src/Chat.Domain.Tests`, `src/Messages.IntegrationTests`. Их рабочие копии не отличаются от указанного commit.
- Rust source base: `a7ab61688ee785a18fdf5e81e0552f082d9069ef` плюс authorized dual-contract changes в `messages-domain/src/implementation/aggregate.rs`, `implementation/mod.rs`, `messages-domain-services/src/aggregate_provider.rs` и test/dev-dependency files. `messages-api/src`, `messages-tests` production, другие services/docs этой задачей не изменялись; параллельные scan-secrets/migrations changes не входят в мой changeset.
- Просмотрены все заданные Rust targets: `crates/messages-domain/tests/*`, `crates/messages-domain-services/tests/*`, `crates/messages-api/tests/http_api.rs`, `crates/messages-tests/tests/*.rs`.
- Фактический .NET baseline [baseline-results.json](golden/baseline-results.json): **Messages.Domain.Tests 71/71 PASS**, **Chat.Domain.Tests 65/65 PASS**, **Messages.IntegrationTests 5/5 PostgreSQL PASS**, failed=skipped=0. Receipt также содержит out-of-scope Chat.ApiTests 47/47 и Chat.IntegrationTests 101/101; они не входят в matrix/counts.
- Переданный [rust-execution-baseline.json](golden/rust-execution-baseline.json) фиксирует прежние selected real-PG **12/12 PASS**. Это отдельный receipt, не замена поимённой матрицы.
- **Mapped** — фактический Rust test воспроизводит сценарий и все материальные исходные assertions; для текущих Mapped rows есть зелёный targeted run из раздела 7. Произвольные id/обычный текст могут отличаться; boundary, error channel и ожидаемый результат — нет.
- **Unreviewed** — связанный Rust evidence есть, но expectation/split-legacy contract расходится либо перенос неполон. **Missing** — сценария/oracle нет. Сейчас Missing=0.
- Method-level Mapped требует Mapped всех Theory rows. Смешанный/partial Theory был бы Unreviewed; поэтому method counts не выводятся из числа Rust tests или случайного совпадения case counts.
- `†` — test имеет `#[ignore]` для explicit `DTF_TEST_POSTGRES`; конкретный explicit green run указан ниже, ignored по умолчанию не выдаётся за PASS.
- .NET `null` для root Product/Role представлен в test adapter как `Option::None` с явным absent→empty mapping перед публичным Rust `&str` API. Lone UTF-16 surrogate не существует в safe Rust `&str`; его boundary vector — недопустимые UTF-8 bytes `ED A0 80` на real-PG HTTP, а не фиктивный domain string.
- Выбран владельцем **Split default + legacy opt-in**, без exclusions. `Aggregate::create_instance` использует split; `create_legacy_instance`/`create_instance_with_mode` и `AggregateProvider::with_contract_mode` задают legacy явно. Provider читает `CHAT_CONTRACT_MODE=split|legacy` один раз; unset=`split`, invalid (включая empty/non-exact value) fail closed через `RepositoryError::Failure` до repository read на обоих load paths.
- `ChatResult` — wrapper с `Deref<Target=AggregateResult>`: прежние `result()/reasons()/is_publishable()/try_event()/business_operation_data()/changed_value_objects()/event()` и observer/HTTP mapping сохранены. Split read missing/validation дополнительно возвращает typed `argument_exception()` без panic; legacy возвращает тот же domain `Exception` без typed channel. Rollback split=`Success` без warnings, legacy=`WithWarnings` с corrected `previous+1` reason.

Сокращения: `domain_lifecycle`, `message_validation`, `versioning`, `parity_contract`, `architecture`, `coverage_oracle` — файлы в `crates/messages-domain/tests/`; `serialization_compat` — `crates/messages-domain-services/tests/serialization_compat.rs`; `http_api` — `crates/messages-api/tests/http_api.rs`; остальные префиксы — файлы в `crates/messages-tests/tests/`.

## 2. Точные текущие counts

`Fact` = один case; `Theory` = один метод и один case на каждый `InlineData`. Legacy учитывается отдельно; combined total — source rows, не уникальные поведения и не число Rust tests.

| Suite | Methods Mapped | Methods Unreviewed | Methods Missing | Methods total | Cases Mapped | Cases Unreviewed | Cases Missing | Cases total |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Split `Messages.Domain.Tests` | **47** | **0** | **0** | **47** | **71** | **0** | **0** | **71** |
| Legacy `Chat.Domain.Tests` | **44** | **0** | **0** | **44** | **65** | **0** | **0** | **65** |
| `Messages.IntegrationTests` | **4** | **0** | **0** | **4** | **5** | **0** | **0** | **5** |
| **Combined source rows** | **95** | **0** | **0** | **95** | **141** | **0** | **0** | **141** |

Все четыре прежних конфликта закрыты фактически выполненным dual-contract mode: split и legacy проверяются независимыми named tests. Missing=Unreviewed=0 во всех трёх suites.

## 3. Split `Messages.Domain.Tests` → Rust

### 3.1 `AddresseeContractTests` — 6 methods / 9 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-ADR-01 | `AddresseeContractTests.Addressee_When_ShortForm_Should_UseSenderProduct` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | XDiary + `@DO`: Success, ровно один item, Product=XDiary, Role=`@DO`. | Mapped |
| S-ADR-02 | `AddresseeContractTests.Addressee_When_FullForm_Should_UseTargetProduct` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | `@LM@Chat`: один item Product=Chat/Role=`@LM`, sender Root.Product=XDiary. | Mapped |
| S-ADR-03 | `AddresseeContractTests.Addressee_When_Duplicates_Should_CollapseAndPreserveOrder` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | Два ordered items: `@DO@Chat`, затем `@TE@XDiary`; оба Role+Product asserted. | Mapped |
| S-ADR-04 | `AddresseeContractTests.Addressee_When_AllForProduct_Should_BeValid` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | `ALL@XDiary`: Success, один item Product=XDiary/Role=ALL. | Mapped |
| S-ADR-05 | `AddresseeContractTests.Addressee_When_AllAndConcreteSameProduct_Should_Reject` / Fact | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный `ALL + @DO` → `Exception`. | Mapped |
| S-ADR-06 | `AddresseeContractTests.Addressee_When_TokenInvalid_Should_Reject` / `to="@DO@@Chat"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-ADR-07 | same / `to="ALL@@Chat"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-ADR-08 | same / `to="@DO@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-ADR-09 | same / `to="ALL@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |

### 3.2 `AggregateCoverageTests` — 2 methods / 2 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-AGG-01 | `AggregateCoverageTests.Aggregate_WhenBusinessMethodAdded_ShouldHaveTest` | `coverage_oracle::business_methods_and_invariants_have_mapped_tests` | Извлекает все `ChatAggregate -> ChatResult` methods из production source и требует exact inventory + distinct named happy/rejection tests для каждого. | Mapped |
| S-AGG-02 | `AggregateCoverageTests.Aggregate_WhenInvariantAdded_ShouldHaveFailureTest` | `coverage_oracle::business_methods_and_invariants_have_mapped_tests` | Сканирует все `src/specifications/*.rs`, извлекает каждый `BusinessOperationSpecification` и требует exact named rejection test; новый файл/тип без обновления mapping ломает oracle. | Mapped |

### 3.3 `ArchitectureTests` — 2 methods / 2 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-ARC-01 | `ArchitectureTests.Domain_When_ReferencedAssembliesChecked_Should_NotReferenceInfrastructure` | `architecture::domain_dependencies_exclude_infrastructure` | Production `[dependencies]` не содержит web/DB/transport/service adapters и слоёв API/Application/Storage/DomainServices. | Mapped |
| S-ARC-02 | `ArchitectureTests.Domain_When_ReferencedAssembliesChecked_Should_OnlyReferenceSeedWorks` | `architecture::domain_dtf_dependencies_are_seedworks_only` | Единственная direct `dtf-*` production dependency — `dtf-seedworks`; `.workspace` syntax нормализован test parser. | Mapped |

### 3.4 `DomainModelFactoryTests` — 2 methods / 2 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-FAC-01 | `DomainModelFactoryTests.Aggregate_When_CreatedFromAnemicModel_Should_ExposeAllIdentityFields` | `parity_contract::aggregate_factory_exposes_identity_and_default_empty` | Заполненная model → aggregate: Id, Version=1234567890, CommandName, SubjectName; дополнительно CorrelationToken. | Mapped |
| S-FAC-02 | `DomainModelFactoryTests.DefaultAnemicModel_When_Created_Should_HaveEmptyValues` | `parity_contract::aggregate_factory_exposes_identity_and_default_empty` | Id сохранён; Version=0; CommandName/SubjectName/Root.Product пусты; nil token; `is_default`; empty VO map. | Mapped |

### 3.5 `MessageLifecycleTests` — 6 methods / 6 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-LIF-01 | `MessageLifecycleTests.AddAttachment_When_ExistingMessage_Should_AddAttachment` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | Advancing AddAttachment: `Success`, empty reasons и attachment id присутствует. | Mapped |
| S-LIF-02 | `MessageLifecycleTests.AddAttachment_When_Duplicate_Should_NotDuplicate` | `domain_lifecycle::attachment_and_receipt_lifecycle_is_stateful` | Повтор same id оставляет ровно `[first_id]`; Version=300 дополнительно. | Mapped |
| S-LIF-03 | `MessageLifecycleTests.AddAttachment_When_EmptyAggregate_Should_Reject` | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` | `Exception` + exact `message: сообщение не найдено`. | Mapped |
| S-LIF-04 | `MessageLifecycleTests.ReadMessage_When_ValidAddressee_Should_AddReceipt` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | `Success`, empty reasons, один receipt Role=`@DO`, Moment=500. | Mapped |
| S-LIF-05 | `MessageLifecycleTests.ReadMessage_When_SameAddressee_Should_ReplaceReceipt` | `domain_lifecycle::attachment_and_receipt_lifecycle_is_stateful` | Повтор normalized identity оставляет один receipt; Role=`@do`, Moment=600. | Mapped |
| S-LIF-06 | `MessageLifecycleTests.ReadMessage_When_EmptyAddressee_Should_Reject` | `parity_contract::split_read_validation_and_missing_message_have_typed_argument_exception` | Split default: whitespace read возвращает domain `Exception` для HTTP compatibility и typed `argument_exception()` с той же reason; `is_publishable=false`, `try_event` Err, panic отсутствует. | Mapped |

### 3.6 `MessageRootValidatorTests` — 2 methods / 6 cases

Все rows используют `parity_contract::send_message_rejects_missing_root_product_and_role`: `Exception`, reason содержит нужное поле, `try_event().is_err()`. `None` — явное .NET-null representation, см. раздел 1.

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-ROOT-01 | `MessageRootValidatorTests.MessageRootValidator_When_ProductMissing_ShouldRejectSendMessage` / `product=null` | `parity_contract::send_message_rejects_missing_root_product_and_role` | None→absent/empty; `Exception`, reason `product`, no event. | Mapped |
| S-ROOT-02 | same / `product=""` | `parity_contract::send_message_rejects_missing_root_product_and_role` | Empty Product; `Exception`, reason `product`, no event. | Mapped |
| S-ROOT-03 | same / `product=" \t\r\n"` | `parity_contract::send_message_rejects_missing_root_product_and_role` | Whitespace Product; `Exception`, reason `product`, no event. | Mapped |
| S-ROOT-04 | `MessageRootValidatorTests.MessageRootValidator_When_RoleMissing_ShouldRejectSendMessage` / `role=null` | `parity_contract::send_message_rejects_missing_root_product_and_role` | None→absent/empty; `Exception`, reason `role`, no event. | Mapped |
| S-ROOT-05 | same / `role=""` | `parity_contract::send_message_rejects_missing_root_product_and_role` | Empty Role; `Exception`, reason `role`, no event. | Mapped |
| S-ROOT-06 | same / `role=" \t\r\n"` | `parity_contract::send_message_rejects_missing_root_product_and_role` | Whitespace Role; `Exception`, reason `role`, no event. | Mapped |

### 3.7 `MonotonicVersionTests` — 3 methods / 3 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-VER-01 | `MonotonicVersionTests.VersionRollbackWarning_When_AddAttachmentVersionEqualsPrevious_Should_RaiseAndWarn` | `versioning::split_equal_or_older_versions_are_corrected_with_success` | Split default AddAttachment: `Success`, empty reasons, corrected Version=101. Отдельный legacy test ниже проверяет `WithWarnings`. | Mapped |
| S-VER-02 | `MonotonicVersionTests.ReadMessage_When_VersionGoesBackwards_Should_RaiseAndWarn` | `versioning::split_equal_or_older_versions_are_corrected_with_success` | Split default ReadMessage: `Success`, empty reasons, Version/Moment=102. Legacy branch исполняется отдельно. | Mapped |
| S-VER-03 | `MonotonicVersionTests.AddAttachment_When_VersionAdvances_Should_SucceedWithoutWarnings` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | Именно advancing AddAttachment: `Success` и empty reasons, attachment сохранён. | Mapped |

### 3.8 `SendMessageTests` — 10 methods / 17 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-SEND-01 | `SendMessageTests.SendMessage_When_ValidInput_Should_CreateMessage` / Fact | `message_validation::valid_send_creates_event_and_all_value_objects` | `Success`, non-nil event Id, CommandName=`SendMessage`; version/7 VO/state дополнительно. | Mapped |
| S-SEND-02 | `SendMessageTests.SendMessage_When_EmptyText_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | Empty/whitespace: `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-03 | `SendMessageTests.SendMessage_When_ValidAddressees_Should_Accept` / `to="@DO"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Success`. | Mapped |
| S-SEND-04 | same / `to="@DO + @BE"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Success`. | Mapped |
| S-SEND-05 | same / `to="ALL"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Success`. | Mapped |
| S-SEND-06 | `SendMessageTests.SendMessage_When_InvalidAddressee_Should_Reject` / `to="DO"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-SEND-07 | same / `to="@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-SEND-08 | same / `to=""` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | Точный input → `Exception`. | Mapped |
| S-SEND-09 | `SendMessageTests.SendMessage_When_BomPresent_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | BOM → `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-10 | `SendMessageTests.SendMessage_When_ReplacementCharacters_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | U+FFFD → `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-11 | `SendMessageTests.SendMessage_When_CommandVersionSet_Should_UseAsTimestamp` / Fact | `parity_contract::send_message_command_version_sets_root_and_model_version` | Точный version 1700000000123: `Root.Timestamp == version` и `model.version == version`. | Mapped |
| S-SEND-12 | `SendMessageTests.SendMessage_When_ControlCharacters_Should_Reject` / `text="текст\u0000"` | `parity_contract::send_message_rejects_remaining_control_characters` | Точный NUL: `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-13 | same / `text="текст\u0008"` | `parity_contract::send_message_rejects_remaining_control_characters` | Точный U+0008: `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-14 | same / `text="текст\u001F"` | `parity_contract::send_message_rejects_remaining_control_characters` | Точный U+001F: `Exception`, reason `text:`, no event. | Mapped |
| S-SEND-15 | `SendMessageTests.SendMessage_When_LoneSurrogate_Should_Reject` / Fact | `http_api::postgres_backend_serves_the_same_http_contract`† | Real-PG request с surrogate bytes `ED A0 80` в JSON text → HTTP 400; subsequent recent пуст, записи нет. Это boundary mapping отсутствующего в safe Rust `&str` representation. | Mapped |
| S-SEND-16 | `SendMessageTests.SendMessage_When_ValidUtf8_Should_Accept` / `text="Привет, мир"` | `parity_contract::send_message_accepts_exact_dotnet_unicode_vectors` | Точный input: `Success` и exact `model.text.value`. | Mapped |
| S-SEND-17 | same / `text="😀 emoji"` | `parity_contract::send_message_accepts_exact_dotnet_unicode_vectors` | Точный input: `Success` и exact `model.text.value`. | Mapped |

### 3.9 `SecretFreeInvariantTests` — 6 methods / 16 cases

S-SEC-01…10 выполняются `parity_contract::send_message_rejects_all_dotnet_secret_vectors`: каждый исходный vector передан без замены, результат `Exception`, reason `секрет`, no event. S-SEC-11…16 выполняются `parity_contract::send_message_accepts_all_dotnet_instructional_keywords`: каждый точный vector принят и `model.text.value` сохранён.

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Status |
|---|---|---|---|
| S-SEC-01 | `SecretFreeInvariantTests.SecretFree_When_GitHubTokenPresent_Should_Reject` / raw `ghp_abc123def456ghi789jkl012mno345pqr678stu` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-02 | same / `мой токен ghp_aaaaaaaaabbbbbbbbbbccccccccccddddeeeeff` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-03 | same / raw `github_pat_11AAAAAAAABBBBBBBBBBCCCCCCCCCC_DD` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-04 | `SecretFreeInvariantTests.SecretFree_When_SshPrivateKey_Should_Reject` / `-----BEGIN OPENSSH PRIVATE KEY-----` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-05 | same / `вот ключ: -----BEGIN RSA PRIVATE KEY-----` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-06 | same / `-----BEGIN EC PRIVATE KEY-----` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-07 | `SecretFreeInvariantTests.SecretFree_When_AwsAccessKey_Should_Reject` / raw `AKIA1234567890ABCDEF` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-08 | same / `ключ: AKIAZYXWVUTSRQPONMLK` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-09 | `SecretFreeInvariantTests.SecretFree_When_JwtToken_Should_Reject` / exact JWT `alg=HS256,typ=JWT` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-10 | same / exact JWT только `alg=HS256` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| S-SEC-11 | `SecretFreeInvariantTests.SecretFree_When_InstructionalKeywords_Should_Accept` / `используй token=abc123 для авторизации` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| S-SEC-12 | same / `пароль=notreal — это тестовый пример` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| S-SEC-13 | same / `password=example — не секрет` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| S-SEC-14 | same / `secret=test — учебный стенд` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| S-SEC-15 | same / `api_key=demo-key-for-testing` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| S-SEC-16 | `SecretFreeInvariantTests.SecretFree_When_RegularText_Should_Accept` / `обычное сообщение без секретов` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |

### 3.10 `ValidatorCoverageTests` — 8 methods / 8 cases

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-VAL-01 | `ValidatorCoverageTests.AddresseeValidator_When_InvalidAddressee_ShouldReject` | `parity_contract::invalid_addressee_returns_to_reason` | `no-at-sign`: `Exception`, reason содержит `to`, no event. | Mapped |
| S-VAL-02 | `ValidatorCoverageTests.ExistingMessageValidator_When_NewAggregate_ShouldReject_AddAttachment` | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` | Empty aggregate: `Exception` + exact missing-message reason. | Mapped |
| S-VAL-03 | `ValidatorCoverageTests.ExistingMessageValidator_When_NewAggregate_ShouldReject_ReadMessage` | `parity_contract::split_read_validation_and_missing_message_have_typed_argument_exception` | Split default missing-message read: domain `Exception` для HTTP shape + typed `argument_exception()` с exact missing-message reason, no event/panic. | Mapped |
| S-VAL-04 | `ValidatorCoverageTests.FailedOperationResult_When_AnyInvariantFails_ShouldCarryReason` | `parity_contract::invalid_addressee_returns_to_reason` | `bad`: `Exception`, reason содержит `to`, no event. | Mapped |
| S-VAL-05 | `ValidatorCoverageTests.MessageTextValidator_When_EmptyText_ShouldReject` | `message_validation::text_rules_match_dotnet_contract` | Whitespace: `Exception`, reason `text:`, no event. | Mapped |
| S-VAL-06 | `ValidatorCoverageTests.MessageTextValidator_When_BomPresent_ShouldReject` | `message_validation::text_rules_match_dotnet_contract` | BOM: `Exception`, reason `text:`, no event. | Mapped |
| S-VAL-07 | `ValidatorCoverageTests.NewMessageValidator_When_NewAggregate_ShouldAllow_SendMessage` | `message_validation::valid_send_creates_event_and_all_value_objects` | New aggregate SendMessage: `Success`. | Mapped |
| S-VAL-08 | `ValidatorCoverageTests.SecretFreeSpecification_When_GitHubToken_ShouldReject` | `message_validation::high_confidence_secrets_are_rejected_but_keyword_examples_are_allowed` | Raw `ghp_` token: `Exception`, reason `секрет`. | Mapped |

## 4. `Messages.IntegrationTests` → Rust — 4 methods / 5 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| I-API-01 | `MessageApiTests.Send_ThenRecentAndInbox_OnRealPostgres` / Fact | `http_api::postgres_backend_serves_the_same_http_contract`† | Real PG: send 200/success; recent From/byte-exact Text; inbox same message/byte-exact Text; decoy маршрутизация. | Mapped |
| I-UTF-01 | `Utf8ContractTests.Send_When_InvalidUtf8Bytes_Should_Return400` / Fact | `http_api::postgres_backend_serves_the_same_http_contract`† | Real-PG app: JSON text с `0xFF` → HTTP 400; последующий recent пуст, отказ до PostgreSQL write. | Mapped |
| I-UTF-02 | `Utf8ContractTests.Send_When_ValidUtf8_Should_RoundTripByteForByte` / `text="Привет, мир"` | `http_api::postgres_backend_serves_the_same_http_contract`† | Real-PG combined Cyrillic/emoji vector; recent/inbox/search `as_bytes() == text.as_bytes()`. | Mapped |
| I-UTF-03 | same / `text="😀 emoji и кириллица"` | `http_api::postgres_backend_serves_the_same_http_contract`† | Тот же real-PG Unicode byte-exact round-trip; emoji/Cyrillic сохранены. | Mapped |
| I-UTF-04 | `Utf8ContractTests.Database_Should_Be_Utf8Encoded` / Fact | `http_api::postgres_backend_serves_the_same_http_contract`† | `SHOW server_encoding`, exact `UTF8`. | Mapped |

## 5. Legacy `Chat.Domain.Tests` → Rust — все 44 methods / 65 cases Mapped

### 5.1 Normalized identity и различия

Normalization только для identity: `Chat.Domain`→`Messages.Domain`, `IChat`/`IChatAggregate`→`IMessages`/`IMessagesAggregate`, `IChatAnemicModel`→`IMessagesAnemicModel`, CRLF→LF; Product string `Chat` и assertions не менялись.

- **40 methods / 61 cases normalized-identical** split. Полностью identical после rename: Addressee, AggregateCoverage, Architecture, DomainModelFactory, MessageRootValidator, SecretFree; helper MessageFixture не test. Частично: 5/6 lifecycle, 1/3 version, 7/8 validator, 7 legacy send methods.
- **4 legacy Fact отличаются**: L-LIF-06, L-VER-01/02, L-VAL-03. Именно они Mapped текущему Rust behavior, тогда как split counterparts остаются Unreviewed.
- **3 split-only methods / 6 cases** (control characters, lone surrogate, valid UTF-8) не входят в legacy counts.
- Ниже повторён фактический Rust name для каждого legacy row. `S-…` ссылается на полный split evidence выше; все legacy rows входят в зелёные targeted runs.

### 5.2 Legacy `AddresseeContractTests` — 6 methods / 9 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-ADR-01 | `AddresseeContractTests.Addressee_When_ShortForm_Should_UseSenderProduct` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | S-ADR-01 | Mapped |
| L-ADR-02 | `AddresseeContractTests.Addressee_When_FullForm_Should_UseTargetProduct` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | S-ADR-02 | Mapped |
| L-ADR-03 | `AddresseeContractTests.Addressee_When_Duplicates_Should_CollapseAndPreserveOrder` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | S-ADR-03 | Mapped |
| L-ADR-04 | `AddresseeContractTests.Addressee_When_AllForProduct_Should_BeValid` / Fact | `parity_contract::addressee_contract_preserves_product_role_order_and_broadcast` | S-ADR-04 | Mapped |
| L-ADR-05 | `AddresseeContractTests.Addressee_When_AllAndConcreteSameProduct_Should_Reject` / Fact | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-ADR-05 | Mapped |
| L-ADR-06 | `AddresseeContractTests.Addressee_When_TokenInvalid_Should_Reject` / `to="@DO@@Chat"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-ADR-06 | Mapped |
| L-ADR-07 | same / `to="ALL@@Chat"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-ADR-07 | Mapped |
| L-ADR-08 | same / `to="@DO@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-ADR-08 | Mapped |
| L-ADR-09 | same / `to="ALL@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-ADR-09 | Mapped |

### 5.3 Legacy meta/architecture/factory — 6 methods / 6 cases

| ID | .NET Type.Method | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-AGG-01 | `AggregateCoverageTests.Aggregate_WhenBusinessMethodAdded_ShouldHaveTest` | `coverage_oracle::business_methods_and_invariants_have_mapped_tests` | S-AGG-01 | Mapped |
| L-AGG-02 | `AggregateCoverageTests.Aggregate_WhenInvariantAdded_ShouldHaveFailureTest` | `coverage_oracle::business_methods_and_invariants_have_mapped_tests` | S-AGG-02 | Mapped |
| L-ARC-01 | `ArchitectureTests.Domain_When_ReferencedAssembliesChecked_Should_NotReferenceInfrastructure` | `architecture::domain_dependencies_exclude_infrastructure` | S-ARC-01 | Mapped |
| L-ARC-02 | `ArchitectureTests.Domain_When_ReferencedAssembliesChecked_Should_OnlyReferenceSeedWorks` | `architecture::domain_dtf_dependencies_are_seedworks_only` | S-ARC-02 | Mapped |
| L-FAC-01 | `DomainModelFactoryTests.Aggregate_When_CreatedFromAnemicModel_Should_ExposeAllIdentityFields` | `parity_contract::aggregate_factory_exposes_identity_and_default_empty` | S-FAC-01 | Mapped |
| L-FAC-02 | `DomainModelFactoryTests.DefaultAnemicModel_When_Created_Should_HaveEmptyValues` | `parity_contract::aggregate_factory_exposes_identity_and_default_empty` | S-FAC-02 | Mapped |

### 5.4 Legacy `MessageLifecycleTests` — 6 methods / 6 cases

| ID | .NET Type.Method | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-LIF-01 | `MessageLifecycleTests.AddAttachment_When_ExistingMessage_Should_AddAttachment` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | S-LIF-01 | Mapped |
| L-LIF-02 | `MessageLifecycleTests.AddAttachment_When_Duplicate_Should_NotDuplicate` | `domain_lifecycle::attachment_and_receipt_lifecycle_is_stateful` | S-LIF-02 | Mapped |
| L-LIF-03 | `MessageLifecycleTests.AddAttachment_When_EmptyAggregate_Should_Reject` | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` | S-LIF-03 | Mapped |
| L-LIF-04 | `MessageLifecycleTests.ReadMessage_When_ValidAddressee_Should_AddReceipt` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | S-LIF-04 | Mapped |
| L-LIF-05 | `MessageLifecycleTests.ReadMessage_When_SameAddressee_Should_ReplaceReceipt` | `domain_lifecycle::attachment_and_receipt_lifecycle_is_stateful` | S-LIF-05 | Mapped |
| L-LIF-06 | `MessageLifecycleTests.ReadMessage_When_EmptyAddressee_Should_Reject` | `domain_lifecycle::read_requires_one_concrete_addressee_but_not_membership_in_to` | **Отличие от split:** legacy ожидает domain `Exception`; Rust whitespace loop проверяет именно его. | Mapped |

### 5.5 Legacy `MessageRootValidatorTests` — 2 methods / 6 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-ROOT-01 | `MessageRootValidatorTests.MessageRootValidator_When_ProductMissing_ShouldRejectSendMessage` / `product=null` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-01 | Mapped |
| L-ROOT-02 | same / `product=""` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-02 | Mapped |
| L-ROOT-03 | same / `product=" \t\r\n"` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-03 | Mapped |
| L-ROOT-04 | `MessageRootValidatorTests.MessageRootValidator_When_RoleMissing_ShouldRejectSendMessage` / `role=null` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-04 | Mapped |
| L-ROOT-05 | same / `role=""` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-05 | Mapped |
| L-ROOT-06 | same / `role=" \t\r\n"` | `parity_contract::send_message_rejects_missing_root_product_and_role` | S-ROOT-06 | Mapped |

### 5.6 Legacy `MonotonicVersionTests` — 3 methods / 3 cases

| ID | .NET Type.Method | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-VER-01 | `MonotonicVersionTests.VersionRollbackWarning_When_AddAttachmentVersionEqualsPrevious_Should_RaiseAndWarn` | `versioning::equal_or_older_versions_are_corrected_with_warning` | **Отличие от split:** legacy `WithWarnings`, corrected Version=2001, reason `previous+1`; Rust проверяет то же поведение с Version=101. | Mapped |
| L-VER-02 | `MonotonicVersionTests.ReadMessage_When_VersionGoesBackwards_Should_RaiseAndWarn` | `versioning::equal_or_older_versions_are_corrected_with_warning` | **Отличие от split:** legacy `WithWarnings`, Version/Moment=2001; Rust `WithWarnings`, Version/Moment=102. | Mapped |
| L-VER-03 | `MonotonicVersionTests.AddAttachment_When_VersionAdvances_Should_SucceedWithoutWarnings` | `parity_contract::attachment_and_read_success_include_result_role_and_no_warnings` | S-VER-03 | Mapped |

### 5.7 Legacy `SendMessageTests` — 7 methods / 11 cases

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-SEND-01 | `SendMessageTests.SendMessage_When_ValidInput_Should_CreateMessage` / Fact | `message_validation::valid_send_creates_event_and_all_value_objects` | S-SEND-01 | Mapped |
| L-SEND-02 | `SendMessageTests.SendMessage_When_EmptyText_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | S-SEND-02 | Mapped |
| L-SEND-03 | `SendMessageTests.SendMessage_When_ValidAddressees_Should_Accept` / `to="@DO"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-03 | Mapped |
| L-SEND-04 | same / `to="@DO + @BE"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-04 | Mapped |
| L-SEND-05 | same / `to="ALL"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-05 | Mapped |
| L-SEND-06 | `SendMessageTests.SendMessage_When_InvalidAddressee_Should_Reject` / `to="DO"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-06 | Mapped |
| L-SEND-07 | same / `to="@"` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-07 | Mapped |
| L-SEND-08 | same / `to=""` | `message_validation::addressee_grammar_dedup_and_broadcast_match_contract` | S-SEND-08 | Mapped |
| L-SEND-09 | `SendMessageTests.SendMessage_When_BomPresent_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | S-SEND-09 | Mapped |
| L-SEND-10 | `SendMessageTests.SendMessage_When_ReplacementCharacters_Should_Reject` / Fact | `message_validation::text_rules_match_dotnet_contract` | S-SEND-10 | Mapped |
| L-SEND-11 | `SendMessageTests.SendMessage_When_CommandVersionSet_Should_UseAsTimestamp` / Fact | `parity_contract::send_message_command_version_sets_root_and_model_version` | S-SEND-11 | Mapped |

### 5.8 Legacy `SecretFreeInvariantTests` — 6 methods / 16 cases

Все 16 rows normalized-identical S-SEC-01…16 и выполняются теми же двумя exact-vector Rust tests.

| ID | .NET Type.Method / Theory row | Actual Rust test::name | Status |
|---|---|---|---|
| L-SEC-01 | `SecretFreeInvariantTests.SecretFree_When_GitHubTokenPresent_Should_Reject` / raw `ghp_abc123def456ghi789jkl012mno345pqr678stu` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-02 | same / `мой токен ghp_aaaaaaaaabbbbbbbbbbccccccccccddddeeeeff` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-03 | same / raw `github_pat_11AAAAAAAABBBBBBBBBBCCCCCCCCCC_DD` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-04 | `SecretFreeInvariantTests.SecretFree_When_SshPrivateKey_Should_Reject` / OPENSSH key | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-05 | same / `вот ключ: -----BEGIN RSA PRIVATE KEY-----` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-06 | same / EC private key | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-07 | `SecretFreeInvariantTests.SecretFree_When_AwsAccessKey_Should_Reject` / raw `AKIA1234567890ABCDEF` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-08 | same / `ключ: AKIAZYXWVUTSRQPONMLK` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-09 | `SecretFreeInvariantTests.SecretFree_When_JwtToken_Should_Reject` / exact JWT `alg=HS256,typ=JWT` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-10 | same / exact JWT только `alg=HS256` | `parity_contract::send_message_rejects_all_dotnet_secret_vectors` | Mapped |
| L-SEC-11 | `SecretFreeInvariantTests.SecretFree_When_InstructionalKeywords_Should_Accept` / `используй token=abc123 для авторизации` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| L-SEC-12 | same / `пароль=notreal — это тестовый пример` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| L-SEC-13 | same / `password=example — не секрет` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| L-SEC-14 | same / `secret=test — учебный стенд` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| L-SEC-15 | same / `api_key=demo-key-for-testing` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |
| L-SEC-16 | `SecretFreeInvariantTests.SecretFree_When_RegularText_Should_Accept` / `обычное сообщение без секретов` | `parity_contract::send_message_accepts_all_dotnet_instructional_keywords` | Mapped |

### 5.9 Legacy `ValidatorCoverageTests` — 8 methods / 8 cases

| ID | .NET Type.Method | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-VAL-01 | `ValidatorCoverageTests.AddresseeValidator_When_InvalidAddressee_ShouldReject` | `parity_contract::invalid_addressee_returns_to_reason` | S-VAL-01 | Mapped |
| L-VAL-02 | `ValidatorCoverageTests.ExistingMessageValidator_When_NewAggregate_ShouldReject_AddAttachment` | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` | S-VAL-02 | Mapped |
| L-VAL-03 | `ValidatorCoverageTests.ExistingMessageValidator_When_NewAggregate_ShouldReject_ReadMessage` | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` | **Отличие от split:** legacy ожидает domain `Exception`; Rust проверяет `Exception` + exact missing-message reason. | Mapped |
| L-VAL-04 | `ValidatorCoverageTests.FailedOperationResult_When_AnyInvariantFails_ShouldCarryReason` | `parity_contract::invalid_addressee_returns_to_reason` | S-VAL-04 | Mapped |
| L-VAL-05 | `ValidatorCoverageTests.MessageTextValidator_When_EmptyText_ShouldReject` | `message_validation::text_rules_match_dotnet_contract` | S-VAL-05 | Mapped |
| L-VAL-06 | `ValidatorCoverageTests.MessageTextValidator_When_BomPresent_ShouldReject` | `message_validation::text_rules_match_dotnet_contract` | S-VAL-06 | Mapped |
| L-VAL-07 | `ValidatorCoverageTests.NewMessageValidator_When_NewAggregate_ShouldAllow_SendMessage` | `message_validation::valid_send_creates_event_and_all_value_objects` | S-VAL-07 | Mapped |
| L-VAL-08 | `ValidatorCoverageTests.SecretFreeSpecification_When_GitHubToken_ShouldReject` | `message_validation::high_confidence_secrets_are_rejected_but_keyword_examples_are_allowed` | S-VAL-08 | Mapped |

## 6. Полный просмотренный Rust inventory

| File | Actual tests |
|---|---|
| `messages-domain/tests/domain_lifecycle.rs` | `attachment_and_receipt_lifecycle_is_stateful`; `operations_on_missing_message_and_invalid_ids_fail`; `read_requires_one_concrete_addressee_but_not_membership_in_to` |
| `messages-domain/tests/message_validation.rs` | `valid_send_creates_event_and_all_value_objects`; `text_rules_match_dotnet_contract`; `addressee_grammar_dedup_and_broadcast_match_contract`; `high_confidence_secrets_are_rejected_but_keyword_examples_are_allowed`; `cannot_send_over_an_existing_message` |
| `messages-domain/tests/versioning.rs` | `equal_or_older_versions_are_corrected_with_warning` (explicit legacy); `split_equal_or_older_versions_are_corrected_with_success` (default split); `automatic_version_uses_unix_milliseconds` |
| `messages-domain/tests/parity_contract.rs` | `addressee_contract_preserves_product_role_order_and_broadcast`; `aggregate_factory_exposes_identity_and_default_empty`; `send_message_rejects_missing_root_product_and_role`; `attachment_and_read_success_include_result_role_and_no_warnings`; `split_read_validation_and_missing_message_have_typed_argument_exception`; `send_message_command_version_sets_root_and_model_version`; `send_message_rejects_remaining_control_characters`; `send_message_rejects_all_dotnet_secret_vectors`; `send_message_accepts_all_dotnet_instructional_keywords`; `invalid_addressee_returns_to_reason`; `send_message_accepts_exact_dotnet_unicode_vectors` |
| `messages-domain/tests/architecture.rs` | `domain_dependencies_exclude_infrastructure`; `domain_dtf_dependencies_are_seedworks_only` |
| `messages-domain/tests/coverage_oracle.rs` | `business_methods_and_invariants_have_mapped_tests` |
| `messages-domain-services/tests/serialization_compat.rs` | `reads_all_dotnet_chat_value_object_envelopes`; `unknown_aliases_are_rejected`; `raw_dotnet_dictionary_uses_explicit_key_registry` |
| `messages-domain-services/tests/aggregate_provider_mode.rs` | `provider_environment_selects_modes_and_fails_closed` — unset/split/legacy и invalid fail-closed для обоих load paths без repository read |
| `messages-api/tests/http_api.rs` | `send_inbox_and_read_cursor_use_the_camel_case_http_contract`; `attachment_read_and_feed_routes_wait_for_the_single_projection`; `malformed_and_missing_inputs_return_400`; `missing_message_commands_return_404_with_operation_result`; `required_header_identity_enforces_self_checks`; `send_rejects_malformed_utf8_and_disallowed_control_characters`; `postgres_backend_serves_the_same_http_contract`† |
| `messages-tests/tests/dotnet_event_store_compat.rs` | `dotnet_event_store_row_rehydrates_and_projects_in_rust`† |
| `messages-tests/tests/dotnet_kafka_compat.rs` | `actual_dotnet_kafka_envelope_restores_chat_domain_types` |
| `messages-tests/tests/full_lifecycle.rs` | `command_event_projection_query_and_rebuild_are_consistent`; `correlation_token_makes_send_idempotent`; `concurrent_retries_acknowledge_one_persisted_and_projected_message`; `invalid_command_and_missing_message_have_uniform_results` |
| `messages-tests/tests/inbox_cursor.rs` | `in_memory_inbox_cursor_does_not_regress_after_a_delayed_write`; `postgres_inbox_cursor_does_not_regress_after_a_delayed_write`† |
| `messages-tests/tests/postgres_lifecycle.rs` | `postgres_full_lifecycle_idempotency_and_rebuild`† |
| `messages-tests/tests/projection_order.rs` | `in_memory_out_of_order_projection_matches_clean_rebuild`; `postgres_out_of_order_projection_matches_clean_rebuild`† |
| `messages-tests/tests/migrations.rs` | `addressee_and_inbox_backfills_convert_existing_legacy_rows`†; `last_read_migration_preserves_chat_and_clones_global_cursor`†; `legacy_null_product_is_empty_unfiltered_and_hidden_from_chat`† — параллельный suite, не используется для parity/execution claims ниже |

Inventory: **49 Rust test definitions**, из них 8 marked `#[ignore]`. Это не execution count и не замена per-.NET-case matrix.

## 7. Фактические проверки после implementation

Команды выполнялись с bundled GNU stable, `.tools/lm-cargo` offline cache и MinGW; `TEMP/TMP` направлены в доступный worktree temp.

| Check | Фактический результат |
|---|---|
| `cargo test -p messages-domain --locked --offline` | **25 passed, 0 failed, 0 ignored**: split+legacy rollback/read modes и все прежние domain tests |
| `cargo test -p messages-domain-services --locked --offline` | **4 passed, 0 failed**: 3 serialization + provider env/fail-closed |
| `cargo test -p messages-application --locked --offline -j 1` | **1 passed, 0 failed** |
| `cargo test -p messages-api --test http_api --locked --offline -j 1` | **6 passed, 0 failed, 1 ignored**; missing/read HTTP shape не изменился |
| `cargo test -p messages-tests --locked --offline -j 1` | **7 active passed, 0 failed, 4 ignored** на существующих targets; новые parallel migration tests не заявляются как выполненные |
| `cargo test -p messages-api --test http_api --locked --offline -j 1 -- --ignored --test-threads=1` на новой disposable БД | **1 passed, 0 failed, 0 ignored** после dual-contract changes; БД удалена в `finally` |
| `rustfmt --check` для всех изменённых этой задачей `.rs` files | **PASS** |
| `cargo clippy -p messages-domain -p messages-domain-services -p messages-application -p messages-api -p messages-tests --all-targets --locked --offline -j 1 -- -D warnings` | **PASS на момент run до следующей параллельной правки storage** |
| Финальный `cargo clippy -p messages-domain -p messages-domain-services --all-targets --locked --offline -j 1 -- -D warnings` | **PASS** |

Offline lockfile обновлён только для dev-only provider-test dependencies `async-trait` и `dtf-eventbus-inmemory`; последующие runs используют `--locked --offline`. Первый многопакетный regression уперся в Windows memory/stack limits и был успешно повторён последовательно с `-j 1`/`RUST_MIN_STACK`. Workspace-wide `cargo fmt --all -- --check` отдельно показывает formatting diff в параллельном `messages-tests/tests/migrations.rs` вне этого changeset; scoped fmt всех моих файлов PASS, чужой файл не редактировался. После успешного affected-clippy в параллельном `messages-storage/src/integration_log.rs` появился unclosed delimiter; финальный повтор полного affected-clippy поэтому заблокирован внешней syntax error, о чём уведомлён lead. Финальный domain+domain-services clippy после последнего моего edit повторён и PASS.

## 8. Разрешение прежних четырёх contract gaps

| Cases | Split default — фактический test | Legacy opt-in — фактический test |
|---|---|---|
| S/L-LIF-06, S/L-VAL-03 | `parity_contract::split_read_validation_and_missing_message_have_typed_argument_exception`: typed `argument_exception()` + неизменный DomainResult/Exception/HTTP shape, без panic | `domain_lifecycle::operations_on_missing_message_and_invalid_ids_fail` и `read_requires_one_concrete_addressee_but_not_membership_in_to`: explicit `create_legacy_instance`, domain `Exception`, typed channel отсутствует |
| S/L-VER-01, S/L-VER-02 | `versioning::split_equal_or_older_versions_are_corrected_with_success`: corrected versions, `Success`, empty reasons | `versioning::equal_or_older_versions_are_corrected_with_warning`: explicit `create_legacy_instance`, `WithWarnings`, corrected Version/Moment и `previous+1` |

`AggregateProvider::new` применяет env mode к production composition без изменения `messages-api/src`; `with_contract_mode` даёт явный provider override. Invalid mode не возвращает aggregate и не выполняет repository read. Exclusions не используются; residual gaps в исходном scoped inventory не осталось.

## 9. Итог

- Split: **47/47 methods, 71/71 cases Mapped**; Unreviewed=Missing=0.
- Legacy: **44/44 methods, 65/65 cases Mapped**; Unreviewed=Missing=0.
- Integration: **4/4 methods, 5/5 cases Mapped**; Unreviewed=Missing=0.
- Combined: **95/95 methods, 141/141 cases Mapped**; Unreviewed=Missing=0.
- .NET baseline **141/141 scoped cases PASS** и фактические targeted Rust runs из раздела 7 не смешиваются: каждый указан отдельно.
- Scoped split+legacy+integration source/assertion parity закрыт: оба режима фактически выполнены, Missing=Unreviewed=0. Полный workspace execution/quality gates этим не заявляются; parallel migration/scan suites и workspace-wide formatting остаются отдельными задачами их владельцев.

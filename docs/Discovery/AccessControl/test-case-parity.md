# AccessControl — test-case parity

## Scope, evidence and status rules

- .NET source: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`; reviewed `AccessControl.Domain.Tests` (`AccessCommandTests`, `DelegationTests`, `ManagerTests`), legacy `Chat.AccessControl.Domain.Tests`, and `AccessControl.ApiTests.ServiceTokenRightsTests`.
- Rust source: worktree at `a1f90a9df73eed500d594a21727bf1538b505faf` plus the concurrently supplied, currently uncommitted parity updates in `domain.rs` and `http_api.rs`. Reviewed `domain.rs`, `serialization.rs`, application `verdict.rs`, `http_api.rs`, `grpc_api.rs`, `postgres_persistence.rs`, and `golden_compat.rs`.
- This is a source/assertion crosswalk, not a test-run claim by this audit. No tests were run for this document.
- Recorded .NET evidence: `golden/test-parity-baseline.json` — split Domain 40/40 PASS, legacy Domain 40/40 PASS, API Fact direct runner 1/1 PASS. The older `golden/baseline-results.json` records only the split Domain suite and explains the direct API runner/VSTest distinction.
- New verified Rust execution evidence reported by lead on 2026-12-27: Domain **36/36 tests PASS**; real PostgreSQL **2 HTTP + 1 gRPC + 3 storage = 6/6 PASS**, including the service Rights Fact; **full AccessControl gates PASS**. These are reported actual runs, not tests rerun by this audit.
- `Mapped`: a reviewed Rust test executes the same scenario and asserts the material outcome. Weaker/different individual assertions are stated explicitly rather than hidden.
- `Missing`: no reviewed Rust test executes the required scenario; related but different behavior is not promoted to parity.
- `Unreviewed`: no inspected evidence or unresolved source identity. After the split/legacy baseline receipt and source comparison, there are no such rows.
- `Unexecuted`: a mapped row without corresponding execution evidence. After the Domain 36/36 and PG 6/6 runs, there are no such rows.

Rust names below use the integration-test file as prefix: `domain::fn` = `access-control-domain/tests/domain.rs::fn`, `verdict::fn` = `access-control-application/tests/verdict.rs::fn`, and likewise for `http_api`, `grpc_api`, `postgres_persistence`, `golden_compat`, and `serialization`.

## Counts (not themselves proof of parity)

A Fact is one case; a Theory is one method and one case per `InlineData` row. Legacy is counted separately, not collapsed into split.

| Suite | Methods Mapped | Methods Missing | Methods Unreviewed | Methods Unexecuted | Cases Mapped | Cases Missing | Cases Unreviewed | Cases Unexecuted |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Split AccessCommandTests | 11 | 0 | 0 | 0 | 17 | 0 | 0 | 0 |
| Split DelegationTests | 9 | 0 | 0 | 0 | 11 | 0 | 0 | 0 |
| Split ManagerTests | 12 | 0 | 0 | 0 | 12 | 0 | 0 | 0 |
| Split ServiceTokenRightsTests | 1 | 0 | 0 | 0 | 1 | 0 | 0 | 0 |
| **Split total** | **33** | **0** | **0** | **0** | **41** | **0** | **0** | **0** |
| Legacy AccessCommandTests | 11 | 0 | 0 | 0 | 17 | 0 | 0 | 0 |
| Legacy DelegationTests | 9 | 0 | 0 | 0 | 11 | 0 | 0 | 0 |
| Legacy ManagerTests | 12 | 0 | 0 | 0 | 12 | 0 | 0 | 0 |
| **Legacy total** | **32** | **0** | **0** | **0** | **40** | **0** | **0** | **0** |
| **Combined total** | **65** | **0** | **0** | **0** | **81** | **0** | **0** | **0** |

All **65/65 methods and 81/81 cases are Mapped and executed**: Missing = Unreviewed = Unexecuted = **0**. The Rust total of 36 domain tests is execution evidence, not a substitute for this per-.NET-case matrix.

## Split .NET → Rust matrix

Namespace in the next three tables: `AccessControl.Domain.Tests`.

### AccessCommandTests

| ID | .NET Type.Method | Theory data | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|---|
| S-AC-01 | `AccessCommandTests.GrantWriteAccess_WhenLmGrants_ShouldCreateStateAndDtfEvent` | — | `domain::grant_write_with_lm_creates_state_event_and_default_managers` | `domain.rs:79–123`: Success; root/product/role; exactly one write target (`len==1` at line 90), target/timestamps, `revoked_at=None`; one active target; `[@EX,@LM]`; event subject and Root/WriteAccess keys. | Mapped |
| S-AC-02 | `AccessCommandTests.GrantWriteAccess_WhenActorIsNotManager_ShouldRejectAc1` | — | `domain::grant_write_with_non_manager_returns_unpublishable_exception` | `domain.rs:126–140`: Exception + AC1 reason; unpublished/no event; original state unchanged. | Mapped |
| S-AC-03 | `AccessCommandTests.GrantWriteAccess_WhenActiveTargetRepeated_ShouldNoOpWithoutDuplicateOrChangedVo` | — | `domain::grant_write_with_active_duplicate_preserves_expiry_and_throttle` | `domain.rs:143–170`: Success; exactly one target (`len==1` at line 165); original grant/expiry/throttle; empty changed-VO map. Case-insensitive target is additional evidence. | Mapped |
| S-AC-04 | `AccessCommandTests.GrantWriteAccess_WhenPreviousGrantExpired_ShouldReplaceInsteadOfNoOp` | — | `domain::grant_write_with_expired_target_replaces_instead_of_noop` | `domain.rs:173–199`: Success; exactly one target; replacement timestamps; WriteAccess changed. | Mapped |
| S-AC-05 | `AccessCommandTests.RevokeWriteAccess_WhenTargetExists_ShouldRevokeImmediatelyWithCommandActor` | — | `domain::revoke_write_with_existing_target_sets_revocation_and_event` | `domain.rs:202–221`: Success; exactly one target (`len==1` at line 213); `revoked_at=2000`, original expiry; no active target; command actor and WriteAccess event key. | Mapped |
| S-AC-06 | `AccessCommandTests.GrantReadAccess_WhenRevokedTargetGrantedAgain_ShouldReplaceWithoutDuplicate` | — | `domain::grant_read_with_revoked_target_replaces_without_duplicate` | `domain.rs:224–258`: Success; exactly one read target; new timestamps; `revoked_at=None`; one active target. | Mapped |
| S-AC-07 | `AccessCommandTests.RevokeReadAccess_WhenTargetMissing_ShouldSucceedAsNoOp` | — | `domain::revoke_read_with_missing_target_succeeds_as_noop` | `domain.rs:280–303`: Success; complete read VO equality before/after; empty changed-VO map; event remains available. | Mapped |
| S-AC-08 | `AccessCommandTests.GrantAccess_WhenExpiryMissingOrNotAfterGrantedAt_ShouldRejectAc3` | `write=true, expiresAt=0` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | `domain.rs:321–342`: write loop input 0; Exception + AC3; helper also asserts unpublished/no event. | Mapped |
| S-AC-09 | same | `write=true, expiresAt=999` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | Same loop, write input 999; Exception + AC3. | Mapped |
| S-AC-10 | same | `write=true, expiresAt=1000` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | Same loop, write input 1000; Exception + AC3. | Mapped |
| S-AC-11 | same | `write=false, expiresAt=0` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | Same loop, read input 0; Exception + AC3. | Mapped |
| S-AC-12 | same | `write=false, expiresAt=999` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | Same loop, read input 999; Exception + AC3. | Mapped |
| S-AC-13 | same | `write=false, expiresAt=1000` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | Same loop, read input 1000; Exception + AC3. | Mapped |
| S-AC-14 | `AccessCommandTests.AgentAccessPolicy_WhenGrantExpiryReached_ShouldExcludeWithoutMutation` | `write=true` | `domain::access_policy_at_expiry_excludes_without_mutation` | `domain.rs:345–384`: write branch active at 1999, empty at 2000, `revoked_at=None`. | Mapped |
| S-AC-15 | same | `write=false` | `domain::access_policy_at_expiry_excludes_without_mutation` | Same test, read branch active at 1999, empty at 2000, `revoked_at=None`. | Mapped |
| S-AC-16 | `AccessCommandTests.GrantWriteAccess_WhenThrottleSetByNonLm_ShouldReject` | — | `domain::grant_write_with_throttle_checks_actor_and_shape` | `domain.rs:387–418`: owner throttle rejected with `throttle`; LM success and invalid-shape rejection are additional evidence. | Mapped |
| S-AC-17 | `AccessCommandTests.AgentAccessPolicy_WhenLmAddressesLm_ShouldAllowMetaChannelWithoutData` | — | `domain::lm_meta_channel_matches_only_lm_agent_target` | `domain.rs:916–919`: LM→LM true; LM→non-LM target false. | Mapped |

### DelegationTests

| ID | .NET Type.Method | Theory data | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|---|
| S-D-01 | `DelegationTests.DelegateTopic_WhenExpiryMissingOrNotFuture_ShouldRejectAc3` | `expiresAt=0` | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | `domain.rs:589–603`: expiry loop input 0; Exception + AC3 and no event. | Mapped |
| S-D-02 | same | `expiresAt=1000` | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | Same loop, input 1000; Exception + AC3 and no event. | Mapped |
| S-D-03 | `DelegationTests.DelegateTopic_WhenValid_ShouldStoreActorAsDelegatorAndRootAsDelegate` | — | `domain::delegate_topic_with_valid_input_stores_delegator_and_delegate` | `domain.rs:571–586`: Success; exactly one delegation (`len==1` at line 576); delegator/expiry; XDiary/@DO root; actor and Delegations event key. | Mapped |
| S-D-04 | `DelegationTests.DelegateTopic_WhenDelegateEqualsDelegator_ShouldReject` | — | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | `domain.rs:594–603`: self-delegation Exception, reason `delegate != delegator`, no event (stronger than source). | Mapped |
| S-D-05 | `DelegationTests.DelegateTopic_WhenActiveKeyRepeated_ShouldNoOpWithoutDuplicateOrChangedVo` | — | `domain::delegate_topic_with_active_or_expired_duplicate_follows_noop_rules` | `domain.rs:626–651`: active duplicate succeeds; exactly one delegation; old expiry preserved; changed-VO map empty. Expired replacement is additional evidence. | Mapped |
| S-D-06 | `DelegationTests.RevokeDelegation_WhenDelegatorRevokes_ShouldSetRevokedAtAndRevokedBy` | — | `domain::revoke_delegation_with_delegator_sets_actor_and_version` | `domain.rs:654–671`: Success; exactly one delegation (`len==1` at line 666); revoked timestamp/actor; no active delegation. | Mapped |
| S-D-07 | `DelegationTests.RevokeDelegation_WhenActorUnauthorized_ShouldRejectAc4` | — | `domain::revoke_delegation_with_unauthorized_actor_rejects_ac4` | `domain.rs:693–708`: Exception + AC4/no event; original count is exactly one (`len==1` at line 705), and revoked fields remain None. | Mapped |
| S-D-08 | `DelegationTests.RevokeDelegation_WhenOwnerOrLmRevokes_ShouldSucceed` | `actor=@EX@Chat` | `domain::revoke_delegation_with_owner_or_lm_succeeds` | `domain.rs:674–690`: owner loop iteration; Success and `revoked_by=actor`. | Mapped |
| S-D-09 | same | `actor=@LM@Chat` | `domain::revoke_delegation_with_owner_or_lm_succeeds` | Same test, LM loop iteration; Success and `revoked_by=actor`. | Mapped |
| S-D-10 | `DelegationTests.RevokeDelegation_WhenTopicKindsDiffer_ShouldRevokeOnlyRequestedKind` | — | `domain::revoke_delegation_with_topic_kind_selects_only_requested_record` | `domain.rs:741–778`: Success; exactly two records; Question remains None; Card revoked at 3000. | Mapped |
| S-D-11 | `DelegationTests.ActiveDelegations_WhenExpiryReached_ShouldExcludeWithoutMutation` | — | `domain::active_delegations_at_expiry_exclude_without_mutation` | `domain.rs:781–790`: active at 1999, empty at 2000, `revoked_at=None`. | Mapped |

### ManagerTests

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-M-01 | `ManagerTests.SetManagers_WhenOwnerReplacesList_ShouldDeduplicateAndAuthorizeNewManager` | `domain::set_managers_with_replacement_deduplicates_and_preserves_since` | `domain.rs:793–825`: Success; one case-insensitively deduplicated manager with immediate `manager_role == "@PO"` (line 803); replacement preserves `since`; subsequent @PO grant succeeds. | Mapped |
| S-M-02 | `ManagerTests.GrantRead_WhenWriteExistsForSameTarget_ShouldIssueReadIndependently` | `domain::grant_read_with_same_target_preserves_independent_write_and_read_targets` | `domain.rs:261–277`: GrantRead Success; `write_access.targets.len()==1` and target `TARGET`; `read_access.targets.len()==1` and the same `TARGET`. Exact same-target state independence is now asserted. | Mapped |
| S-M-03 | `ManagerTests.GrantWrite_WhenLmOnExistingAggregateWithEmptyManagers_ShouldSucceed` | `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | `domain.rs:841–861`: an existing aggregate after empty SetManagers accepts LM and owner grants. Note the .NET fixture actually starts from `GrantedWrite` with default managers and only asserts no @PO; the Rust empty-list setup covers the method-name corner directly. | Mapped |
| S-M-04 | `ManagerTests.GrantRead_WhenOtherCollectionHoldsLegacyTargetWithoutExpiry_ShouldSucceed` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | `domain.rs:479–491` plus fixture `52–61`: inherited write expiry=0 does not block read; Success, exactly one read target (`len==1` at line 490), target @AR@XDiary. | Mapped |
| S-M-05 | `ManagerTests.Grant_WhenLegacyCollectionIsRebuiltNotSameReference_ShouldStillSucceedOnOtherTarget` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | The fixture creates a new WriteAccess list and new AccessTarget by values (`domain.rs:52–61`), so no source reference identity is retained; read succeeds with exactly one @AR@XDiary target (`479–491`, `len==1` at line 490). | Mapped |
| S-M-06 | `ManagerTests.Grant_WhenNewTargetHasNoExpiryOnLegacyAggregate_ShouldStillReject` | `domain::grant_with_legacy_target_still_rejects_new_missing_expiry` | `domain.rs:512–523`: new read expiry=0 on legacy aggregate gives Exception + AC3/no event. | Mapped |
| S-M-07 | `ManagerTests.ReGrant_WhenLegacyTargetReissuedWithExpiry_ShouldReplaceSingleRecord` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | `domain.rs:493–509`: Success; exactly one write target; explicit `revoked_at=None` at line 504; grant=2000 and expiry=5000. | Mapped |
| S-M-08 | `ManagerTests.GrantWrite_WhenLmOfAnotherProduct_ShouldReject` | `domain::access_commands_with_cross_product_lm_reject` | `domain.rs:864–892`: cross-product LM write, read, and revoke all Exception + AC1/no event. | Mapped |
| S-M-09 | `ManagerTests.GrantWrite_WhenLmOfSameProduct_ShouldSucceedOnNewAndExistingAggregate` | `domain::grant_write_with_lm_creates_state_event_and_default_managers`; `domain::grant_with_legacy_target_allows_other_collection_and_reissue`; `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | Fresh same-product LM write succeeds (`79–123`); existing aggregate LM read and write succeed (`479–509`); ordinary post-SetManagers existing aggregate LM write also succeeds (`841–861`). | Mapped |
| S-M-10 | `ManagerTests.GrantWrite_WhenOwnerFromAnyProduct_ShouldRemainManager` | `domain::cross_product_owner_can_grant_read_on_existing_aggregate` | `domain.rs:464–476`: existing aggregate; `GrantReadAccess` by `@EX@XDiary`; Success and read target `XDiary`. Exact source scenario is now executed. | Mapped |
| S-M-11 | `ManagerTests.SetManagers_WhenActorNotOwner_ShouldReject` | `domain::set_managers_with_non_owner_rejects_without_event` | `domain.rs:828–838`: LM actor gets Exception containing SetManagers; helper asserts unpublished/no event. | Mapped |
| S-M-12 | `ManagerTests.SetManagers_WhenListEmpty_ShouldKeepOwnerAndLmAsManagers` | `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | `domain.rs:841–861`: manager list empty; LM and cross-product owner writes both Success. | Mapped |

### ServiceTokenRightsTests

Namespace: `AccessControl.ApiTests`.

| ID | .NET Type.Method | Actual Rust test::name | Assertions / evidence | Status |
|---|---|---|---|---|
| S-A-01 | `ServiceTokenRightsTests.ServiceToken_CanReadRights_ViaHttpContract` | `http_api::auth_grant_revoke_retry_metrics_and_throttle_work_over_real_postgres` | `http_api.rs:291–299`: JWT `product=Chat, role=@BE, kind=service`; GET `/access/rights?product=Chat&role=@BE`; HTTP 200 and `body.product=Chat`. Included in the new verified PG 6/6 PASS. | Mapped |

## Legacy .NET → Rust matrix

At `af970ae`, all four legacy files (`AccessCommandTests.cs`, `DelegationTests.cs`, `ManagerTests.cs`, `AgentAccessFixture.cs`) compare equal to split after replacing every `Chat.AccessControl` with `AccessControl` (case-sensitive comparison after Git text newline normalization). This establishes test-source identity, not implementation identity by itself. The baseline concern is closed by `golden/test-parity-baseline.json`: legacy 40/40 PASS is explicitly recorded. Therefore the same executed Rust tests are linked below and every legacy row is Mapped rather than excluded or left Unreviewed.

“Evidence” references the split row with the identical assertions; the actual Rust name is repeated here so every legacy method/Theory row remains independently auditable.

### Legacy AccessCommandTests

Namespace: `Chat.AccessControl.Domain.Tests`.

| ID | .NET Type.Method | Theory data | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|---|
| L-AC-01 | `AccessCommandTests.GrantWriteAccess_WhenLmGrants_ShouldCreateStateAndDtfEvent` | — | `domain::grant_write_with_lm_creates_state_event_and_default_managers` | S-AC-01; normalized-identical source; legacy baseline 40/40. | Mapped |
| L-AC-02 | `AccessCommandTests.GrantWriteAccess_WhenActorIsNotManager_ShouldRejectAc1` | — | `domain::grant_write_with_non_manager_returns_unpublishable_exception` | S-AC-02. | Mapped |
| L-AC-03 | `AccessCommandTests.GrantWriteAccess_WhenActiveTargetRepeated_ShouldNoOpWithoutDuplicateOrChangedVo` | — | `domain::grant_write_with_active_duplicate_preserves_expiry_and_throttle` | S-AC-03. | Mapped |
| L-AC-04 | `AccessCommandTests.GrantWriteAccess_WhenPreviousGrantExpired_ShouldReplaceInsteadOfNoOp` | — | `domain::grant_write_with_expired_target_replaces_instead_of_noop` | S-AC-04. | Mapped |
| L-AC-05 | `AccessCommandTests.RevokeWriteAccess_WhenTargetExists_ShouldRevokeImmediatelyWithCommandActor` | — | `domain::revoke_write_with_existing_target_sets_revocation_and_event` | S-AC-05. | Mapped |
| L-AC-06 | `AccessCommandTests.GrantReadAccess_WhenRevokedTargetGrantedAgain_ShouldReplaceWithoutDuplicate` | — | `domain::grant_read_with_revoked_target_replaces_without_duplicate` | S-AC-06. | Mapped |
| L-AC-07 | `AccessCommandTests.RevokeReadAccess_WhenTargetMissing_ShouldSucceedAsNoOp` | — | `domain::revoke_read_with_missing_target_succeeds_as_noop` | S-AC-07. | Mapped |
| L-AC-08 | `AccessCommandTests.GrantAccess_WhenExpiryMissingOrNotAfterGrantedAt_ShouldRejectAc3` | `true, 0` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-08. | Mapped |
| L-AC-09 | same | `true, 999` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-09. | Mapped |
| L-AC-10 | same | `true, 1000` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-10. | Mapped |
| L-AC-11 | same | `false, 0` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-11. | Mapped |
| L-AC-12 | same | `false, 999` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-12. | Mapped |
| L-AC-13 | same | `false, 1000` | `domain::grant_access_with_non_future_expiry_rejects_write_and_read` | S-AC-13. | Mapped |
| L-AC-14 | `AccessCommandTests.AgentAccessPolicy_WhenGrantExpiryReached_ShouldExcludeWithoutMutation` | `true` | `domain::access_policy_at_expiry_excludes_without_mutation` | S-AC-14. | Mapped |
| L-AC-15 | same | `false` | `domain::access_policy_at_expiry_excludes_without_mutation` | S-AC-15. | Mapped |
| L-AC-16 | `AccessCommandTests.GrantWriteAccess_WhenThrottleSetByNonLm_ShouldReject` | — | `domain::grant_write_with_throttle_checks_actor_and_shape` | S-AC-16. | Mapped |
| L-AC-17 | `AccessCommandTests.AgentAccessPolicy_WhenLmAddressesLm_ShouldAllowMetaChannelWithoutData` | — | `domain::lm_meta_channel_matches_only_lm_agent_target` | S-AC-17. | Mapped |

### Legacy DelegationTests

| ID | .NET Type.Method | Theory data | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|---|
| L-D-01 | `DelegationTests.DelegateTopic_WhenExpiryMissingOrNotFuture_ShouldRejectAc3` | `0` | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | S-D-01; legacy baseline 40/40. | Mapped |
| L-D-02 | same | `1000` | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | S-D-02. | Mapped |
| L-D-03 | `DelegationTests.DelegateTopic_WhenValid_ShouldStoreActorAsDelegatorAndRootAsDelegate` | — | `domain::delegate_topic_with_valid_input_stores_delegator_and_delegate` | S-D-03. | Mapped |
| L-D-04 | `DelegationTests.DelegateTopic_WhenDelegateEqualsDelegator_ShouldReject` | — | `domain::delegate_topic_with_invalid_expiry_or_self_delegation_rejects` | S-D-04. | Mapped |
| L-D-05 | `DelegationTests.DelegateTopic_WhenActiveKeyRepeated_ShouldNoOpWithoutDuplicateOrChangedVo` | — | `domain::delegate_topic_with_active_or_expired_duplicate_follows_noop_rules` | S-D-05. | Mapped |
| L-D-06 | `DelegationTests.RevokeDelegation_WhenDelegatorRevokes_ShouldSetRevokedAtAndRevokedBy` | — | `domain::revoke_delegation_with_delegator_sets_actor_and_version` | S-D-06. | Mapped |
| L-D-07 | `DelegationTests.RevokeDelegation_WhenActorUnauthorized_ShouldRejectAc4` | — | `domain::revoke_delegation_with_unauthorized_actor_rejects_ac4` | S-D-07. | Mapped |
| L-D-08 | `DelegationTests.RevokeDelegation_WhenOwnerOrLmRevokes_ShouldSucceed` | `@EX@Chat` | `domain::revoke_delegation_with_owner_or_lm_succeeds` | S-D-08. | Mapped |
| L-D-09 | same | `@LM@Chat` | `domain::revoke_delegation_with_owner_or_lm_succeeds` | S-D-09. | Mapped |
| L-D-10 | `DelegationTests.RevokeDelegation_WhenTopicKindsDiffer_ShouldRevokeOnlyRequestedKind` | — | `domain::revoke_delegation_with_topic_kind_selects_only_requested_record` | S-D-10. | Mapped |
| L-D-11 | `DelegationTests.ActiveDelegations_WhenExpiryReached_ShouldExcludeWithoutMutation` | — | `domain::active_delegations_at_expiry_exclude_without_mutation` | S-D-11. | Mapped |

### Legacy ManagerTests

| ID | .NET Type.Method | Actual Rust test::name | Evidence | Status |
|---|---|---|---|---|
| L-M-01 | `ManagerTests.SetManagers_WhenOwnerReplacesList_ShouldDeduplicateAndAuthorizeNewManager` | `domain::set_managers_with_replacement_deduplicates_and_preserves_since` | S-M-01; legacy baseline 40/40. | Mapped |
| L-M-02 | `ManagerTests.GrantRead_WhenWriteExistsForSameTarget_ShouldIssueReadIndependently` | `domain::grant_read_with_same_target_preserves_independent_write_and_read_targets` | S-M-02: exact same-target write/read `len==1` assertions; normalized-identical source; executed in Domain 36/36 PASS. | Mapped |
| L-M-03 | `ManagerTests.GrantWrite_WhenLmOnExistingAggregateWithEmptyManagers_ShouldSucceed` | `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | S-M-03. | Mapped |
| L-M-04 | `ManagerTests.GrantRead_WhenOtherCollectionHoldsLegacyTargetWithoutExpiry_ShouldSucceed` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | S-M-04. | Mapped |
| L-M-05 | `ManagerTests.Grant_WhenLegacyCollectionIsRebuiltNotSameReference_ShouldStillSucceedOnOtherTarget` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | S-M-05. | Mapped |
| L-M-06 | `ManagerTests.Grant_WhenNewTargetHasNoExpiryOnLegacyAggregate_ShouldStillReject` | `domain::grant_with_legacy_target_still_rejects_new_missing_expiry` | S-M-06. | Mapped |
| L-M-07 | `ManagerTests.ReGrant_WhenLegacyTargetReissuedWithExpiry_ShouldReplaceSingleRecord` | `domain::grant_with_legacy_target_allows_other_collection_and_reissue` | S-M-07, including explicit `revoked_at=None` at `domain.rs:504`. | Mapped |
| L-M-08 | `ManagerTests.GrantWrite_WhenLmOfAnotherProduct_ShouldReject` | `domain::access_commands_with_cross_product_lm_reject` | S-M-08. | Mapped |
| L-M-09 | `ManagerTests.GrantWrite_WhenLmOfSameProduct_ShouldSucceedOnNewAndExistingAggregate` | `domain::grant_write_with_lm_creates_state_event_and_default_managers`; `domain::grant_with_legacy_target_allows_other_collection_and_reissue`; `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | S-M-09. | Mapped |
| L-M-10 | `ManagerTests.GrantWrite_WhenOwnerFromAnyProduct_ShouldRemainManager` | `domain::cross_product_owner_can_grant_read_on_existing_aggregate` | S-M-10: exact `@EX@XDiary` GrantRead Success on existing aggregate; executed in Domain 36/36 PASS. | Mapped |
| L-M-11 | `ManagerTests.SetManagers_WhenActorNotOwner_ShouldReject` | `domain::set_managers_with_non_owner_rejects_without_event` | S-M-11. | Mapped |
| L-M-12 | `ManagerTests.SetManagers_WhenListEmpty_ShouldKeepOwnerAndLmAsManagers` | `domain::set_managers_with_empty_list_keeps_owner_and_lm_authorization` | S-M-12. | Mapped |

## Other reviewed Rust evidence

| File | Actual tests and relevant assertions |
|---|---|
| `access-control-domain/tests/serialization.rs` | `serialization::topic_kind_with_numeric_serde_accepts_only_defined_numbers` (numeric 0/1/2, reject 3/string); `serialization::access_control_marker_has_stable_name_and_version` (`IAccessControl`, v1); `serialization::default_empty_model_has_no_value_object_diff`; `serialization::dotnet_golden_envelope_roundtrips_all_registered_value_objects`; `serialization::public_constructors_create_dotnet_compatible_golden_model` (golden VO payload equality). |
| `access-control-tests/tests/golden_compat.rs` | `golden_compat::reads_and_rewrites_dotnet_value_object_envelope`; `golden_compat::rejects_unknown_value_object_aliases`; `golden_compat::replays_full_dotnet_domain_event_sequence`; `golden_compat::empty_event_list_has_no_state`; `golden_compat::incremental_projection_matches_clean_rebuild_and_emits_audit_once`; `golden_compat::empty_first_event_does_not_create_a_projection_row`. These prove serde/replay/projection compatibility, not the two absent command scenarios. |
| `access-control-tests/tests/postgres_persistence.rs` | `postgres_persistence::dotnet_rows_rehydrate_project_and_rebuild_semantically`; `postgres_persistence::duplicate_out_of_order_and_audit_only_loss_are_repaired_without_regression`; `postgres_persistence::rust_writes_use_dotnet_context_and_reject_stale_versions`. All are `#[ignore]` real-PG tests; all three are included in the new verified PG 6/6 PASS. |
| `access-control-application/tests/verdict.rs` | `verdict::applies_same_product_and_default_deny_rules`; `verdict::product_write_grant_covers_agents_but_read_does_not_open_inbox`; `verdict::applies_expiry_and_throttle`; `verdict::applies_delegation_only_with_complete_topic_key`. Application verdict coverage supports policy behavior but does not assert same-target aggregate state or cross-product-owner GrantRead. |
| `access-control-tests/tests/http_api.rs` | `http_api::auth_grant_revoke_retry_metrics_and_throttle_work_over_real_postgres`; `http_api::delegation_manager_and_ac2_statuses_match_baseline`. Both are `#[ignore]` and included in the new verified PG 6/6 PASS; the first contains the now-executed S-A-01 at lines 291–299. |
| `access-control-tests/tests/grpc_api.rs` | `grpc_api::grpc_http_parity_and_caller_errors_use_real_tonic_transport` is `#[ignore]`; service-token CanWrite and HTTP/gRPC reason parity do not replace the HTTP Rights assertion. |

## Verified closure — no residual gaps or assertion debt

1. **S-M-02 / L-M-02 closed.** `domain::grant_read_with_same_target_preserves_independent_write_and_read_targets` (`domain.rs:261–277`) asserts Success, one preserved write target equal to `TARGET`, and one read target equal to the same `TARGET`.
2. **S-M-10 / L-M-10 closed.** `domain::cross_product_owner_can_grant_read_on_existing_aggregate` (`domain.rs:464–476`) executes `@EX@XDiary` GrantRead on an existing aggregate and asserts Success plus target `XDiary`.
3. **All former assertion debt closed.** Exact count assertions now exist at `domain.rs:90` (S/L-AC-01), `165` (AC-03), `213` (AC-05), `576` (D-03), `666` (D-06), `705` (D-07), and `490` (M-04/M-05 read `len==1`). S/L-M-01 now asserts immediate `manager_role == "@PO"` at line 803; S/L-M-07 asserts `revoked_at=None` at line 504.
4. **S-A-01 executed.** The same-product service Rights 200/`product=Chat` assertions at `http_api.rs:291–299` are included in the new real-PG 6/6 PASS.
5. **Execution closure.** Domain **36/36 PASS**, PG **2 HTTP + 1 gRPC + 3 storage = 6/6 PASS**, and **full AccessControl gates PASS** were reported as actual green runs by lead on 2026-12-27. Accordingly, all split/legacy rows are Mapped, and **Missing = Unreviewed = Unexecuted = 0** for both methods and cases.

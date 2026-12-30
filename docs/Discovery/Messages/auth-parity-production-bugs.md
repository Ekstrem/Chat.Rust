# Messages / legacy authorization parity — resolved production defects

Real PostgreSQL + signed HS256 JWT runs on 2026-12-28 initially isolated three
production mismatches. Lead subsequently fixed all three and repeated the
corresponding tests. **No defect from this report remains open.** The parity-test
task did not weaken assertions and did not edit production files.

## BUG-AUTH-001 — malformed addressee reason differs from .NET — RESOLVED

- **Legacy:** `AuthorizationApiTests.Send_When_TargetMalformed_Should_Return400ButValidWithoutGrant403`
  requires HTTP 400 and a response containing `неверный формат`.
- **Repro:** `messages-api --test auth_parity -- authorization_malformed_target_exposes_dotnet_reason`.
- **Before fix:** HTTP 400 with `{"reasons":["to: невалидный адресат 'ALL@bad target' — пробелы внутри токена запрещены"]}`.
- **Resolution:** the production reason now contains the required `неверный
  формат`; lead's repeat of the complete Messages target reports **5/5
  PostgreSQL PASS**, including the exact reason and the independent 400-only
  `MessagesApiTests` case.

## BUG-AUTH-002 — legacy AccessControl event without `expiresAt` could not rehydrate — RESOLVED

- **Legacy:** `AccessControlPostgresTests.GrantRead_WhenWriteWasIssuedWithoutExpiryBeforeAc3_Should_SucceedAfterRehydrate`
  seeds a real pre-AC3 event and MV, then expects read grant 200, Messages recent
  200 and one reissued write grant.
- **Repro:** `access-control-tests --test legacy_authorization_parity -- legacy_write_without_expiry_rehydrates_and_allows_read_and_reissue`.
- **Before fix:** `/access/read/grant` returned HTTP 500 instead of 200. Both the
  domain `AccessTarget.expires_at` and its read-model counterpart required the
  field during deserialization, so the read-model migration alone could not
  repair Event Store rehydration.
- **Resolution:** lead added `serde(default)` to both expiry fields. The repeat
  of the complete AccessControl cross-service target reports **5/5 PostgreSQL
  PASS**, including legacy event+MV rehydration, read grant, Messages recent and
  single-target write reissue.

## BUG-AUTH-003 — Agents unique-session migration had no legacy deduplication — RESOLVED

- **Legacy:** `AgentSessionUniquenessMigrationTests.AgentSessionUniqueness_Should_DeduplicateAndRejectNewActiveConflict`
  seeds old, current and composite `Bound/shared-session` rows before adding the
  partial unique index. Only the current non-composite row must remain bound.
- **Repro:** `agents-tests --test legacy_authorization_parity -- legacy_session_duplicates_are_deduplicated_before_unique_index`.
- **Before fix:** `PostgresAgentsStore::migrate()` failed with `could not create
  unique index "IX_agents_ActiveSessionId"`; the original migration created the
  index without first deduplicating legacy rows.
- **Resolution:** lead added `0002_agent_session_uniqueness` to deduplicate old,
  current and composite rows before creating the unique index. The repeated
  migration test reports **1/1 PostgreSQL PASS**, including idempotent migration,
  Bound/Unbound selection and SQLSTATE `23505` for a new active conflict.

# Spec-flow for the Rust migration

Every migration issue follows `Spec → Design → Implementation → Review → Done`.

- **Spec:** link to the exact .NET source behavior or canvas; include positive, invariant
  failure and state-machine acceptance criteria.
- **Design:** identify DTF crate and public traits, stable JSON aliases, database/wire
  compatibility and any deliberate correction of a .NET defect.
- **Implementation:** code plus tests in the same PR. No red build is considered done.
- **Review:** check domain dependency rules, protocol golden fixtures, idempotency and Rebuild.
- **Done:** formatting, clippy, build, tests and relevant Docker/PostgreSQL checks are green;
  remaining limitations are explicit in `docs/implementation-status.md`.

Phase labels: `phase/A-domain`, `phase/B-infrastructure`, `phase/C-compatibility`,
`phase/F-edm-skill`, `phase/D-adapters`, `phase/E-tooling`.
Kinds: `kind/epic`, `kind/feature`, `kind/bug`, `kind/chore`.
Critical path: SeedWorks → Chat.Rust Domain → InMemory/PostgreSQL → API → compatibility →
`edm-rust` skill.

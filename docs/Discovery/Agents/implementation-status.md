# Agents — статус AG-03

Реализован отдельный workspace `services/agents`: domain, domain-services, internal-contracts и tests. PostgreSQL/HTTP/gRPC ещё не реализованы.

- VO `AgentRoot`, `SessionBinding`, string-valued `AgentState`; persisted BC alias `IAgents`.
- `AgentAnemicModel` использует пустой SessionBinding для DTF diff и `binding() -> Option`, как фактический .NET null/Empty split.
- Register/rebind/same-session no-op, Deregister/missing/Unbound и terminal Removed перенесены с исходными reasons и Exception semantics.
- Strict role/product, case-sensitive identity, monotonic Version, i64::MAX failure и допуск Guid.Empty покрыты тестами.
- `agents-domain-services` содержит typed VO registry/serializer и storage-independent replay; PostgreSQL adapter будет добавлен в AG-04.
- `agents-internal-contracts` содержит точный .NET Guid(MD5) byte layout и API DTO с null omission.

## Доказательства

- 8 Domain tests + 4 golden/compat tests = **12 PASS**.
- .NET VO envelope round-trip и unknown alias rejection PASS.
- .NET full lifecycle replay → Rust Removed/null binding PASS.
- Rust Register/Deregister/Remove ChangedVO envelopes совпали с тремя .NET golden events.
- `agent|Chat|@BE` = `76d34eb4-1cff-966e-26d1-01791c1a5258`.
- Полные `fmt`, `clippy -D warnings`, `build`, `test` прошли для Agents, AccessControl и Messages.

Это Domain slice, не заявление storage/HTTP/SSE/gRPC или dev/prod готовности.

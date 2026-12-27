# Golden fixtures Agents

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, реальные .NET Aggregate, `AgentDomainEventEntryFactory`, `AgentsValueObjectSerializer` и `AgentEventSerializer.Rehydrate`. Секреты и рабочие БД не использовались.

- `vo-envelope.json` — Root, SessionBinding и строковый AgentState Bound; deserialize round-trip выполнен.
- `domain-events.json` — RegisterSession → DeregisterSession → RemoveAgent. .NET replay подтвердил Removed и null SessionBinding. Фактический `BoundedContext = "IAgents"`.
- `api-dto.json` — command success/failure, Bound/Unbound AgentView и CurrentSession; null SessionId опускается из public view.
- `provenance.json` — serializer type, deterministic Agent Guid и доказательство replay.
- `baseline-results.json` — Domain 21/21 PASS, integration 12/12 PASS через прямой runner на PostgreSQL и отдельный инфраструктурный статус VSTest.
- `rust-event.json` — фактическая Rust Event Store запись, экспортированная после durable save.
- `storage-results.json` — 4 PostgreSQL suites PASS и обратный .NET replay Rust event PASS.

Это вход для Rust golden round-trip/replay, а не доказательство совместимости самого Rust. Дальше обязательны Rust write → .NET replay и обратная проверка на одном Event Store.

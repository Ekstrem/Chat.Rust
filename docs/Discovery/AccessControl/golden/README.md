# Golden fixtures AccessControl

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, реальные .NET `AccessValueObjectSerializer` и DTO сериализация `JsonSerializerDefaults.Web`. Рабочие токены, реальные сообщения и секреты не использовались.

- `vo-envelope.json` — фактический JSON envelope девяти зарегистрированных VO aliases, с write/read targets, throttle и Card delegation. Во время генерации выполнен deserialize round-trip, ключи совпали.
- `api-dto.json` — command success/failure, allow/throttle deny, DelegationView с numeric TopicKind и RightsView с null-omission правилами.
- `provenance.json` — serializer type, deterministic AgentAccess GUID, ключи round-trip и замечания по null/enum.

Это вход для Rust tests, не доказательство совместимости самого Rust. Нужны последующие `serde_json` golden, VO round-trip, .NET event replay и обратный .NET replay после Rust write.

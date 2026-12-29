# Golden fixtures AccessControl

Источник: `Chat@af970aeb3aaa2ea550213a4a21487460711341fb`, реальные .NET `AccessValueObjectSerializer` и DTO сериализация `JsonSerializerDefaults.Web`. Рабочие токены, реальные сообщения и секреты не использовались.

- `vo-envelope.json` — фактический JSON envelope девяти зарегистрированных VO aliases, с write/read targets, throttle и Card delegation. Во время генерации выполнен deserialize round-trip, ключи совпали.
- `api-dto.json` — command success/failure, allow/throttle deny, DelegationView с numeric TopicKind и RightsView с null-omission правилами.
- `domain-events.json` — полная последовательность `GrantWriteAccess → DelegateTopic → GrantReadAccess` от реального Aggregate через `AccessDomainEventEntryFactory`; .NET `AccessEventSerializer.Rehydrate` подтвердил итоговое состояние. Фактический BoundedContext — `IAccessControl`, ChangedValueObjectsJson — escaped JSON string.
- `provenance.json` — serializer type, deterministic AgentAccess GUID, ключи round-trip и замечания по null/enum.
- `baseline-results.json` — 40/40 Domain PASS и 1/1 существующий API Fact PASS при прямом xUnit invocation; стандартный VSTest отдельно отмечен как infrastructure error до запуска теста.
- `rust-domain-event.json` — событие, записанное Rust через DTF и затем успешно прочитанное штатным .NET `AccessEventSerializer`; проверены `IAccessControl`, Root, Version и target.

Это вход для Rust tests, не доказательство совместимости самого Rust. Нужны последующие `serde_json` golden, VO round-trip, .NET event replay и обратный .NET replay после Rust write.

Воспроизведение API baseline из корня Chat.Rust (путь к исходному Chat задаётся явно):

```bash
dotnet run --project tools/AccessControlBaseline/AccessControlBaseline.csproj \
  --configuration Release -p:ChatRoot=/absolute/path/to/Chat
```

Обратная проверка Rust → .NET:

```bash
dotnet run --project tools/AccessControlDotNetRead/AccessControlDotNetRead.csproj \
  --configuration Release -p:ChatRoot=/absolute/path/to/Chat -- \
  docs/Discovery/AccessControl/golden/rust-domain-event.json
```

# .NET compatibility contract

## Confirmed source contracts

Chat .NET Single uses InMemory EventBus, so domain events are CLR/Rust objects on that path,
not JSON messages. JSON compatibility is required at the PostgreSQL Event Store boundary
and for future Kafka/Postgres transports.

The `ChangedValueObjectsJson` value is:

```json
[
  {
    "key": "Root",
    "type": "MessageRoot",
    "payload": {
      "product": "Chat",
      "role": "@BE",
      "timestamp": 1765000000000
    }
  }
]
```

Envelope properties and payload properties use camelCase. Dictionary keys (`Root`, `Text`,
`To`, `Attachments`, `Reply`, `ExtendedFields`, `ReadReceipts`) keep their exact case.
Nested addressee/receipt items do not have their own envelope.

Stable aliases: `MessageRoot`, `MessageText`, `MessageAddressee`, `MessageAddresseeItem`,
`MessageAttachments`, `MessageReply`, `MessageExtendedFields`, `MessageReceipts`,
`MessageReadReceipt`.

## Version mapping

- In-memory `DomainEventData.version`: acted-on aggregate version.
- `DomainEventData.command.version`: resulting version.
- PostgreSQL `DomainEvents.Version`: resulting version, matching .NET `DomainEventEntryFactory`.
- Acted-on version, `Reason` and `MicroserviceVersion` are absent from the existing .NET
  PostgreSQL row; Rust does not claim to reconstruct them from that row.

## Verification levels

1. `compat/NetChatGolden` invokes the actual .NET `ChatValueObjectRegistry.CreateSerializer()`
   and writes `messages-domain-services/tests/golden/chat-vo-envelope.json`.
   `serialization_compat.rs` reads that generated fixture, checks every concrete VO and
   performs a semantic roundtrip.
2. `messages-internal-contracts` has a .NET-generated golden for `DeterministicId`, including
   the little-endian Guid byte order.
3. `compat/NetKafkaGolden` invokes the actual .NET Kafka and Postgres serializers and asserts
   that no VO payload is empty. The Rust key-registry reader accepts the resulting raw
   dictionary without allowing unregistered types.
4. `dtf-eventbus-kafka/examples/produce_dotnet_envelope.rs` creates the envelope in Rust;
   `NetKafkaGolden verify-rust` then accepts it through the actual .NET deserializer and
   verifies aggregate ID and VO payload. Both directions have passed locally.

## Required .NET compatibility fix

The original serializers used `JsonSerializer.Serialize` directly on
`IDictionary<string, IValueObject>` and emitted empty `{}` values. The local
`DigiTFactory.Libraries` implementations of EventBus.Kafka and EventBus.Postgres now serialize
each value by runtime type. Both projects build with zero warnings/errors, and the probe
asserts the payload for both. This fix must be included in the .NET package version deployed
for cross-language transport; older packages with the defect cannot guarantee domain data
compatibility.

Live Kafka broker integration remains a separate check and is not marked green until both
directions run against the same topic.

## Legacy and safety

Unknown type aliases are rejected. The legacy outer-object `{"Key":{"$type":...}}` reader
is not implicitly enabled; enabling it must be an explicit migration decision. PostgreSQL
JSONB comparisons are semantic, not byte-for-byte.

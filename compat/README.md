# .NET compatibility probes

These probes are development tools, not linked into the Rust application.

## NetChatGolden

Uses the actual Chat .NET `ChatValueObjectRegistry` and internal domain VOs through reflection.
It writes the PostgreSQL JSON-envelope fixture consumed by Rust tests.

```powershell
$env:ChatNetRoot = 'C:\path\to\Chat'
dotnet run --project compat/NetChatGolden -- "$PWD/crates/chat-domain-services/tests/golden/chat-vo-envelope.json"
```

The project expects the existing Release/net8.0 Chat assemblies. It does not rebuild or edit
the Chat checkout.

## NetKafkaGolden

Uses one consistent current SeedWorks plus EventBus.Kafka/Postgres assembly set. It converts
the generated VO envelope to the raw dictionary shape used by the existing .NET transport,
invokes both real serializers and fails if a VO payload is lost.

```powershell
$env:DtfLibrariesRoot = 'C:\path\to\DigiTFactory.Libraries'
dotnet run --project compat/NetKafkaGolden -- `
  "$PWD/crates/chat-domain-services/tests/golden/chat-vo-envelope.json" `
  "$PWD/crates/dtf-eventbus-kafka/tests/golden/dotnet-domain-event.json"
```

No connection string or credential is embedded in either probe. Live broker/database tests
use the explicit `DTF_TEST_*` environment variables documented by their crates.

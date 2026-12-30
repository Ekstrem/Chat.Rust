# Chat.Rust architecture

## Crate graph

```text
messages-domain ────────────────► dtf-seedworks ◄──────── dtf-seedworks-derive
messages-domain-services ───────► messages-domain + dtf-seedworks
messages-internal-contracts ────► messages-domain + dtf-seedworks
messages-application ───────────► domain + domain-services + internal-contracts
messages-storage ───────────────► application + contracts + dtf-command/readrepo-postgres
messages-api ───────────────────► application + storage + dtf-eventbus-inmemory
messages-tests ─────────────────► all of the above (dev-only)
```

`messages-domain` has no HTTP, database, Tokio or event-bus implementation dependency.
The derive crate replaces .NET reflection with compile-time `value_objects()` generation.

## CEQRS flow

1. HTTP command calls `ChatCommands`.
2. `AggregateProvider` loads the aggregate through `AnemicModelRepository` and creates a
   fresh `AggregateCompletion` for the operation.
3. `Notifier` delegates to the immutable domain `Aggregate` and notifies `BusAdapter`.
4. `BusAdapter` publishes only `Success`/`WithWarnings`; an `Exception` has no event.
5. InMemory dispatch awaits all `Durable` handlers sequentially. Only after their success
   does it spawn `Projection` handlers. Completion therefore means durable publication,
   not read-side projection.
6. `MessageEventStoreHandler` appends the domain event. `MessageEventHandler` projects it
   into `messages`, `inbox` and `last_read`.
7. `ChatQueries` reads only `ChatQueryRepository`, never Domain or Event Store.

## Deliberate corrections of observed .NET issues

- Completion belongs to one command invocation; no shared mutable TaskCompletionSource.
- Rebuild filters events by bounded context before selecting a VO registry.
- Projection audit timestamps derive from the event's Unix-ms version, so a full Rebuild
  reproduces the same `created_at`/`updated_at` instead of using wall-clock time.
- Rebuild clears `messages` and `inbox` before replay. Read cursors are preserved because
  `read_inbox` itself can advance them without a domain event.
- Duplicate CorrelationToken append is idempotent in the InMemory store.

## Value-object JSON

The Event Store contract is an array of `{key,type,payload}` envelopes with stable aliases
from `chat_value_object_registry()`. Unknown aliases are rejected. Domain code never relies
on Rust module paths for persistence.

See `dotnet-compatibility.md` for golden fixtures and remaining distributed transports.

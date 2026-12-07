# dtf-commandrepo-core

Storage-neutral Full Event Sourcing primitives:

- `DomainEventEntry` and .NET-compatible JSON-envelope event mapping;
- `EventRecordStore<BC>` asynchronous storage port;
- `EventStreamRehydrator<BC, M>` domain fold;
- `EventSourcedAnemicModelRepository<BC, M, S>` ordered replay, inclusive
  upper-bound historical lookup, and correlation-token state lookup.

The existing PostgreSQL crate is intentionally unchanged. A later integration
can migrate it to these shared types without making this crate depend on any
storage driver.

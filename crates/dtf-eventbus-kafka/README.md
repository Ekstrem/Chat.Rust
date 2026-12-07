# dtf-eventbus-kafka

Pure-Rust `rskafka 0.6` transport for the DigiTFactory .NET Kafka wire contract.
It uses `default-features = false`; plaintext and uncompressed records are the
supported transport mode. Topics must already exist.

```rust,no_run
# use dtf_eventbus_kafka::{KafkaEventBus, KafkaEventBusOptions};
# use dtf_seedworks::JsonEnvelopeValueObjectSerializer;
# async fn example<BC: dtf_seedworks::BoundedContext>(serializer: JsonEnvelopeValueObjectSerializer) -> Result<(), dtf_seedworks::EventBusError> {
let bus = KafkaEventBus::<BC>::new(KafkaEventBusOptions::default(), serializer).await?;
// EventBusConsumer::subscribe for every handler, then:
bus.start_consuming().await?;
// EventBusProducer::publish ...
bus.shutdown().await?;
# Ok(())
# }
```

## Important consumer limitation

`rskafka 0.6` has no JoinGroup/SyncGroup/OffsetCommit APIs. This crate performs
real per-partition fetches, but not Kafka consumer-group membership, assignment,
rebalancing, or broker-side commits. `group_id` is supplied to the configurable
`KafkaOffsetStore`; the default store is only in memory. Each bus instance reads
every partition discovered when consumption starts, so multiple instances will
duplicate work. A persistent custom offset store can preserve positions but does
not provide group coordination.

Durable handlers finish before the next offset is committed to the offset store.
Projections start only after that commit and are drained by `shutdown()`.

## Static partition assignment

`KafkaEventBusOptions.assigned_partitions` makes the deployment topology explicit:

- `None` (default): single-reader mode; every advertised partition is fetched. Do not run
  multiple readers unless duplicate processing is intentional.
- `Some(vec![...])`: this instance fetches only the listed partitions. The set must be
  non-empty, unique, non-negative and present in topic metadata. Use disjoint sets on
  different instances and a shared persistent `KafkaOffsetStore`.

This is manual partition assignment, not dynamic consumer-group membership or rebalancing.

## Tests

Unit tests need no broker. The ignored integration test requires
`DTF_TEST_KAFKA=host:port` and fails when the variable is absent, the broker is
unavailable, or end-to-end produce/fetch does not complete:

```powershell
cargo +stable-x86_64-pc-windows-gnu test -p dtf-eventbus-kafka
$env:DTF_TEST_KAFKA = "localhost:9092"
cargo +stable-x86_64-pc-windows-gnu test -p dtf-eventbus-kafka --test kafka -- --ignored --nocapture
```

The workspace root must contain `"crates/dtf-eventbus-kafka"` in `members`.

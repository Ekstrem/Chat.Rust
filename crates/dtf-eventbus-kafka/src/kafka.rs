use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
};

use async_trait::async_trait;
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, DomainEventData, EventBusConsumer, EventBusError,
    EventBusProducer, EventHandlerRole, JsonEnvelopeValueObjectSerializer,
};
use rskafka::{
    client::{
        partition::{Compression, OffsetAt, PartitionClient, UnknownTopicHandling},
        Client, ClientBuilder,
    },
    record::Record,
};
use tokio::{
    sync::{watch, Mutex},
    task::{JoinHandle, JoinSet},
};

use crate::{AutoOffsetReset, DomainEventEnvelope, KafkaEventBusOptions};

const FETCH_MIN_BYTES: i32 = 1;
const FETCH_MAX_BYTES: i32 = 50 * 1024 * 1024;
const FETCH_MAX_WAIT_MS: i32 = 250;

/// Offset persistence boundary needed because rskafka has no OffsetCommit API.
/// `commit` receives the **next** offset to consume, matching Kafka semantics.
#[async_trait]
pub trait KafkaOffsetStore: Send + Sync {
    async fn load(
        &self,
        group_id: &str,
        topic: &str,
        partition: i32,
    ) -> Result<Option<i64>, EventBusError>;

    async fn commit(
        &self,
        group_id: &str,
        topic: &str,
        partition: i32,
        next_offset: i64,
    ) -> Result<(), EventBusError>;
}

/// Process-local offset store used by default. This is not a Kafka group commit.
#[derive(Default)]
pub struct InMemoryKafkaOffsetStore {
    offsets: RwLock<HashMap<(String, String, i32), i64>>,
}

#[async_trait]
impl KafkaOffsetStore for InMemoryKafkaOffsetStore {
    async fn load(
        &self,
        group_id: &str,
        topic: &str,
        partition: i32,
    ) -> Result<Option<i64>, EventBusError> {
        self.offsets
            .read()
            .map_err(|_| EventBusError::Failure("Kafka offset store lock is poisoned".into()))
            .map(|offsets| {
                offsets
                    .get(&(group_id.to_owned(), topic.to_owned(), partition))
                    .copied()
            })
    }

    async fn commit(
        &self,
        group_id: &str,
        topic: &str,
        partition: i32,
        next_offset: i64,
    ) -> Result<(), EventBusError> {
        self.offsets
            .write()
            .map_err(|_| EventBusError::Failure("Kafka offset store lock is poisoned".into()))?
            .insert(
                (group_id.to_owned(), topic.to_owned(), partition),
                next_offset,
            );
        Ok(())
    }
}

/// Real Kafka producer and direct-partition consumer for one bounded context.
///
/// Construction connects to the cluster. Subscriptions only register handlers;
/// call [`Self::start_consuming`] after registering all of them. The start method
/// is idempotent, matching the .NET consumer's separate hosted-service start.
pub struct KafkaEventBus<BC: BoundedContext> {
    options: KafkaEventBusOptions,
    serializer: JsonEnvelopeValueObjectSerializer,
    client: Arc<Client>,
    dispatcher: Arc<Dispatcher<BC>>,
    partition_ids: Mutex<Option<Vec<i32>>>,
    partition_clients: Mutex<HashMap<i32, Arc<PartitionClient>>>,
    consumer_state: Mutex<ConsumerState>,
    stop_tx: watch::Sender<bool>,
    stopped: AtomicBool,
}

#[derive(Default)]
struct ConsumerState {
    started: bool,
    tasks: Vec<JoinHandle<Result<(), EventBusError>>>,
}

impl<BC: BoundedContext> KafkaEventBus<BC> {
    /// Connects with a new process-local offset store.
    pub async fn new(
        options: KafkaEventBusOptions,
        serializer: JsonEnvelopeValueObjectSerializer,
    ) -> Result<Self, EventBusError> {
        Self::with_offset_store(
            options,
            serializer,
            Arc::new(InMemoryKafkaOffsetStore::default()),
        )
        .await
    }

    /// Connects with an explicit offset store. Supplying a store does not add
    /// Kafka group membership or partition rebalancing (see crate-level docs).
    pub async fn with_offset_store(
        options: KafkaEventBusOptions,
        serializer: JsonEnvelopeValueObjectSerializer,
        offset_store: Arc<dyn KafkaOffsetStore>,
    ) -> Result<Self, EventBusError> {
        options.validate()?;
        let client = ClientBuilder::new(options.bootstrap_hosts()?)
            .client_id("dtf-eventbus-kafka")
            .build()
            .await
            .map_err(|error| kafka_error("connect to Kafka", error))?;
        let (stop_tx, _) = watch::channel(false);
        Ok(Self {
            dispatcher: Arc::new(Dispatcher::new(options.group_id.clone(), offset_store)),
            options,
            serializer,
            client: Arc::new(client),
            partition_ids: Mutex::new(None),
            partition_clients: Mutex::new(HashMap::new()),
            consumer_state: Mutex::new(ConsumerState::default()),
            stop_tx,
            stopped: AtomicBool::new(false),
        })
    }

    pub fn topic(&self) -> String {
        self.options.topic_for::<BC>()
    }

    pub fn options(&self) -> &KafkaEventBusOptions {
        &self.options
    }

    /// Starts one direct fetch loop per partition currently advertised by Kafka.
    /// There is deliberately no group join or partition assignment.
    pub async fn start_consuming(&self) -> Result<(), EventBusError> {
        self.ensure_running()?;
        let mut state = self.consumer_state.lock().await;
        if state.started {
            return Ok(());
        }

        let topic = self.topic();
        let partitions = self.discover_partitions().await?;
        let mut clients = Vec::with_capacity(partitions.len());
        for partition in partitions {
            clients.push(self.partition_client(partition).await?);
        }

        let mut tasks = Vec::with_capacity(clients.len());
        for client in clients {
            let dispatcher = Arc::clone(&self.dispatcher);
            let serializer = self.serializer.clone();
            let stop = self.stop_tx.subscribe();
            let auto_offset_reset = self.options.auto_offset_reset;
            let task_topic = topic.clone();
            tasks.push(tokio::spawn(async move {
                let result = consume_partition(
                    client,
                    auto_offset_reset,
                    dispatcher,
                    serializer,
                    stop,
                )
                .await;
                if let Err(error) = &result {
                    tracing::error!(topic = %task_topic, error = %error, "Kafka consumer loop stopped");
                }
                result
            }));
        }
        state.tasks = tasks;
        state.started = true;
        tracing::info!(topic = %topic, "Started direct Kafka partition consumers");
        Ok(())
    }

    /// Stops fetch loops, awaits the in-flight durable dispatch, and drains all
    /// spawned projection handlers. Subsequent publish/subscribe calls fail.
    pub async fn shutdown(&self) -> Result<(), EventBusError> {
        self.stopped.store(true, Ordering::Release);
        self.stop_tx.send_replace(true);
        let tasks = {
            let mut state = self.consumer_state.lock().await;
            state.started = false;
            std::mem::take(&mut state.tasks)
        };

        let mut first_error = None;
        for task in tasks {
            match task.await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => remember_first_error(&mut first_error, error),
                Err(error) => remember_first_error(
                    &mut first_error,
                    EventBusError::Failure(format!("Kafka consumer task failed: {error}")),
                ),
            }
        }
        self.dispatcher.wait_for_idle().await;
        first_error.map_or(Ok(()), Err)
    }

    fn ensure_running(&self) -> Result<(), EventBusError> {
        if self.stopped.load(Ordering::Acquire) {
            Err(EventBusError::Failure(
                "Kafka event bus has been shut down".to_owned(),
            ))
        } else {
            Ok(())
        }
    }

    async fn discover_partitions(&self) -> Result<Vec<i32>, EventBusError> {
        let mut cached = self.partition_ids.lock().await;
        if let Some(partitions) = cached.as_ref() {
            return Ok(partitions.clone());
        }
        let topic = self.topic();
        let topics = self
            .client
            .list_topics()
            .await
            .map_err(|error| kafka_error("list Kafka topics", error))?;
        let partitions = topics
            .into_iter()
            .find(|candidate| candidate.name == topic)
            .map(|topic| topic.partitions.into_iter().collect::<Vec<_>>())
            .ok_or_else(|| {
                EventBusError::Failure(format!(
                    "Kafka topic '{topic}' does not exist; provision it before use"
                ))
            })?;
        let partitions = crate::options::select_partitions(
            &partitions,
            self.options.assigned_partitions.as_deref(),
        )?;
        if partitions.is_empty() {
            return Err(EventBusError::Failure(format!(
                "Kafka topic '{topic}' has no partitions"
            )));
        }
        *cached = Some(partitions.clone());
        Ok(partitions)
    }

    async fn partition_client(
        &self,
        partition: i32,
    ) -> Result<Arc<PartitionClient>, EventBusError> {
        let mut clients = self.partition_clients.lock().await;
        if let Some(client) = clients.get(&partition) {
            return Ok(Arc::clone(client));
        }
        let client = self
            .client
            .partition_client(self.topic(), partition, UnknownTopicHandling::Retry)
            .await
            .map_err(|error| kafka_error("create Kafka partition client", error))?;
        let client = Arc::new(client);
        clients.insert(partition, Arc::clone(&client));
        Ok(client)
    }
}

impl<BC: BoundedContext> Drop for KafkaEventBus<BC> {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.stop_tx.send_replace(true);
        // Drop cannot await. Consumers observe the watch signal; already spawned
        // Tokio projections may finish detached. Use shutdown() to drain them.
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusProducer<BC> for KafkaEventBus<BC> {
    async fn publish(&self, event: DomainEventData<BC>) -> Result<(), EventBusError> {
        self.ensure_running()?;
        let envelope = DomainEventEnvelope::from_event(&event, &self.serializer)
            .map_err(|error| EventBusError::Failure(error.to_string()))?;
        let key = event.command.correlation_token.to_string();
        let json = envelope
            .to_json()
            .map_err(|error| EventBusError::Failure(error.to_string()))?;
        let partitions = self.discover_partitions().await?;
        let partition = partition_for_key(key.as_bytes(), &partitions);
        let client = self.partition_client(partition).await?;
        let record = Record {
            key: Some(key.into_bytes()),
            value: Some(json.into_bytes()),
            headers: Default::default(),
            timestamp: envelope.created_at,
        };

        // rskafka's produce request uses acks=-1. Awaiting this call therefore
        // awaits the broker response for all in-sync replicas, not a local queue.
        let offsets = client
            .produce(vec![record], Compression::NoCompression)
            .await
            .map_err(|error| kafka_error("publish domain event", error))?;
        let offset = match offsets.as_slice() {
            [offset] => *offset,
            _ => {
                return Err(EventBusError::Failure(format!(
                    "Kafka returned {} offsets for one published event",
                    offsets.len()
                )))
            }
        };
        tracing::debug!(topic = %self.topic(), partition, offset, "Published domain event");
        Ok(())
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusConsumer<BC> for KafkaEventBus<BC> {
    async fn subscribe(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError> {
        self.ensure_running()?;
        self.dispatcher.add_handler(handler)
    }
}

pub(crate) struct Dispatcher<BC: BoundedContext> {
    group_id: String,
    offset_store: Arc<dyn KafkaOffsetStore>,
    handlers: RwLock<Vec<Arc<dyn AsyncDomainEventHandler<BC>>>>,
    projection_tasks: Mutex<JoinSet<()>>,
}

impl<BC: BoundedContext> Dispatcher<BC> {
    pub(crate) fn new(group_id: String, offset_store: Arc<dyn KafkaOffsetStore>) -> Self {
        Self {
            group_id,
            offset_store,
            handlers: RwLock::new(Vec::new()),
            projection_tasks: Mutex::new(JoinSet::new()),
        }
    }

    pub(crate) fn add_handler(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError> {
        self.handlers
            .write()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .push(handler);
        Ok(())
    }

    async fn load_offset(&self, topic: &str, partition: i32) -> Result<Option<i64>, EventBusError> {
        self.offset_store
            .load(&self.group_id, topic, partition)
            .await
    }

    /// Durable dispatch and offset commit are sequential. Projections are only
    /// spawned after the commit and cannot move the consumed position forward.
    pub(crate) async fn dispatch(
        &self,
        event: DomainEventData<BC>,
        topic: &str,
        partition: i32,
        offset: i64,
    ) -> Result<(), EventBusError> {
        let handlers = self
            .handlers
            .read()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .clone();
        let (durable, projections): (Vec<_>, Vec<_>) = handlers
            .into_iter()
            .partition(|handler| handler.role() == EventHandlerRole::Durable);
        let event = Arc::new(event);

        for handler in durable {
            handler.handle(Arc::clone(&event)).await.map_err(|error| {
                EventBusError::Failure(format!("durable event handler failed: {error}"))
            })?;
        }

        let next_offset = offset.checked_add(1).ok_or_else(|| {
            EventBusError::Failure("Kafka offset overflow while committing event".to_owned())
        })?;
        self.offset_store
            .commit(&self.group_id, topic, partition, next_offset)
            .await?;

        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.try_join_next() {
            log_projection_task_result(result);
        }
        for handler in projections {
            let event = Arc::clone(&event);
            tasks.spawn(async move {
                if let Err(error) = handler.handle(Arc::clone(&event)).await {
                    tracing::error!(
                        event_id = %event.id,
                        error = %error,
                        "Projection event handler failed"
                    );
                }
            });
        }
        Ok(())
    }

    pub(crate) async fn wait_for_idle(&self) {
        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.join_next().await {
            log_projection_task_result(result);
        }
    }
}

async fn consume_partition<BC: BoundedContext>(
    client: Arc<PartitionClient>,
    auto_offset_reset: AutoOffsetReset,
    dispatcher: Arc<Dispatcher<BC>>,
    serializer: JsonEnvelopeValueObjectSerializer,
    mut stop: watch::Receiver<bool>,
) -> Result<(), EventBusError> {
    let topic = client.topic().to_owned();
    let partition = client.partition();
    let initial_offset = async {
        match dispatcher.load_offset(&topic, partition).await? {
            Some(offset) if offset >= 0 => Ok(offset),
            Some(offset) => Err(EventBusError::Failure(format!(
                "offset store returned negative offset {offset} for {topic}/{partition}"
            ))),
            None => {
                let at = match auto_offset_reset {
                    AutoOffsetReset::Earliest => OffsetAt::Earliest,
                    AutoOffsetReset::Latest => OffsetAt::Latest,
                };
                client
                    .get_offset(at)
                    .await
                    .map_err(|error| kafka_error("resolve initial Kafka offset", error))
            }
        }
    };
    let mut next_offset = tokio::select! {
        biased;
        _ = stop.changed() => return Ok(()),
        result = initial_offset => result?,
    };

    loop {
        if *stop.borrow() {
            return Ok(());
        }
        let fetched = tokio::select! {
            biased;
            _ = stop.changed() => return Ok(()),
            result = client.fetch_records(
                next_offset,
                FETCH_MIN_BYTES..FETCH_MAX_BYTES,
                FETCH_MAX_WAIT_MS,
            ) => result.map_err(|error| kafka_error("fetch Kafka domain events", error))?,
        };

        let mut records = fetched.0;
        records.sort_by_key(|record| record.offset);
        for record in records {
            if *stop.borrow() {
                return Ok(());
            }
            let value = record.record.value.ok_or_else(|| {
                EventBusError::Failure(format!(
                    "Kafka tombstone at {topic}/{partition}/{} is not a domain event",
                    record.offset
                ))
            })?;
            let json = String::from_utf8(value).map_err(|error| {
                EventBusError::Failure(format!(
                    "Kafka event at {topic}/{partition}/{} is not UTF-8: {error}",
                    record.offset
                ))
            })?;
            let envelope = DomainEventEnvelope::from_json(&json).map_err(|error| {
                EventBusError::Failure(format!(
                    "cannot decode Kafka event at {topic}/{partition}/{}: {error}",
                    record.offset
                ))
            })?;
            let event = envelope.to_event::<BC>(&serializer).map_err(|error| {
                EventBusError::Failure(format!(
                    "cannot map Kafka event at {topic}/{partition}/{}: {error}",
                    record.offset
                ))
            })?;
            dispatcher
                .dispatch(event, &topic, partition, record.offset)
                .await?;
            // Advance the fetch cursor only after dispatch (and its offset-store
            // commit) succeeds. rskafka itself performs no broker commit.
            next_offset = record
                .offset
                .checked_add(1)
                .ok_or_else(|| EventBusError::Failure("Kafka fetch offset overflow".to_owned()))?;
        }
    }
}

fn remember_first_error(slot: &mut Option<EventBusError>, error: EventBusError) {
    if slot.is_none() {
        *slot = Some(error);
    }
}

fn log_projection_task_result(result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        tracing::error!(error = %error, "Projection task failed");
    }
}

fn kafka_error(context: &str, error: impl std::fmt::Display) -> EventBusError {
    EventBusError::Failure(format!("{context}: {error}"))
}

/// Kafka's Java-compatible murmur2 partition selection for non-null keys.
fn partition_for_key(key: &[u8], partitions: &[i32]) -> i32 {
    let index = (murmur2(key) & 0x7fff_ffff) as usize % partitions.len();
    partitions[index]
}

fn murmur2(data: &[u8]) -> u32 {
    const SEED: u32 = 0x9747_b28c;
    const M: u32 = 0x5bd1_e995;

    let mut hash = SEED ^ data.len() as u32;
    let mut chunks = data.chunks_exact(4);
    for chunk in &mut chunks {
        let mut value = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        value = value.wrapping_mul(M);
        value ^= value >> 24;
        value = value.wrapping_mul(M);
        hash = hash.wrapping_mul(M);
        hash ^= value;
    }
    let remainder = chunks.remainder();
    if remainder.len() == 3 {
        hash ^= (remainder[2] as u32) << 16;
    }
    if remainder.len() >= 2 {
        hash ^= (remainder[1] as u32) << 8;
    }
    if !remainder.is_empty() {
        hash ^= remainder[0] as u32;
        hash = hash.wrapping_mul(M);
    }
    hash ^= hash >> 13;
    hash = hash.wrapping_mul(M);
    hash ^ (hash >> 15)
}

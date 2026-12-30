//! Messages' durable outbound notification journal (ADR-001).
//!
//! This is not a transport or the domain Event Store. Live append follows a
//! durable domain commit; recovery replays the same translation without clearing
//! journal rows or changing existing SSE cursors.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use tokio::sync::{mpsc, watch};

use async_trait::async_trait;
use dtf_commandrepo_postgres::{
    DomainEventEntry, EventProjector, PostgresEventStore, PostgresRebuildService,
};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    DomainEventData, JsonEnvelopeValueObjectSerializer, RebuildService, RepositoryError,
};
use messages_domain::{Chat, DomainOperationResult, MessageAddressee, MessageRoot};
use messages_internal_contracts::deterministic_id;
use serde::{Deserialize, Serialize};
use sqlx::{types::Json, PgPool};
use uuid::Uuid;

const SEND_MESSAGE: &str = "SendMessage";
const MAX_READ_LIMIT: u32 = 1_000;

// The two-key lock space is distinct from the DTF Event Store's bigint locks.
const JOURNAL_LOCK_NAMESPACE: i32 = i32::from_be_bytes(*b"ILOG");
const JOURNAL_LOCK_MESSAGES: i32 = i32::from_be_bytes(*b"MSGS");

/// The `chat.message-addressed.v1` pointer, with no text or domain VOs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddressedIntegrationEvent {
    #[serde(alias = "EventId")]
    pub event_id: Uuid,
    #[serde(alias = "EventType")]
    pub event_type: String,
    #[serde(alias = "OccurredAt")]
    pub occurred_at: i64,
    #[serde(alias = "Version")]
    pub version: i64,
    #[serde(alias = "Product")]
    pub product: String,
    #[serde(alias = "MessageId")]
    pub message_id: Uuid,
    #[serde(alias = "From")]
    pub from: String,
    #[serde(alias = "To")]
    pub to: String,
    #[serde(alias = "CorrelationId")]
    pub correlation_id: Option<Uuid>,
}

impl AddressedIntegrationEvent {
    pub const TYPE: &'static str = "chat.message-addressed.v1";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredIntegrationEvent {
    pub sequence: i64,
    pub payload: AddressedIntegrationEvent,
}

#[derive(Debug, Clone, Copy)]
pub struct IntegrationEventEntry {
    pub id: Uuid,
}

struct SubscriptionSender {
    events: mpsc::Sender<IntegrationEventEntry>,
    done: watch::Sender<bool>,
}

/// Bounded in-process integration hub matching the legacy 256-slot slow subscriber contract.
#[derive(Clone, Default)]
pub struct IntegrationEventHub {
    subscriptions: Arc<Mutex<HashMap<Uuid, SubscriptionSender>>>,
}

pub struct IntegrationSubscription {
    pub id: Uuid,
    pub receiver: mpsc::Receiver<IntegrationEventEntry>,
    pub completion: watch::Receiver<bool>,
}

impl IntegrationEventHub {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> IntegrationSubscription {
        let id = Uuid::new_v4();
        let (events, receiver) = mpsc::channel(256);
        let (done, completion) = watch::channel(false);
        self.subscriptions
            .lock()
            .expect("integration hub lock")
            .insert(id, SubscriptionSender { events, done });
        IntegrationSubscription {
            id,
            receiver,
            completion,
        }
    }

    pub fn publish(&self, entry: IntegrationEventEntry) {
        for subscription in self
            .subscriptions
            .lock()
            .expect("integration hub lock")
            .values()
        {
            if subscription.events.try_send(entry).is_err() {
                subscription.done.send_replace(true);
            }
        }
    }

    pub fn unsubscribe(&self, id: Uuid) {
        if let Some(subscription) = self
            .subscriptions
            .lock()
            .expect("integration hub lock")
            .remove(&id)
        {
            subscription.done.send_replace(true);
        }
    }
}

/// The journal lives in the Messages read database and is independent of the
/// materialized-view projector. All writes (live and recovery) use this adapter.
#[derive(Clone)]
pub struct IntegrationEventLog {
    pool: PgPool,
}

impl IntegrationEventLog {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Adds the publication pointers for a committed domain event. Retries keep
    /// both the event IDs and the previously assigned journal positions.
    pub async fn append(&self, event: &DomainEventData<Chat>) -> Result<(), RepositoryError> {
        self.append_pointers(translate(event)).await
    }

    /// Backfills missing pointers from the context-scoped DTF Event Store in
    /// keyset-paged order. Returns the number of domain entries visited by
    /// Rebuild, not the number of pointers inserted. Repeatable while live
    /// writes run: no command-stream cursor is retained between passes.
    pub async fn recover(&self, store: PostgresEventStore<Chat>) -> Result<u64, RepositoryError> {
        let projector = JournalRecovery {
            log: self.clone(),
            serializer: store.serializer().clone(),
        };
        PostgresRebuildService::new(store, Arc::new(projector))
            .rebuild_all()
            .await
    }

    /// Looks up a public event ID in the journal's global sequence space.
    pub async fn sequence_at(&self, id: Uuid) -> Result<Option<i64>, RepositoryError> {
        sqlx::query_scalar(
            r#"SELECT "Sequence" FROM "ReadModel"."integration_events" WHERE "Id" = $1"#,
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("resolve integration event cursor", error))
    }

    /// The latest committed position (zero if empty). For subscribers which
    /// intentionally start *without* replay; a running reader advances only to
    /// positions returned by `read_after`.
    pub async fn latest_sequence(&self) -> Result<i64, RepositoryError> {
        sqlx::query_scalar(
            r#"SELECT COALESCE(MAX("Sequence"), 0) FROM "ReadModel"."integration_events""#,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load latest integration event position", error))
    }

    /// Reads a bounded page in ascending journal order. Subscription product is
    /// the sender's stamp, not the product embedded in the recipient address.
    pub async fn read_after(
        &self,
        product: &str,
        sequence: i64,
        limit: u32,
    ) -> Result<Vec<StoredIntegrationEvent>, RepositoryError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        // Match both our wire-format JSON and legacy .NET JSONB property names.
        let rows = sqlx::query_as::<_, (i64, Json<AddressedIntegrationEvent>)>(
            r#"SELECT "Sequence", "Payload" FROM "ReadModel"."integration_events"
               WHERE "Sequence" > $2 AND COALESCE("Payload"->>'product', "Payload"->>'Product') = $1
               ORDER BY "Sequence" ASC LIMIT $3"#,
        )
        .bind(product)
        .bind(sequence)
        .bind(i64::from(limit.min(MAX_READ_LIMIT)))
        .fetch_all(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("read integration event page", error))?;
        Ok(rows
            .into_iter()
            .map(|(sequence, Json(payload))| StoredIntegrationEvent { sequence, payload })
            .collect())
    }

    async fn append_pointers(
        &self,
        pointers: Vec<AddressedIntegrationEvent>,
    ) -> Result<(), RepositoryError> {
        if pointers.is_empty() {
            return Ok(());
        }
        let (ids, payloads): (Vec<_>, Vec<_>) = pointers
            .into_iter()
            .map(|pointer| (pointer.event_id, Json(pointer)))
            .unzip();
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| map_sqlx_error("begin integration event append", error))?;

        // The baseline identity sequence has CACHE 1. Its values are allocated
        // while this transaction owns the shared journal lock, which stays held
        // through commit. A later *visible* position cannot overtake the commit
        // of a lower position, even across pools/processes using this adapter.
        // Aborted transactions may leave gaps; cursors compare positions, not
        // counts. Do not mix concurrent external writers that skip this lock.
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(JOURNAL_LOCK_NAMESPACE)
            .bind(JOURNAL_LOCK_MESSAGES)
            .execute(&mut *transaction)
            .await
            .map_err(|error| map_sqlx_error("lock integration event journal", error))?;

        // One bulk statement, independent of recipient count in bind slots.
        // Avoid allocating identity values for retries already in the journal;
        // the primary key remains the final idempotency guard.
        sqlx::query(
            r#"INSERT INTO "ReadModel"."integration_events" ("Id", "Payload")
               SELECT input.id, input.payload
               FROM unnest($1::uuid[], $2::jsonb[]) WITH ORDINALITY AS input(id, payload, position)
               WHERE NOT EXISTS (
                   SELECT 1 FROM "ReadModel"."integration_events" saved WHERE saved."Id" = input.id
               )
               ORDER BY input.position
               ON CONFLICT ("Id") DO NOTHING"#,
        )
        .bind(ids)
        .bind(payloads)
        .execute(&mut *transaction)
        .await
        .map_err(|error| map_sqlx_error("insert integration events", error))?;
        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit integration event append", error))
    }

    async fn backfill(
        &self,
        pointers: Vec<AddressedIntegrationEvent>,
    ) -> Result<(), RepositoryError> {
        if pointers.is_empty() {
            return Ok(());
        }
        // Most entries have already been published. Skip the writer lock for
        // those entries; a missing pointer is checked again inside the append.
        let ids = pointers
            .iter()
            .map(|pointer| pointer.event_id)
            .collect::<Vec<_>>();
        let missing: bool = sqlx::query_scalar(
            r#"SELECT EXISTS (
                   SELECT 1 FROM unnest($1::uuid[]) AS candidates(id)
                   WHERE NOT EXISTS (
                       SELECT 1 FROM "ReadModel"."integration_events" saved WHERE saved."Id" = candidates.id
                   )
               )"#,
        )
        .bind(ids)
        .fetch_one(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("find missing integration events", error))?;
        if missing {
            self.append_pointers(pointers).await?;
        }
        Ok(())
    }
}

struct JournalRecovery {
    log: IntegrationEventLog,
    serializer: JsonEnvelopeValueObjectSerializer,
}

#[async_trait]
impl EventProjector for JournalRecovery {
    async fn project(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError> {
        if entry.command_name != SEND_MESSAGE {
            return Ok(());
        }
        match entry.to_event::<Chat>(&self.serializer) {
            Ok(event) => self.log.backfill(translate(&event)).await,
            Err(_) => {
                // As in .NET, an unsupported legacy envelope does not prevent
                // repairing the journal for later valid messages.
                tracing::warn!(message_id = %entry.id, version = entry.version, "Skipping incompatible notification source entry");
                Ok(())
            }
        }
    }
}

fn translate(event: &DomainEventData<Chat>) -> Vec<AddressedIntegrationEvent> {
    if event.command.command_name != SEND_MESSAGE
        || event.result == DomainOperationResult::Exception
    {
        return Vec::new();
    }
    let (Some(root), Some(addressee)) = (
        event
            .changed_value_objects
            .get("Root")
            .and_then(|value| value.downcast_ref::<MessageRoot>()),
        event
            .changed_value_objects
            .get("To")
            .and_then(|value| value.downcast_ref::<MessageAddressee>()),
    ) else {
        return Vec::new();
    };
    let recipients = addressee.materialize(&root.product);
    let message_id = event.id.simple().to_string();
    let mut addressed = HashSet::with_capacity(recipients.len());
    recipients
        .iter()
        .filter(|recipient| addressed.insert((recipient.product.as_str(), recipient.role.as_str())))
        .map(|recipient| AddressedIntegrationEvent {
            event_id: deterministic_id(&[
                AddressedIntegrationEvent::TYPE,
                &message_id,
                &recipient.product,
                &recipient.role,
            ]),
            event_type: AddressedIntegrationEvent::TYPE.to_owned(),
            occurred_at: event.command.version,
            version: event.command.version,
            product: root.product.clone(),
            message_id: event.id,
            from: root.role.clone(),
            // Clone of .NET runtime's ALL@product sentinel, not approval of
            // full BC-Messages/07 parity: the canvas requires concrete roles.
            to: MessageAddressee::format(recipient),
            correlation_id: Some(event.command.correlation_token),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use dtf_seedworks::CommandToAggregate;
    use messages_domain::{Aggregate, ChatAggregate, ChatAnemicModel};

    use super::*;

    const FIRST: &str = concat!(
        r#"{"eventId":"053fb4b1-2050-23c4-010e-ba4edfec737a","eventType":"chat.message-addressed.v1","occurredAt":1000,"version":1000,"product":"Chat","#,
        r#""messageId":"11112222-3333-4444-8555-666677778888","from":"@BE","to":"@DO@Chat","correlationId":"aabbccdd-eeff-4111-8222-334455667788"}"#,
    );
    const SECOND: &str = concat!(
        r#"{"eventId":"b48cd91a-c2d7-c921-61ae-e641c77209c5","eventType":"chat.message-addressed.v1","occurredAt":1000,"version":1000,"product":"Chat","#,
        r#""messageId":"11112222-3333-4444-8555-666677778888","from":"@BE","to":"@TE@XDiary","correlationId":"aabbccdd-eeff-4111-8222-334455667788"}"#,
    );

    fn committed_send(to: &str) -> DomainEventData<Chat> {
        let id = Uuid::parse_str("11112222-3333-4444-8555-666677778888").unwrap();
        let correlation = Uuid::parse_str("aabbccdd-eeff-4111-8222-334455667788").unwrap();
        Aggregate::create_instance(ChatAnemicModel::default_empty(id))
            .send_message(
                &CommandToAggregate::commit(correlation, SEND_MESSAGE, "@BE", 1_000),
                "Chat",
                "@BE",
                to,
                "body not present in the integration payload",
                None,
                None,
                None,
            )
            .try_event()
            .unwrap()
    }

    #[test]
    fn explicit_recipients_match_dotnet_factory_and_web_json_golden() {
        // IDs from the .NET factory's UTF-8/MD5/Guid(byte[]) algorithm.
        let event = committed_send("@DO + @TE@XDiary");
        let pointers = translate(&event);
        assert_eq!(pointers.len(), 2);
        let repeated = translate(&event);
        assert_eq!(
            pointers
                .iter()
                .map(|item| item.event_id)
                .collect::<Vec<_>>(),
            repeated
                .iter()
                .map(|item| item.event_id)
                .collect::<Vec<_>>()
        );
        assert!(pointers.iter().all(|item| item.version == 1_000));
        assert_eq!(serde_json::to_string(&pointers[0]).unwrap(), FIRST);
        assert_eq!(serde_json::to_string(&pointers[1]).unwrap(), SECOND);
        for pointer in &pointers {
            let json = serde_json::to_string(pointer).unwrap();
            assert!(!json.contains("\"text\""));
            assert!(!json.contains("attachments"));
            assert!(!json.contains("extendedFields"));
        }
        let serializer = messages_domain_services::chat_value_object_serializer();
        let saved = DomainEventEntry::from_event(&event, &serializer).unwrap();
        let restored = saved.to_event::<Chat>(&serializer).unwrap();
        assert_eq!(translate(&restored), pointers);
    }

    #[test]
    fn clones_runtime_broadcast_but_does_not_expand_roles() {
        let event = committed_send("ALL@XDiary");
        let pointers = translate(&event);
        assert_eq!(pointers.len(), 1);
        assert_eq!(
            pointers[0].event_id.to_string(),
            "fb3b9e3f-895a-7ab0-e316-abdbe7b57338"
        );
        assert_eq!(pointers[0].product, "Chat");
        assert_eq!(pointers[0].to, "ALL@XDiary");
    }

    #[test]
    fn does_not_publish_other_commands_or_exceptions() {
        let mut event = committed_send("@DO");
        event.result = DomainOperationResult::Exception;
        assert!(translate(&event).is_empty());
        event.result = DomainOperationResult::Success;
        event.command.command_name = "AddAttachment".to_owned();
        assert!(translate(&event).is_empty());
    }

    #[tokio::test]
    async fn slow_subscriber_closes_after_256_entries() {
        let hub = IntegrationEventHub::new();
        let mut subscription = hub.subscribe();
        for _ in 0..300 {
            hub.publish(IntegrationEventEntry { id: Uuid::new_v4() });
        }
        assert_eq!(subscription.receiver.len(), 256);
        while subscription.receiver.try_recv().is_ok() {}
        assert!(*subscription.completion.borrow());
        hub.unsubscribe(subscription.id);
    }
}

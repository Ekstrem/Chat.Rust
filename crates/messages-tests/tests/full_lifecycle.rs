use std::sync::Arc;

use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{AnemicModelRepository, EventBus, EventBusConsumer, RebuildService};
use messages_application::{
    AddAttachmentCommand, ChatCommands, ChatQueries, ChatQueryRepository, ReadMessageCommand,
    SearchQuery, SendMessageCommand,
};
use messages_domain::{Chat, ChatAnemicModel};
use messages_domain_services::AggregateProvider;
use messages_storage::{InMemoryChatStore, MessageEventHandler, MessageEventStoreHandler};
use uuid::Uuid;

struct Harness {
    store: Arc<InMemoryChatStore>,
    bus: Arc<InMemoryEventBus<Chat>>,
    commands: ChatCommands,
    queries: ChatQueries,
}

impl Harness {
    async fn new() -> Self {
        let store = Arc::new(InMemoryChatStore::new());
        let bus = Arc::new(InMemoryEventBus::new());
        bus.subscribe(Arc::new(MessageEventStoreHandler::new(store.clone())))
            .await
            .unwrap();
        bus.subscribe(Arc::new(MessageEventHandler::new(store.clone())))
            .await
            .unwrap();

        let repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>> = store.clone();
        let event_bus: Arc<dyn EventBus<Chat>> = bus.clone();
        let provider = Arc::new(AggregateProvider::new(repository.clone(), event_bus));
        let query_repository: Arc<dyn ChatQueryRepository> = store.clone();
        Self {
            store,
            bus,
            commands: ChatCommands::new(provider, repository),
            queries: ChatQueries::new(query_repository),
        }
    }

    fn send(&self, correlation_token: Uuid, text: &str) -> SendMessageCommand {
        SendMessageCommand {
            correlation_token,
            product: "Chat".to_owned(),
            role: "@BE".to_owned(),
            to: "@DO".to_owned(),
            text: text.to_owned(),
            attachments: None,
            reply_to: None,
            extended_fields: None,
        }
    }
}

#[tokio::test]
async fn command_event_projection_query_and_rebuild_are_consistent() {
    let harness = Harness::new().await;
    let send = harness
        .commands
        .send_message(harness.send(Uuid::new_v4(), "hello"))
        .await
        .unwrap();
    assert!(send.success);
    harness.bus.wait_for_idle().await;

    let inbox = harness
        .queries
        .read_inbox("@DO", Some("Chat"))
        .await
        .unwrap();
    assert_eq!(inbox.messages.len(), 1);
    assert_eq!(inbox.messages[0].text, "hello");
    assert_eq!(inbox.read_up_to, inbox.store_version);
    assert!(harness
        .queries
        .read_inbox("@DO", Some("Chat"))
        .await
        .unwrap()
        .messages
        .is_empty());

    let attachment_id = Uuid::new_v4();
    let added = harness
        .commands
        .add_attachment(AddAttachmentCommand {
            correlation_token: Uuid::new_v4(),
            message_id: send.message_id,
            attachment_id,
            role: "@BE".to_owned(),
        })
        .await
        .unwrap();
    assert!(added.success);
    let read = harness
        .commands
        .read_message(ReadMessageCommand {
            correlation_token: Uuid::new_v4(),
            message_id: send.message_id,
            addressee: "@DO".to_owned(),
        })
        .await
        .unwrap();
    assert!(read.success);
    harness.bus.wait_for_idle().await;
    assert_eq!(harness.store.event_count(), 3);

    let found = harness
        .queries
        .search(&SearchQuery {
            text: Some("hell".to_owned()),
            to: Some("@DO@Chat".to_owned()),
            limit: 100,
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].attachments, vec![attachment_id]);
    assert_eq!(found[0].read_receipts.len(), 1);
    assert!(harness
        .queries
        .read_cursor("@DO", "Chat")
        .await
        .unwrap()
        .last_read_at
        .is_some());

    let before = harness.queries.recent(0, 200, Some("Chat")).await.unwrap();
    dtf_testing::verify_rebuild_equivalence(async { before }, async {
        assert_eq!(harness.store.rebuild_all().await.unwrap(), 3);
        harness.queries.recent(0, 200, Some("Chat")).await.unwrap()
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn correlation_token_makes_send_idempotent() {
    let harness = Harness::new().await;
    let token = Uuid::new_v4();
    let first = harness
        .commands
        .send_message(harness.send(token, "once"))
        .await
        .unwrap();
    let second = harness
        .commands
        .send_message(harness.send(token, "once"))
        .await
        .unwrap();
    harness.bus.wait_for_idle().await;
    assert_eq!(first.message_id, second.message_id);
    assert_eq!(harness.store.event_count(), 1);
}

#[tokio::test]
async fn attachment_and_read_retries_are_idempotent() {
    let harness = Harness::new().await;
    let sent = harness
        .commands
        .send_message(harness.send(Uuid::new_v4(), "hello"))
        .await
        .unwrap();
    assert!(sent.success);
    assert!(sent.reasons.is_empty());
    let attachment_token = Uuid::new_v4();
    let attachment = AddAttachmentCommand {
        correlation_token: attachment_token,
        message_id: sent.message_id,
        attachment_id: Uuid::new_v4(),
        role: "@BE".to_owned(),
    };
    let first = harness
        .commands
        .add_attachment(attachment.clone())
        .await
        .unwrap();
    let second = harness.commands.add_attachment(attachment).await.unwrap();
    assert!(first.success && second.success);
    assert_eq!(first.message_id, sent.message_id);
    assert_eq!(first.message_id, second.message_id);
    assert_eq!(harness.store.correlation_event_count(attachment_token), 1);
    let read_token = Uuid::new_v4();
    let read = ReadMessageCommand {
        correlation_token: read_token,
        message_id: sent.message_id,
        addressee: "@DO".to_owned(),
    };
    let first = harness.commands.read_message(read.clone()).await.unwrap();
    let second = harness.commands.read_message(read).await.unwrap();
    assert!(first.success && second.success);
    assert_eq!(first.message_id, sent.message_id);
    assert_eq!(first.message_id, second.message_id);
    assert_eq!(harness.store.correlation_event_count(read_token), 1);
    harness.bus.wait_for_idle().await;
    assert_eq!(harness.store.event_count(), 3);
}

#[tokio::test(flavor = "current_thread")]
async fn concurrent_retries_acknowledge_one_persisted_and_projected_message() {
    let harness = Harness::new().await;
    let token = Uuid::new_v4();
    let request = harness.send(token, "concurrent retry");
    // Both command futures reach completion.wait() before the spawned publishers
    // run on this current-thread executor, so both correlation lookups miss.
    let (left, right) = tokio::join!(
        harness.commands.send_message(request.clone()),
        harness.commands.send_message(request),
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    assert!(left.success && right.success);
    assert_eq!(harness.store.event_count(), 1);
    assert_eq!(left.message_id, right.message_id);
    let persisted = harness
        .store
        .get_by_correlation_token(token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.id, left.message_id);

    harness.bus.wait_for_idle().await;
    let recent = harness.queries.recent(0, 200, Some("Chat")).await.unwrap();
    assert_eq!(recent.messages.len(), 1);
    assert_eq!(recent.messages[0].message_id, left.message_id);
}

#[tokio::test]
async fn invalid_command_and_missing_message_have_uniform_results() {
    let harness = Harness::new().await;
    let invalid = harness
        .commands
        .send_message(harness.send(Uuid::new_v4(), " "))
        .await
        .unwrap();
    assert!(!invalid.success);
    assert_eq!(harness.store.event_count(), 0);

    let missing = harness
        .commands
        .add_attachment(AddAttachmentCommand {
            correlation_token: Uuid::new_v4(),
            message_id: Uuid::new_v4(),
            attachment_id: Uuid::new_v4(),
            role: "@BE".to_owned(),
        })
        .await
        .unwrap();
    assert!(missing.is_not_found);
    assert_eq!(harness.store.event_count(), 0);
}

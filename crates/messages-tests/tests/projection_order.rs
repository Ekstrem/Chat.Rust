use std::sync::Arc;

use dtf_seedworks::{AsyncDomainEventHandler, CommandToAggregate, DomainEventData, RebuildService};
use messages_application::{ChatQueryRepository, SearchQuery};
use messages_domain::{Aggregate, Chat, ChatAggregate, ChatAnemicModel};
use messages_internal_contracts::{InboxRowReadModel, LastReadReadModel, MessageReadModel};
use messages_storage::{
    InMemoryChatStore, MessageEventHandler, MessageEventStoreHandler, PostgresChatStore,
};
use uuid::Uuid;

#[tokio::test]
async fn in_memory_out_of_order_projection_matches_clean_rebuild() {
    let store = Arc::new(InMemoryChatStore::new());
    let fixture = MessageFixture::new();
    let projection = MessageEventHandler::new(store.clone());
    fixture
        .reject_without_history(&projection, store.as_ref())
        .await;
    fixture
        .append(&MessageEventStoreHandler::new(store.clone()))
        .await;
    projection.handle(fixture.events[2].clone()).await.unwrap();
    let before = fixture.snapshot(store.as_ref()).await;
    fixture.check(&before);
    fixture.deliver_duplicates(&projection).await;
    assert_eq!(fixture.snapshot(store.as_ref()).await, before);
    assert_eq!(store.rebuild_all().await.unwrap(), 3);
    assert_eq!(fixture.snapshot(store.as_ref()).await, before);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_out_of_order_projection_matches_clean_rebuild() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit PostgreSQL projection-order test");
    let store = PostgresChatStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    let fixture = MessageFixture::new();
    let projection = store.projection_handler();
    fixture
        .reject_without_history(&projection, store.read_store())
        .await;
    fixture.append(&store.durable_handler()).await;
    projection.handle(fixture.events[2].clone()).await.unwrap();
    let before = fixture.snapshot(store.read_store()).await;
    fixture.check(&before);
    fixture.deliver_duplicates(&projection).await;
    assert_eq!(fixture.snapshot(store.read_store()).await, before);

    let race = MessageFixture::new();
    race.append(&store.durable_handler()).await;
    let (initial, tail) = tokio::join!(
        projection.handle(race.events[0].clone()),
        projection.handle(race.events[2].clone()),
    );
    initial.unwrap();
    tail.unwrap();
    let raced = race.snapshot(store.read_store()).await;
    race.check(&raced);

    assert!(store.rebuild().await.unwrap() >= 6);
    assert_eq!(fixture.snapshot(store.read_store()).await, before);
    assert_eq!(race.snapshot(store.read_store()).await, raced);
}

struct MessageFixture {
    product: String,
    attachment: Uuid,
    events: [Arc<DomainEventData<Chat>>; 3],
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    messages: Vec<MessageReadModel>,
    inbox: Vec<InboxRowReadModel>,
    cursor: Option<LastReadReadModel>,
}

impl MessageFixture {
    fn new() -> Self {
        let product = format!("RustIT{}", Uuid::new_v4().simple());
        let attachment = Uuid::new_v4();
        let command =
            |name, role, version| CommandToAggregate::commit(Uuid::new_v4(), name, role, version);
        let sent = Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
            .send_message(
                &command("SendMessage", "@BE", 10),
                &product,
                "@BE",
                "@DO",
                "notified",
                None,
                None,
                None,
            );
        let added = Aggregate::create_instance(sent.business_operation_data().model().clone())
            .add_attachment(&command("AddAttachment", "@BE", 20), attachment);
        let read = Aggregate::create_instance(added.business_operation_data().model().clone())
            .read_message(&command("ReadMessage", "@DO", 30), "@DO");
        let events = [sent, added, read].map(|result| Arc::new(result.try_event().unwrap()));
        Self {
            product,
            attachment,
            events,
        }
    }

    async fn append(&self, durable: &dyn AsyncDomainEventHandler<Chat>) {
        for event in &self.events {
            durable.handle(event.clone()).await.unwrap();
        }
    }

    async fn deliver_duplicates(&self, projection: &dyn AsyncDomainEventHandler<Chat>) {
        for event in &self.events {
            projection.handle(event.clone()).await.unwrap();
        }
    }

    async fn reject_without_history(
        &self,
        projection: &dyn AsyncDomainEventHandler<Chat>,
        store: &dyn ChatQueryRepository,
    ) {
        assert!(projection.handle(self.events[2].clone()).await.is_err());
        let empty = store
            .search_messages(&SearchQuery::default())
            .await
            .unwrap();
        assert!(!empty.iter().any(|message| message.id == self.events[2].id));
        let snapshot = self.snapshot(store).await;
        assert!(snapshot.inbox.is_empty() && snapshot.cursor.is_none());
    }

    async fn snapshot(&self, store: &dyn ChatQueryRepository) -> Snapshot {
        Snapshot {
            messages: store
                .search_messages(&SearchQuery {
                    product: Some(self.product.clone()),
                    ..Default::default()
                })
                .await
                .unwrap(),
            inbox: store
                .inbox_page("@DO", Some(&self.product), None)
                .await
                .unwrap()
                .unread,
            cursor: store.cursor("@DO", &self.product).await.unwrap(),
        }
    }

    fn check(&self, snapshot: &Snapshot) {
        assert_eq!(snapshot.messages.len(), 1);
        let message = &snapshot.messages[0];
        assert_eq!(message.id, self.events[0].id);
        assert_eq!(message.text, "notified");
        assert_eq!(message.attachments, [self.attachment]);
        assert_eq!(message.read_receipts.len(), 1);
        assert_eq!(message.version, 30);
        assert_eq!(snapshot.inbox.len(), 1);
        assert_eq!(snapshot.inbox[0].read_at, Some(30));
        assert_eq!(snapshot.cursor.as_ref().unwrap().last_read_at, Some(30));
    }
}

use std::sync::Arc;

use chat_application::{
    AddAttachmentCommand, ChatCommands, ChatQueries, ChatQueryRepository, ReadMessageCommand,
    SearchQuery, SendMessageCommand,
};
use chat_domain::{Chat, ChatAnemicModel};
use chat_domain_services::AggregateProvider;
use chat_storage::PostgresChatStore;
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{AnemicModelRepository, EventBus, EventBusConsumer};
use uuid::Uuid;

/// Explicit integration run: DTF_TEST_POSTGRES must point to a disposable database.
/// Missing/unavailable PostgreSQL is a test failure, never a silent skip.
#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_full_lifecycle_idempotency_and_rebuild() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit PostgreSQL integration run");
    let store = PostgresChatStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    let bus = Arc::new(InMemoryEventBus::<Chat>::new());
    bus.subscribe(Arc::new(store.durable_handler()))
        .await
        .unwrap();
    bus.subscribe(Arc::new(store.projection_handler()))
        .await
        .unwrap();

    let repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>> = store.repository();
    let provider = Arc::new(AggregateProvider::new(
        repository.clone(),
        bus.clone() as Arc<dyn EventBus<Chat>>,
    ));
    let queries =
        ChatQueries::new(Arc::new(store.read_store().clone()) as Arc<dyn ChatQueryRepository>);
    let commands = ChatCommands::new(provider, repository);
    let product = format!("RustIT{}", Uuid::new_v4().simple());
    let token = Uuid::new_v4();
    let request = SendMessageCommand {
        correlation_token: token,
        product: product.clone(),
        role: "@BE".to_owned(),
        to: "@DO".to_owned(),
        text: "postgres hello".to_owned(),
        attachments: None,
        reply_to: None,
        extended_fields: None,
    };
    let sent = commands.send_message(request.clone()).await.unwrap();
    assert!(sent.success);
    let retried = commands.send_message(request).await.unwrap();
    assert_eq!(retried.message_id, sent.message_id);
    assert_eq!(
        store
            .event_store()
            .load(sent.message_id)
            .await
            .unwrap()
            .len(),
        1
    );

    let attachment = Uuid::new_v4();
    commands
        .add_attachment(AddAttachmentCommand {
            correlation_token: Uuid::new_v4(),
            message_id: sent.message_id,
            attachment_id: attachment,
            role: "@BE".to_owned(),
        })
        .await
        .unwrap();
    commands
        .read_message(ReadMessageCommand {
            correlation_token: Uuid::new_v4(),
            message_id: sent.message_id,
            addressee: "@DO".to_owned(),
        })
        .await
        .unwrap();
    bus.wait_for_idle().await;

    let found = queries
        .search(&SearchQuery {
            product: Some(product.clone()),
            limit: 100,
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].attachments, vec![attachment]);
    assert_eq!(found[0].read_receipts.len(), 1);

    let before = queries.recent(0, 200, Some(&product)).await.unwrap();
    let rebuilt = store.rebuild().await.unwrap();
    assert!(rebuilt >= 3);
    let after = queries.recent(0, 200, Some(&product)).await.unwrap();
    assert_eq!(before, after);
}

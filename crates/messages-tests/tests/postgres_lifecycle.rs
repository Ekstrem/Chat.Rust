use std::sync::Arc;

use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{AnemicModelRepository, EventBus, EventBusConsumer};
use messages_application::{
    AddAttachmentCommand, ChatCommands, ChatQueries, ChatQueryRepository, ReadMessageCommand,
    SearchQuery, SendMessageCommand,
};
use messages_domain::{Chat, ChatAnemicModel};
use messages_domain_services::AggregateProvider;
use messages_storage::PostgresChatStore;
use serde_json::Value;
use sqlx::PgPool;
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
    let recipient_product = format!("{product}Recipient");
    let token = Uuid::new_v4();
    let request = SendMessageCommand {
        correlation_token: token,
        product: product.clone(),
        role: "@BE".to_owned(),
        to: format!("@DO@{recipient_product} + @TE"),
        text: "postgres hello".to_owned(),
        attachments: None,
        reply_to: None,
        extended_fields: None,
    };
    let (sent, retried) = tokio::join!(
        commands.send_message(request.clone()),
        commands.send_message(request),
    );
    let (sent, retried) = (sent.unwrap(), retried.unwrap());
    assert!(sent.success && retried.success);
    assert_eq!(retried.message_id, sent.message_id);
    bus.wait_for_idle().await;

    let inbox = queries.read_inbox("@TE", Some(&product)).await.unwrap();
    assert_eq!(inbox.messages.len(), 1);
    assert_eq!(inbox.messages[0].message_id, sent.message_id);
    assert_eq!(inbox.store_version, inbox.read_up_to);
    assert_eq!(
        store
            .event_store()
            .load(sent.message_id)
            .await
            .unwrap()
            .len(),
        1
    );
    let unique_index: bool = sqlx::query_scalar(
        "SELECT indexdef LIKE 'CREATE UNIQUE INDEX%' FROM pg_indexes WHERE schemaname='Commands' AND indexname='IX_DomainEvents_CorrelationToken'",
    )
    .fetch_one(store.read_store().pool())
    .await
    .unwrap();
    assert!(unique_index);

    let attachment = Uuid::new_v4();
    let added = commands
        .add_attachment(AddAttachmentCommand {
            correlation_token: Uuid::new_v4(),
            message_id: sent.message_id,
            attachment_id: attachment,
            role: "@BE".to_owned(),
        })
        .await
        .unwrap();
    assert!(added.success);
    bus.wait_for_idle().await;
    let read = commands
        .read_message(ReadMessageCommand {
            correlation_token: Uuid::new_v4(),
            message_id: sent.message_id,
            addressee: format!("@DO@{recipient_product}"),
        })
        .await
        .unwrap();
    assert!(read.success);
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
    assert_eq!(found[0].read_receipts[0].product, recipient_product);
    assert_eq!(found[0].read_receipts[0].role, "@DO");
    let receipt_moment = found[0].read_receipts[0].moment;
    assert_eq!(
        queries
            .read_cursor("@DO", &recipient_product)
            .await
            .unwrap()
            .last_read_at,
        Some(receipt_moment)
    );
    assert_eq!(
        queries
            .read_cursor("@TE", &product)
            .await
            .unwrap()
            .last_read_at,
        Some(inbox.read_up_to)
    );

    let before = snapshot(
        store.read_store().pool(),
        sent.message_id,
        &product,
        &recipient_product,
    )
    .await;
    assert_eq!(before.1.len(), 2);
    assert_eq!(before.2.len(), 2);
    let recipient_row = before.1.iter().find(|row| row["Role"] == "@DO").unwrap();
    assert_eq!(recipient_row["Product"], recipient_product);
    assert_eq!(recipient_row["SourceProduct"], product);
    assert_eq!(recipient_row["ReadAt"], receipt_moment);

    let mut previous_count = None;
    for _ in 0..2 {
        let count = store.rebuild().await.unwrap();
        assert!(count >= 3);
        if let Some(previous) = previous_count.replace(count) {
            assert_eq!(count, previous);
        }
        assert_eq!(
            snapshot(
                store.read_store().pool(),
                sent.message_id,
                &product,
                &recipient_product
            )
            .await,
            before,
            "incremental and clean Rebuild must yield the same messages, inbox and cursors"
        );
    }
}

async fn snapshot(
    pool: &PgPool,
    message_id: Uuid,
    source: &str,
    recipient: &str,
) -> (Value, Vec<Value>, Vec<Value>) {
    let message =
        sqlx::query_scalar(r#"SELECT to_jsonb(m) FROM "ReadModel"."messages" m WHERE m."Id" = $1"#)
            .bind(message_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let inbox = sqlx::query_scalar(
        r#"SELECT to_jsonb(i) FROM "ReadModel"."inbox" i WHERE i."MessageId" = $1 ORDER BY i."Id""#,
    )
    .bind(message_id)
    .fetch_all(pool)
    .await
    .unwrap();
    let cursors = sqlx::query_scalar(
        r#"SELECT to_jsonb(c) FROM "ReadModel"."last_read" c WHERE c."Product" IN ($1, $2) ORDER BY c."Id""#,
    )
    .bind(source)
    .bind(recipient)
    .fetch_all(pool)
    .await
    .unwrap();
    (message, inbox, cursors)
}

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use dtf_seedworks::AnemicModelRepository;
use messages_application::{ChatQueries, ChatQueryRepository, SearchQuery};
use messages_storage::PostgresChatStore;
use uuid::Uuid;

const DOTNET_VO_ENVELOPE: &str =
    include_str!("../../messages-domain-services/tests/golden/chat-vo-envelope.json");

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn dotnet_event_store_row_rehydrates_and_projects_in_rust() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit compatibility run");
    let store = PostgresChatStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    let id = Uuid::new_v4();
    let token = Uuid::new_v4();
    let version: i64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap();
    let product = format!("DotNet{}", Uuid::new_v4().simple());
    let mut envelope: serde_json::Value = serde_json::from_str(DOTNET_VO_ENVELOPE).unwrap();
    for item in envelope.as_array_mut().unwrap() {
        if item["key"] == "Root" {
            item["payload"]["product"] = serde_json::Value::String(product.clone());
        }
    }

    sqlx::query(
        r#"INSERT INTO "Commands"."DomainEvents" (
            "Id", "Version", "CorrelationToken", "BoundedContext", "CommandName",
            "SubjectName", "ChangedValueObjectsJson", "Result", "CreatedAt"
        ) VALUES ($1, $2, $3, 'Chat', 'SendMessage', '@BE', $4::jsonb, 'Success', now())"#,
    )
    .bind(id)
    .bind(version)
    .bind(token)
    .bind(envelope)
    .execute(store.event_store().pool())
    .await
    .unwrap();

    let models = store.repository().get_by_id(id).await.unwrap();
    assert_eq!(models.len(), 1);
    let model = &models[0];
    assert_eq!(model.root.product, product);
    assert_eq!(model.text.value, "Привет 😀");
    assert_eq!(model.addressee.items[0].product, "XDiary");
    assert_eq!(model.version, version);

    let events = store.event_store().load(id).await.unwrap();
    store.projection_writer().project(&events[0]).await.unwrap();
    let queries =
        ChatQueries::new(Arc::new(store.read_store().clone()) as Arc<dyn ChatQueryRepository>);
    let found = queries
        .search(&SearchQuery {
            text: Some("Привет".to_owned()),
            product: Some(product.clone()),
            limit: 100,
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, id);
    assert_eq!(found[0].to[0].role, "@LM");
}

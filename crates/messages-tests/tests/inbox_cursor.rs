use messages_application::ChatQueryRepository;
use messages_internal_contracts::{deterministic_id, LastReadReadModel};
use messages_storage::{InMemoryChatStore, PostgresChatStore};
use uuid::Uuid;

#[tokio::test]
async fn in_memory_inbox_cursor_does_not_regress_after_a_delayed_write() {
    assert_cursor_is_monotonic(&InMemoryChatStore::new()).await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_inbox_cursor_does_not_regress_after_a_delayed_write() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit PostgreSQL cursor test");
    let store = PostgresChatStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    assert_cursor_is_monotonic(store.read_store()).await;
}

async fn assert_cursor_is_monotonic(repository: &dyn ChatQueryRepository) {
    let product = format!("RustIT{}", Uuid::new_v4().simple());
    let role = "@DO";
    let id = deterministic_id(&["last_read", &product, role]);
    let proposal = |last_read_at| LastReadReadModel {
        id,
        role: role.to_owned(),
        product: product.clone(),
        last_read_at,
    };
    assert!(repository.cursor(role, &product).await.unwrap().is_none());
    // Deliver the newest mark first, then an older request finishing late.
    for (written, expected) in [
        (None, None),
        (Some(200), Some(200)),
        (Some(100), Some(200)),
        (None, Some(200)),
        (Some(300), Some(300)),
    ] {
        repository.upsert_cursor(proposal(written)).await.unwrap();
        let saved = repository.cursor(role, &product).await.unwrap().unwrap();
        assert_eq!(saved.last_read_at, expected);
        assert_eq!(saved.id, id);
    }

    let (a, b) = tokio::join!(
        repository.upsert_cursor(proposal(Some(400))),
        repository.upsert_cursor(proposal(Some(500))),
    );
    a.unwrap();
    b.unwrap();
    let saved = repository.cursor(role, &product).await.unwrap().unwrap();
    assert_eq!(saved.last_read_at, Some(500));
    let mut same_target = proposal(Some(600));
    same_target.id = Uuid::new_v4();
    repository.upsert_cursor(same_target).await.unwrap();
    let saved = repository.cursor(role, &product).await.unwrap().unwrap();
    assert_eq!(saved.last_read_at, Some(600));
    assert_eq!(saved.id, id);
}

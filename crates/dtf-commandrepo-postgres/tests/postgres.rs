use dtf_commandrepo_postgres::PostgresEventStore;
use dtf_seedworks::{
    BoundedContext, CommandToAggregate, DomainEventData, DomainOperationResult,
    JsonEnvelopeValueObjectSerializer, ValueObjectMap, ValueObjectTypeRegistry,
};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, BoundedContext)]
#[bounded_context(name = "RustPostgresIntegration", version = 1)]
enum IntegrationContext {}

fn event(
    id: Uuid,
    acted_on_version: i64,
    resulting_version: i64,
    correlation_token: Uuid,
) -> DomainEventData<IntegrationContext> {
    DomainEventData::new(
        id,
        acted_on_version,
        CommandToAggregate::commit(
            correlation_token,
            "IntegrationCommand",
            "integration-test",
            resulting_version,
        ),
        ValueObjectMap::new(),
        DomainOperationResult::Success,
        String::new(),
    )
}

/// No Docker or database is needed by the default test run. To execute this
/// scaffold, set `DTF_TEST_POSTGRES` for a dedicated database and run
/// `cargo test --test postgres -- --ignored`. A missing variable or unavailable
/// PostgreSQL is a hard test failure, never a skip. Connection errors are
/// deliberately not printed because they can contain connection information.
#[tokio::test]
#[ignore = "integration: requires DTF_TEST_POSTGRES; unavailable PostgreSQL fails"]
async fn append_load_and_lookup_by_correlation_token() {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES to a dedicated PostgreSQL database");
    let pool = match PgPool::connect(&url).await {
        Ok(pool) => pool,
        Err(_) => panic!("failed to connect to PostgreSQL specified by DTF_TEST_POSTGRES"),
    };
    let store = PostgresEventStore::<IntegrationContext>::new(
        pool,
        JsonEnvelopeValueObjectSerializer::new(ValueObjectTypeRegistry::new()),
    );
    store.run_migrations().await.unwrap();

    let id = Uuid::new_v4();
    let first_token = Uuid::new_v4();
    store.save(&event(id, 0, 1, first_token)).await.unwrap();
    store.save(&event(id, 1, 2, Uuid::new_v4())).await.unwrap();
    // Exact retry is idempotent even after the stream advanced.
    store.save(&event(id, 0, 1, first_token)).await.unwrap();
    let conflict = store
        .save(&event(id, 0, 3, Uuid::new_v4()))
        .await
        .unwrap_err();
    assert!(matches!(
        conflict,
        dtf_seedworks::RepositoryError::Concurrency { .. }
    ));

    let loaded = store.load(id).await.unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].command.version, 1);
    assert_eq!(loaded[1].command.version, 2);
    // Acted-on versions were [0, 1] before persistence. The .NET row format
    // cannot retain them, so loaded values are the resulting versions [1, 2].
    assert_eq!(loaded[0].version, 1);
    assert_eq!(loaded[1].version, 2);

    let correlated = store
        .get_entry_by_correlation_token(first_token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(correlated.id, id);
    assert_eq!(correlated.version, 1);
}

use std::sync::Arc;

use dtf_commandrepo_mongo::{
    duplicate_key_kind, DomainEventDocument, DomainEventEntry, DuplicateKeyKind,
    EventStreamRehydrator, MongoAnemicModelRepository, MongoError, MongoEventStore,
    MongoEventStoreOptions,
};
use dtf_seedworks::{
    AnemicModel, AnemicModelRepository, BoundedContext, CommandToAggregate, DomainEventData,
    DomainOperationResult, JsonEnvelopeValueObjectSerializer, RepositoryError, ValueObjectMap,
    ValueObjectTypeRegistry,
};
use mongodb::Client;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, BoundedContext)]
#[bounded_context(name = "MongoIntegrationTest", version = 1)]
enum TestContext {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, dtf_seedworks::ValueObject)]
#[serde(rename_all = "camelCase")]
struct Name {
    value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TestModel {
    id: Uuid,
    version: i64,
    correlation_token: Uuid,
}

impl AnemicModel<TestContext> for TestModel {
    fn id(&self) -> Uuid {
        self.id
    }

    fn version(&self) -> i64 {
        self.version
    }

    fn correlation_token(&self) -> Uuid {
        self.correlation_token
    }

    fn command_name(&self) -> &str {
        "Rename"
    }

    fn subject_name(&self) -> &str {
        "@integration"
    }

    fn value_objects(&self) -> ValueObjectMap {
        ValueObjectMap::new()
    }
}

struct TestRehydrator;

impl EventStreamRehydrator<TestContext, TestModel> for TestRehydrator {
    fn rehydrate(&self, entries: &[DomainEventEntry]) -> Result<Vec<TestModel>, RepositoryError> {
        Ok(entries
            .iter()
            .map(|entry| TestModel {
                id: entry.id,
                version: entry.version,
                correlation_token: entry.correlation_token,
            })
            .collect())
    }
}

fn serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(ValueObjectTypeRegistry::new().with::<Name>("Name"))
}

fn event(
    id: Uuid,
    acted_on_version: i64,
    resulting_version: i64,
    token: Uuid,
    name: &str,
) -> DomainEventData<TestContext> {
    let mut changed = ValueObjectMap::new();
    changed.insert(
        "Name".to_owned(),
        Box::new(Name {
            value: name.to_owned(),
        }),
    );
    DomainEventData::new(
        id,
        acted_on_version,
        CommandToAggregate::commit(token, "Rename", "@integration", resulting_version),
        changed,
        DomainOperationResult::Success,
        "integration".to_owned(),
    )
}

#[tokio::test]
#[ignore = "requires DTF_TEST_MONGO; an unavailable configured server is a FAIL"]
async fn full_event_sourcing_roundtrip_replay_and_duplicate_mapping() {
    // Never print this value: it can contain credentials.
    let uri = std::env::var("DTF_TEST_MONGO").expect(
        "FAIL: DTF_TEST_MONGO is required when running the ignored MongoDB integration test",
    );
    let client = Client::with_uri_str(&uri).await.unwrap_or_else(|_| {
        panic!("FAIL: DTF_TEST_MONGO is invalid or its MongoDB server is unavailable")
    });

    let database_name = format!("dtf_mongo_test_{}", Uuid::new_v4().simple());
    let options = MongoEventStoreOptions::new(database_name.clone(), "Test_");
    let store = MongoEventStore::<TestContext>::with_options(&client, options, serializer());
    store.ensure_indexes().await.unwrap_or_else(|error| {
        panic!("FAIL: MongoDB is unavailable or index creation failed: {error}")
    });

    let id = Uuid::new_v4();
    let first_token = Uuid::new_v4();
    let second_token = Uuid::new_v4();
    let first = event(id, 0, 100, first_token, "first");
    let second = event(id, 100, 200, second_token, "second");

    store.save(&first).await.unwrap();
    store.save(&first).await.unwrap(); // idempotent retry
    store.save(&second).await.unwrap();
    assert_eq!(store.event_count(id).await.unwrap(), 2);

    let loaded = store.load(id).await.unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(loaded[0].command.version, 100);
    assert_eq!(loaded[1].command.version, 200);
    assert_eq!(loaded[0].version, 100); // documented lossy .NET mapping
    assert_eq!(loaded[0].reason, "");
    assert_eq!(
        loaded[1].changed_value_objects["Name"].downcast_ref::<Name>(),
        Some(&Name {
            value: "second".to_owned(),
        })
    );
    assert_eq!(
        store
            .get_by_correlation_token(first_token)
            .await
            .unwrap()
            .unwrap()
            .command
            .version,
        100
    );

    let repository = MongoAnemicModelRepository::new(store.clone(), Arc::new(TestRehydrator));
    let history = repository.get_by_id(id).await.unwrap();
    assert_eq!(
        history.iter().map(TestModel::version).collect::<Vec<_>>(),
        vec![100, 200]
    );
    assert_eq!(
        repository
            .get_by_id_and_version(id, 150)
            .await
            .unwrap()
            .unwrap()
            .version,
        100
    );
    assert_eq!(
        repository
            .get_by_correlation_token(first_token)
            .await
            .unwrap()
            .unwrap()
            .version,
        100
    );

    let stale = event(id, 0, 300, Uuid::new_v4(), "stale");
    assert!(matches!(
        store.save(&stale).await,
        Err(MongoError::Concurrency {
            aggregate_id,
            expected: 0,
            actual: 200,
        }) if aggregate_id == id
    ));
    let reused_token = event(id, 200, 300, first_token, "wrong");
    assert!(matches!(
        store.save(&reused_token).await,
        Err(MongoError::DuplicateCorrelationToken { correlation_token })
            if correlation_token == first_token
    ));

    // Bypass the prechecks to prove that real server duplicate errors are
    // classified against each unique index. Failed inserts add no documents.
    let second_entry = store.load_entries(id).await.unwrap().remove(1);
    let mut duplicate_version = DomainEventDocument::from_entry(second_entry.clone());
    duplicate_version.correlation_token = Uuid::new_v4();
    let error = store
        .events()
        .insert_one(duplicate_version, None)
        .await
        .unwrap_err();
    assert_eq!(
        duplicate_key_kind(&error),
        Some(DuplicateKeyKind::AggregateVersion)
    );

    let mut duplicate_token_entry = second_entry.clone();
    duplicate_token_entry.version = 300;
    let duplicate_token = DomainEventDocument::from_entry(duplicate_token_entry);
    let error = store
        .events()
        .insert_one(duplicate_token, None)
        .await
        .unwrap_err();
    assert_eq!(
        duplicate_key_kind(&error),
        Some(DuplicateKeyKind::CorrelationToken)
    );

    let mut duplicate_fence_entry = second_entry.clone();
    duplicate_fence_entry.version = 300;
    duplicate_fence_entry.correlation_token = Uuid::new_v4();
    let mut duplicate_fence = DomainEventDocument::from_entry(duplicate_fence_entry);
    duplicate_fence.acted_on_version = Some(100);
    let error = store
        .events()
        .insert_one(duplicate_fence, None)
        .await
        .unwrap_err();
    assert_eq!(
        duplicate_key_kind(&error),
        Some(DuplicateKeyKind::ActedOnVersion)
    );

    client
        .database(&database_name)
        .drop(None)
        .await
        .expect("FAIL: could not clean up the MongoDB integration database");
}

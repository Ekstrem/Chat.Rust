//! Integration test for an already running Redis server.
//!
//! Set `DTF_TEST_REDIS` and run with `--ignored`. When explicitly selected,
//! missing configuration and an unavailable server are hard failures.

use std::time::Duration;

use dtf_readrepo_redis::{RedisReadModelCodec, RedisReadRepositoryUnified, RedisReadStoreConfig};
use dtf_seedworks::{
    BoundedContext, BoundedContextDescription, ReadModel, ReadModelStore, ReadRepository,
    RepositoryError,
};
use redis::AsyncCommands;
use uuid::Uuid;

struct IntegrationContext;

impl BoundedContext for IntegrationContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "RedisReadRepositoryIntegration",
            microservice_version: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct IntegrationModel {
    id: Uuid,
    payload: String,
    ttl_ms: Option<u64>,
}

impl ReadModel<IntegrationContext> for IntegrationModel {}

struct IntegrationCodec;

impl RedisReadModelCodec<IntegrationContext, IntegrationModel> for IntegrationCodec {
    fn id(&self, model: &IntegrationModel) -> Uuid {
        model.id
    }

    fn key(&self, id: Uuid) -> String {
        format!("model:{id}")
    }

    fn serialize(&self, model: &IntegrationModel) -> Result<Vec<u8>, RepositoryError> {
        serde_json::to_vec(&(model.id, &model.payload, model.ttl_ms))
            .map_err(|error| RepositoryError::Failure(error.to_string()))
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<IntegrationModel, RepositoryError> {
        let (id, payload, ttl_ms): (Uuid, String, Option<u64>) = serde_json::from_slice(bytes)
            .map_err(|error| RepositoryError::Failure(error.to_string()))?;
        Ok(IntegrationModel {
            id,
            payload,
            ttl_ms,
        })
    }

    fn ttl(&self, model: &IntegrationModel) -> Option<Duration> {
        model.ttl_ms.map(Duration::from_millis)
    }
}

#[tokio::test]
#[ignore = "requires an existing Redis server via DTF_TEST_REDIS"]
async fn upsert_load_ttl_update_and_delete_roundtrip() {
    let connection_url = std::env::var("DTF_TEST_REDIS")
        .expect("set DTF_TEST_REDIS to an available Redis test server");
    let key_prefix = format!("dtf-readrepo-redis:test:{}", Uuid::new_v4());
    let repository = RedisReadRepositoryUnified::new(
        RedisReadStoreConfig {
            connection_url: connection_url.clone(),
            key_prefix: key_prefix.clone(),
            default_ttl: None,
        },
        IntegrationCodec,
    )
    .await
    .expect("DTF_TEST_REDIS must point to an available Redis server");
    let id = Uuid::new_v4();
    let key = format!("{key_prefix}:model:{id}");
    let mut expected = IntegrationModel {
        id,
        payload: "before update".to_owned(),
        ttl_ms: Some(5_000),
    };

    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load an absent model"),
        None
    );

    ReadModelStore::upsert(&repository, &expected)
        .await
        .expect("insert a model with SET PX");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load the inserted model"),
        Some(expected.clone())
    );

    let client = redis::Client::open(connection_url)
        .expect("the already used integration URL remains valid");
    let mut connection = client
        .get_multiplexed_async_connection()
        .await
        .expect("open the integration inspection connection");
    let pttl: i64 = connection
        .pttl(&key)
        .await
        .expect("inspect the inserted model TTL");
    assert!(
        (1..=5_000).contains(&pttl),
        "SET PX must leave a positive TTL no greater than 5000 ms, got {pttl}"
    );

    expected.payload = "after update".to_owned();
    expected.ttl_ms = None;
    ReadModelStore::upsert(&repository, &expected)
        .await
        .expect("update a model with plain SET");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load the updated model"),
        Some(expected)
    );
    let pttl: i64 = connection
        .pttl(&key)
        .await
        .expect("inspect the updated model TTL");
    assert_eq!(pttl, -1, "plain SET must clear the previous TTL");

    ReadModelStore::delete(&repository, id)
        .await
        .expect("delete a model with DEL");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load a deleted model"),
        None
    );
}

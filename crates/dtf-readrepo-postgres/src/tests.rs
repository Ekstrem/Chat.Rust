use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use dtf_seedworks::{
    BoundedContext, BoundedContextDescription, ReadModel, ReadModelStore, ReadRepository,
    RepositoryError,
};
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

use crate::{
    map_sqlx_error, PostgresReadModelMapper, PostgresReadModelStore, PostgresReadRepository,
    PostgresReadRepositoryUnified,
};

struct TestContext;

impl BoundedContext for TestContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "PostgresReadRepositoryTest",
            microservice_version: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TestModel {
    id: Uuid,
    value: String,
}

impl ReadModel<TestContext> for TestModel {}

#[derive(Default)]
struct FakeMapper {
    models: Mutex<HashMap<Uuid, TestModel>>,
}

#[async_trait]
impl PostgresReadModelMapper<TestContext, TestModel> for FakeMapper {
    async fn load_by_id(
        &self,
        _pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<TestModel>, RepositoryError> {
        Ok(self
            .models
            .lock()
            .expect("fake mapper lock")
            .get(&id)
            .cloned())
    }

    async fn upsert(&self, _pool: &PgPool, model: &TestModel) -> Result<(), RepositoryError> {
        self.models
            .lock()
            .expect("fake mapper lock")
            .insert(model.id, model.clone());
        Ok(())
    }

    async fn delete(&self, _pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        self.models.lock().expect("fake mapper lock").remove(&id);
        Ok(())
    }
}

struct FailingMapper;

#[async_trait]
impl PostgresReadModelMapper<TestContext, TestModel> for FailingMapper {
    async fn load_by_id(
        &self,
        _pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<TestModel>, RepositoryError> {
        Err(RepositoryError::NotFound(id))
    }

    async fn upsert(&self, _pool: &PgPool, _model: &TestModel) -> Result<(), RepositoryError> {
        Ok(())
    }

    async fn delete(&self, _pool: &PgPool, _id: Uuid) -> Result<(), RepositoryError> {
        Ok(())
    }
}

fn lazy_pool() -> PgPool {
    PgPoolOptions::new()
        .max_connections(1)
        .connect_lazy("postgres://dtf:dtf@127.0.0.1:5432/dtf_test")
        .expect("the static test URL is valid")
}

#[tokio::test]
async fn separate_repository_and_store_share_an_object_safe_mapper_without_database_io() {
    let mapper = Arc::new(FakeMapper::default());
    let object_safe_mapper: Arc<dyn PostgresReadModelMapper<TestContext, TestModel>> = mapper;
    let repository =
        PostgresReadRepository::from_shared_mapper(lazy_pool(), Arc::clone(&object_safe_mapper));
    let store = PostgresReadModelStore::from_shared_mapper(lazy_pool(), object_safe_mapper);
    let id = Uuid::new_v4();
    let model = TestModel {
        id,
        value: "mapped by the context".to_owned(),
    };

    assert_eq!(repository.pool().size(), 0, "no connection was opened");
    ReadModelStore::upsert(&store, &model)
        .await
        .expect("fake upsert succeeds");
    assert_eq!(
        ReadRepository::get_by_id(&repository.clone(), id)
            .await
            .expect("fake load succeeds"),
        Some(model)
    );

    ReadModelStore::delete(&store, id)
        .await
        .expect("fake delete succeeds");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("fake load succeeds"),
        None
    );
}

#[tokio::test]
async fn unified_repository_implements_both_seedworks_contracts() {
    let repository = PostgresReadRepositoryUnified::new(lazy_pool(), FakeMapper::default());
    let id = Uuid::new_v4();
    let model = TestModel {
        id,
        value: "unified".to_owned(),
    };

    ReadModelStore::upsert(&repository, &model)
        .await
        .expect("fake upsert succeeds");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("fake load succeeds"),
        Some(model.clone())
    );

    ReadModelStore::delete(&repository, id)
        .await
        .expect("fake delete succeeds");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("fake load succeeds"),
        None
    );
}

#[tokio::test]
async fn mapper_errors_are_forwarded_unchanged() {
    let repository = PostgresReadRepository::new(lazy_pool(), FailingMapper);
    let id = Uuid::new_v4();

    let error = ReadRepository::get_by_id(&repository, id)
        .await
        .expect_err("the mapper error must be returned");

    assert!(matches!(error, RepositoryError::NotFound(error_id) if error_id == id));
}

#[test]
fn invalid_pool_configuration_is_an_error_without_database_io() {
    let error = PgPoolOptions::new()
        .connect_lazy("not a PostgreSQL URL")
        .expect_err("invalid configuration must fail before connecting");
    let error = map_sqlx_error("configure lazy pool", error);

    match error {
        RepositoryError::Failure(message) => {
            assert!(message.contains("configure lazy pool"));
            assert!(!message.is_empty());
        }
        other => panic!("expected repository failure, got {other:?}"),
    }
}

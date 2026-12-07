//! Integration scaffold for an already running PostgreSQL instance.
//!
//! Set `DTF_TEST_POSTGRES` and run with `--ignored`. Docker and compile-time
//! sqlx metadata are not required; the test creates a temporary table.

use async_trait::async_trait;
use dtf_readrepo_postgres::{
    map_sqlx_error, PostgresReadModelMapper, PostgresReadRepositoryUnified,
};
use dtf_seedworks::{
    BoundedContext, BoundedContextDescription, ReadModel, ReadModelStore, ReadRepository,
    RepositoryError,
};
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

struct IntegrationContext;

impl BoundedContext for IntegrationContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "PostgresReadRepositoryIntegration",
            microservice_version: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ScaffoldModel {
    id: Uuid,
    payload: String,
}

impl ReadModel<IntegrationContext> for ScaffoldModel {}

struct ScaffoldMapper;

#[async_trait]
impl PostgresReadModelMapper<IntegrationContext, ScaffoldModel> for ScaffoldMapper {
    async fn load_by_id(
        &self,
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<ScaffoldModel>, RepositoryError> {
        sqlx::query_as::<_, (Uuid, String)>(
            "SELECT id, payload FROM dtf_readrepo_postgres_scaffold WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .map(|row| row.map(|(id, payload)| ScaffoldModel { id, payload }))
        .map_err(|error| map_sqlx_error("load scaffold model", error))
    }

    async fn upsert(&self, pool: &PgPool, model: &ScaffoldModel) -> Result<(), RepositoryError> {
        sqlx::query(
            "INSERT INTO dtf_readrepo_postgres_scaffold (id, payload) VALUES ($1, $2) \
             ON CONFLICT (id) DO UPDATE SET payload = EXCLUDED.payload",
        )
        .bind(model.id)
        .bind(&model.payload)
        .execute(pool)
        .await
        .map(|_| ())
        .map_err(|error| map_sqlx_error("upsert scaffold model", error))
    }

    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        sqlx::query("DELETE FROM dtf_readrepo_postgres_scaffold WHERE id = $1")
            .bind(id)
            .execute(pool)
            .await
            .map(|_| ())
            .map_err(|error| map_sqlx_error("delete scaffold model", error))
    }
}

#[tokio::test]
#[ignore = "requires an existing PostgreSQL database via DTF_TEST_POSTGRES"]
async fn upsert_load_delete_roundtrip() {
    let database_url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES to an existing PostgreSQL test database");
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await
        .expect("connect to the supplied PostgreSQL database");

    sqlx::query(
        "CREATE TEMP TABLE dtf_readrepo_postgres_scaffold (\
             id UUID PRIMARY KEY, \
             payload TEXT NOT NULL\
         )",
    )
    .execute(&pool)
    .await
    .expect("create the temporary integration table");

    let repository = PostgresReadRepositoryUnified::new(pool.clone(), ScaffoldMapper);
    let id = Uuid::new_v4();
    let mut expected = ScaffoldModel {
        id,
        payload: "before update".to_owned(),
    };

    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load an absent model"),
        None
    );

    ReadModelStore::upsert(&repository, &expected)
        .await
        .expect("insert a model");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load the inserted model"),
        Some(expected.clone())
    );

    expected.payload = "after update".to_owned();
    ReadModelStore::upsert(&repository, &expected)
        .await
        .expect("update a model");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load the updated model"),
        Some(expected)
    );

    ReadModelStore::delete(&repository, id)
        .await
        .expect("delete a model");
    assert_eq!(
        ReadRepository::get_by_id(&repository, id)
            .await
            .expect("load a deleted model"),
        None
    );

    pool.close().await;
}

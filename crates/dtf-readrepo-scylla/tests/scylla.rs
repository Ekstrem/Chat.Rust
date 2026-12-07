//! Roundtrip against an already running ScyllaDB server.
//!
//! Set `DTF_TEST_SCYLLA` to one contact point or a comma-separated list and run
//! with `--ignored`. Missing configuration and an unavailable server are hard
//! failures. The test needs permission to create and drop a temporary keyspace.

use async_trait::async_trait;
use dtf_readrepo_scylla::{
    map_scylla_connection_error, map_scylla_error, ScyllaReadModelMapper,
    ScyllaReadRepositoryUnified, ScyllaReadStoreConfig,
};
use dtf_seedworks::{
    BoundedContext, BoundedContextDescription, ReadModel, ReadModelStore, ReadRepository,
    RepositoryError,
};
use scylla::{client::session::Session, client::session_builder::SessionBuilder};
use uuid::Uuid;

const TABLE: &str = "dtf_readrepo_scylla_models";
const LOAD_CQL: &str = "SELECT id, payload FROM dtf_readrepo_scylla_models WHERE id = ?";
const UPSERT_CQL: &str = "INSERT INTO dtf_readrepo_scylla_models (id, payload) VALUES (?, ?)";
const DELETE_CQL: &str = "DELETE FROM dtf_readrepo_scylla_models WHERE id = ?";

struct IntegrationContext;

impl BoundedContext for IntegrationContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "ScyllaReadRepositoryIntegration",
            microservice_version: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct IntegrationModel {
    id: Uuid,
    payload: String,
}

impl ReadModel<IntegrationContext> for IntegrationModel {}

struct IntegrationMapper;

#[async_trait]
impl ScyllaReadModelMapper<IntegrationContext, IntegrationModel> for IntegrationMapper {
    async fn load_by_id(
        &self,
        session: &Session,
        id: Uuid,
    ) -> Result<Option<IntegrationModel>, RepositoryError> {
        let response = session
            .query_unpaged(LOAD_CQL, (id,))
            .await
            .map_err(|error| map_scylla_error("load integration model", error))?;
        let rows = response
            .into_rows_result()
            .map_err(|error| map_scylla_error("decode integration rows result", error))?;
        let row = rows
            .maybe_first_row::<(Uuid, String)>()
            .map_err(|error| map_scylla_error("decode integration model row", error))?;

        Ok(row.map(|(id, payload)| IntegrationModel { id, payload }))
    }

    async fn upsert(
        &self,
        session: &Session,
        model: &IntegrationModel,
    ) -> Result<(), RepositoryError> {
        session
            .query_unpaged(UPSERT_CQL, (model.id, model.payload.as_str()))
            .await
            .map(|_| ())
            .map_err(|error| map_scylla_error("upsert integration model", error))
    }

    async fn delete(&self, session: &Session, id: Uuid) -> Result<(), RepositoryError> {
        session
            .query_unpaged(DELETE_CQL, (id,))
            .await
            .map(|_| ())
            .map_err(|error| map_scylla_error("delete integration model", error))
    }
}

async fn execute_schema(session: &Session, cql: &str, operation: &str) {
    session
        .query_unpaged(cql, &[])
        .await
        .map(|_| ())
        .unwrap_or_else(|error| panic!("ScyllaDB integration {operation} failed: {error}"));
}

#[tokio::test]
#[ignore = "requires an existing ScyllaDB server via DTF_TEST_SCYLLA"]
async fn upsert_load_update_delete_roundtrip() {
    let configured_contact_points = std::env::var("DTF_TEST_SCYLLA")
        .expect("set DTF_TEST_SCYLLA to an available ScyllaDB contact point list");
    let contact_points: Vec<String> = configured_contact_points
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    assert!(
        !contact_points.is_empty(),
        "DTF_TEST_SCYLLA must contain at least one non-empty contact point"
    );

    let bootstrap = SessionBuilder::new()
        .known_nodes(&contact_points)
        .build()
        .await
        .map_err(map_scylla_connection_error)
        .expect("DTF_TEST_SCYLLA must point to an available ScyllaDB server");
    let keyspace = format!("dtf_rs_{}", Uuid::new_v4().simple());
    execute_schema(
        &bootstrap,
        &format!(
            "CREATE KEYSPACE {keyspace} WITH replication = \
             {{'class': 'SimpleStrategy', 'replication_factor': 1}}"
        ),
        "keyspace creation",
    )
    .await;
    execute_schema(
        &bootstrap,
        &format!("CREATE TABLE {keyspace}.{TABLE} (id uuid PRIMARY KEY, payload text)"),
        "table creation",
    )
    .await;

    let repository = ScyllaReadRepositoryUnified::new(
        ScyllaReadStoreConfig {
            contact_points,
            keyspace: keyspace.clone(),
        },
        IntegrationMapper,
    )
    .await
    .expect("the integration repository must connect to the supplied ScyllaDB server");
    let cloned = repository.clone();
    assert!(
        std::ptr::eq(repository.session(), cloned.session()),
        "repository clones must share the original Session"
    );

    let id = Uuid::new_v4();
    let mut expected = IntegrationModel {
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
        ReadRepository::get_by_id(&cloned, id)
            .await
            .expect("load the inserted model through the clone"),
        Some(expected.clone())
    );

    expected.payload = "after update".to_owned();
    ReadModelStore::upsert(&cloned, &expected)
        .await
        .expect("update a model using CQL INSERT upsert semantics");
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

    drop(cloned);
    drop(repository);
    execute_schema(
        &bootstrap,
        &format!("DROP KEYSPACE {keyspace}"),
        "keyspace cleanup",
    )
    .await;
}

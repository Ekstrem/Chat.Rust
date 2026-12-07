use std::sync::Arc;

use async_trait::async_trait;
use dtf_seedworks::{
    BoundedContext, BoundedContextDescription, ReadModel, ReadModelStore, ReadRepository,
    RepositoryError,
};
use scylla::{client::session::Session, errors::NewSessionError};
use uuid::Uuid;

use crate::{
    map_scylla_connection_error, map_scylla_error, ScyllaReadModelMapper,
    ScyllaReadRepositoryUnified, ScyllaReadStoreConfig,
};

struct TestContext;

impl BoundedContext for TestContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "ScyllaReadRepositoryUnit",
            microservice_version: 1,
        }
    }
}

struct TestModel;

impl ReadModel<TestContext> for TestModel {}

struct ExplicitMapper;

#[async_trait]
impl ScyllaReadModelMapper<TestContext, TestModel> for ExplicitMapper {
    async fn load_by_id(
        &self,
        _session: &Session,
        _id: Uuid,
    ) -> Result<Option<TestModel>, RepositoryError> {
        unreachable!("offline tests never receive a database session")
    }

    async fn upsert(&self, _session: &Session, _model: &TestModel) -> Result<(), RepositoryError> {
        unreachable!("offline tests never receive a database session")
    }

    async fn delete(&self, _session: &Session, _id: Uuid) -> Result<(), RepositoryError> {
        unreachable!("offline tests never receive a database session")
    }
}

fn valid_config() -> ScyllaReadStoreConfig {
    ScyllaReadStoreConfig {
        contact_points: vec!["127.0.0.1:9042".to_owned(), "scylla-node:9042".to_owned()],
        keyspace: "read_models".to_owned(),
    }
}

#[test]
fn valid_config_preserves_explicit_connection_mapping() {
    let config = valid_config();

    assert!(config.validate().is_ok());
    assert_eq!(config.contact_points.len(), 2);
    assert_eq!(config.keyspace, "read_models");
}

#[test]
fn config_rejects_missing_or_blank_contact_points() {
    let mut config = valid_config();
    config.contact_points.clear();
    assert!(config
        .validate()
        .unwrap_err()
        .to_string()
        .contains("at least one"));

    config.contact_points.push(" \t ".to_owned());
    let error = config.validate().unwrap_err().to_string();
    assert!(error.contains("must not be empty"));
    assert!(error.contains("redacted"));
}

#[test]
fn config_rejects_blank_keyspace() {
    let mut config = valid_config();
    config.keyspace = " \n".to_owned();

    assert!(config
        .validate()
        .unwrap_err()
        .to_string()
        .contains("keyspace must not be empty"));
}

#[test]
fn config_debug_redacts_contact_points_and_credentials() {
    let mut config = valid_config();
    config.contact_points = vec!["user:super-secret@private-node:9042".to_owned()];

    let debug = format!("{config:?}");
    assert!(debug.contains("[redacted]"));
    assert!(debug.contains("contact_point_count: 1"));
    assert!(debug.contains("read_models"));
    assert!(!debug.contains("super-secret"));
    assert!(!debug.contains("private-node"));
}

#[test]
fn mapper_is_object_safe_and_repository_implements_both_contracts() {
    let mapper: Arc<dyn ScyllaReadModelMapper<TestContext, TestModel>> = Arc::new(ExplicitMapper);
    let _shared = Arc::clone(&mapper);

    fn assert_contracts<T>()
    where
        T: ReadRepository<TestContext, TestModel>
            + ReadModelStore<TestContext, TestModel>
            + Send
            + Sync,
    {
    }

    assert_contracts::<ScyllaReadRepositoryUnified<TestContext, TestModel>>();
}

#[tokio::test]
async fn invalid_config_fails_before_any_server_connection() {
    let config = ScyllaReadStoreConfig {
        contact_points: Vec::new(),
        keyspace: "read_models".to_owned(),
    };

    let result =
        ScyllaReadRepositoryUnified::<TestContext, TestModel>::new(config, ExplicitMapper).await;
    let error = result.err().expect("empty contact points must fail");
    assert!(error.to_string().contains("at least one contact point"));
}

#[test]
fn operation_error_mapping_keeps_operation_and_source() {
    let error = map_scylla_error("decode model row", "invalid UTF-8 payload");

    match error {
        RepositoryError::Failure(message) => {
            assert!(message.contains("ScyllaDB operation 'decode model row' failed"));
            assert!(message.contains("invalid UTF-8 payload"));
        }
        other => panic!("expected repository failure, got {other:?}"),
    }
}

#[test]
fn connection_error_mapping_is_explicit_and_redacts_driver_values() {
    let error = map_scylla_connection_error(NewSessionError::FailedToResolveAnyHostname(vec![
        "user:super-secret@private-node:9042".to_owned(),
    ]))
    .to_string();

    assert!(error.contains("contact point hostname resolution"));
    assert!(error.contains("connection details are redacted"));
    assert!(!error.contains("super-secret"));
    assert!(!error.contains("private-node"));
}

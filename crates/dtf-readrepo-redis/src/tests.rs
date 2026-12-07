use std::{sync::Arc, time::Duration};

use dtf_seedworks::{BoundedContext, BoundedContextDescription, ReadModel, RepositoryError};
use uuid::Uuid;

use crate::{
    error::{decode_error, invalid_connection_url},
    map_redis_connection_error, map_redis_error,
    repository::{compose_key, effective_ttl, set_command, ttl_milliseconds},
    RedisReadModelCodec, RedisReadRepositoryUnified, RedisReadStoreConfig,
};

struct TestContext;

impl BoundedContext for TestContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "RedisReadRepositoryTest",
            microservice_version: 1,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TestModel {
    id: Uuid,
    value: String,
    ttl_ms: Option<u64>,
}

impl ReadModel<TestContext> for TestModel {}

struct JsonCodec;

impl RedisReadModelCodec<TestContext, TestModel> for JsonCodec {
    fn id(&self, model: &TestModel) -> Uuid {
        model.id
    }

    fn key(&self, id: Uuid) -> String {
        format!("messages:{id}")
    }

    fn serialize(&self, model: &TestModel) -> Result<Vec<u8>, RepositoryError> {
        serde_json::to_vec(&(model.id, &model.value, model.ttl_ms))
            .map_err(|error| RepositoryError::Failure(error.to_string()))
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<TestModel, RepositoryError> {
        let (id, value, ttl_ms): (Uuid, String, Option<u64>) = serde_json::from_slice(bytes)
            .map_err(|error| RepositoryError::Failure(format!("invalid test JSON: {error}")))?;
        Ok(TestModel { id, value, ttl_ms })
    }

    fn ttl(&self, model: &TestModel) -> Option<Duration> {
        model.ttl_ms.map(Duration::from_millis)
    }
}

fn config(connection_url: &str) -> RedisReadStoreConfig {
    RedisReadStoreConfig {
        connection_url: connection_url.to_owned(),
        key_prefix: "chat".to_owned(),
        default_ttl: Some(Duration::from_secs(30)),
    }
}

#[test]
fn config_debug_redacts_credentials_but_keeps_non_secret_settings() {
    let config = config("redis://user:supersecret@127.0.0.1:6379/");

    let debug = format!("{config:?}");

    assert!(debug.contains("[redacted]"));
    assert!(debug.contains("chat"));
    assert!(debug.contains("30s"));
    assert!(!debug.contains("supersecret"));
    assert!(!debug.contains("redis://"));
}

#[test]
fn object_safe_codec_controls_id_key_bytes_and_ttl_without_a_server() {
    let codec: Arc<dyn RedisReadModelCodec<TestContext, TestModel>> = Arc::new(JsonCodec);
    let id = Uuid::new_v4();
    let model = TestModel {
        id,
        value: "context-owned JSON".to_owned(),
        ttl_ms: Some(1_500),
    };

    assert_eq!(codec.id(&model), id);
    assert_eq!(codec.key(id), format!("messages:{id}"));
    assert_eq!(codec.ttl(&model), Some(Duration::from_millis(1_500)));

    let bytes = codec.serialize(&model).expect("test codec serializes");
    assert_eq!(
        codec.deserialize(&bytes).expect("test codec deserializes"),
        model
    );
}

#[test]
fn codec_decode_errors_are_explicit() {
    let error = JsonCodec
        .deserialize(b"not JSON")
        .expect_err("invalid bytes must fail");
    let error = decode_error("chat:messages:test", error);

    match error {
        RepositoryError::Failure(message) => {
            assert!(message.contains("Redis read model decode failed"));
            assert!(message.contains("chat:messages:test"));
            assert!(message.contains("invalid test JSON"));
        }
        other => panic!("expected repository failure, got {other:?}"),
    }
}

#[test]
fn key_prefix_composition_is_explicit_and_rejects_empty_codec_keys() {
    assert_eq!(
        compose_key("chat", "messages:abc").expect("prefix and key are valid"),
        "chat:messages:abc"
    );
    assert_eq!(
        compose_key("chat:", "messages:abc").expect("trailing separator is respected"),
        "chat:messages:abc"
    );
    assert_eq!(
        compose_key("", "messages:abc").expect("empty prefix is allowed"),
        "messages:abc"
    );

    let error = compose_key("chat", "").expect_err("an empty Redis key is invalid");
    assert!(matches!(
        error,
        RepositoryError::Failure(message) if message.contains("empty key")
    ));
}

#[test]
fn codec_ttl_overrides_default_and_none_falls_back() {
    let codec_ttl = Duration::from_secs(5);
    let default_ttl = Duration::from_secs(30);

    assert_eq!(
        effective_ttl(Some(codec_ttl), Some(default_ttl)),
        Some(codec_ttl)
    );
    assert_eq!(effective_ttl(None, Some(default_ttl)), Some(default_ttl));
    assert_eq!(effective_ttl(None, None), None);
}

#[test]
fn set_without_ttl_is_plain_set() {
    let command =
        set_command("chat:messages:1", b"value", None).expect("a command without TTL is valid");

    assert_eq!(
        command.get_packed_command(),
        b"*3\r\n$3\r\nSET\r\n$15\r\nchat:messages:1\r\n$5\r\nvalue\r\n"
    );
}

#[test]
fn set_with_ttl_uses_atomic_px_milliseconds() {
    let command = set_command(
        "chat:messages:1",
        b"value",
        Some(Duration::from_micros(2_500_001)),
    )
    .expect("a millisecond-resolution TTL is valid");

    assert_eq!(
        command.get_packed_command(),
        b"*5\r\n$3\r\nSET\r\n$15\r\nchat:messages:1\r\n$5\r\nvalue\r\n$2\r\nPX\r\n$4\r\n2500\r\n"
    );
}

#[test]
fn invalid_ttls_fail_instead_of_becoming_redis_errors() {
    for ttl in [Duration::ZERO, Duration::from_nanos(999)] {
        let error = ttl_milliseconds(ttl).expect_err("sub-millisecond TTL must fail");
        assert!(matches!(
            error,
            RepositoryError::Failure(message) if message.contains("at least one millisecond")
        ));
    }

    let error = ttl_milliseconds(Duration::new(u64::MAX, 999_999_999))
        .expect_err("an overflowing TTL must fail");
    assert!(matches!(
        error,
        RepositoryError::Failure(message) if message.contains("64-bit millisecond limit")
    ));
}

#[test]
fn redis_errors_keep_operation_and_connection_context() {
    let redis_error =
        || redis::RedisError::from((redis::ErrorKind::IoError, "test server unavailable"));

    let operation = map_redis_error("GET", redis_error());
    assert!(matches!(
        operation,
        RepositoryError::Failure(message)
            if message.contains("Redis operation 'GET' failed")
                && message.contains("test server unavailable")
    ));

    let connection = map_redis_connection_error("connect", redis_error());
    assert!(matches!(
        connection,
        RepositoryError::Failure(message)
            if message.contains("Redis connection during 'connect' failed")
                && message.contains("test server unavailable")
    ));
}

#[test]
fn invalid_url_mapping_does_not_copy_url_credentials() {
    let raw = redis::RedisError::from((
        redis::ErrorKind::InvalidClientConfig,
        "redis://user:supersecret@127.0.0.1:6379/",
    ));

    let error = invalid_connection_url(raw);

    let message = error.to_string();
    assert!(message.contains("URL is invalid"));
    assert!(message.contains("redacted"));
    assert!(!message.contains("supersecret"));
    assert!(!message.contains("redis://"));
}

#[tokio::test]
async fn public_constructor_redacts_an_invalid_url_without_network_io() {
    let result = RedisReadRepositoryUnified::<TestContext, TestModel>::new(
        config("not-a-redis-url://user:supersecret@127.0.0.1:6379/"),
        JsonCodec,
    )
    .await;

    match result {
        Err(RepositoryError::Failure(message)) => {
            assert!(message.contains("Redis connection URL is invalid"));
            assert!(!message.contains("supersecret"));
            assert!(!message.contains("not-a-redis-url://"));
        }
        Err(other) => panic!("expected repository failure, got {other:?}"),
        Ok(_) => panic!("an invalid Redis URL must not connect"),
    }
}

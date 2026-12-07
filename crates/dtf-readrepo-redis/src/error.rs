use dtf_seedworks::RepositoryError;

/// Adds the attempted Redis operation to an error returned by `redis`.
pub fn map_redis_error(operation: &str, error: redis::RedisError) -> RepositoryError {
    RepositoryError::Failure(format!("Redis operation '{operation}' failed: {error}"))
}

/// Marks an error as a Redis connection failure.
///
/// The configured URL is never included because it can contain credentials.
pub fn map_redis_connection_error(operation: &str, error: redis::RedisError) -> RepositoryError {
    RepositoryError::Failure(format!(
        "Redis connection during '{operation}' failed: {error}"
    ))
}

pub(crate) fn invalid_connection_url(error: redis::RedisError) -> RepositoryError {
    RepositoryError::Failure(format!(
        "Redis connection URL is invalid ({:?}); the URL is redacted",
        error.kind()
    ))
}

pub(crate) fn serialization_error(error: RepositoryError) -> RepositoryError {
    RepositoryError::Failure(format!("Redis read model serialization failed: {error}"))
}

pub(crate) fn decode_error(key: &str, error: RepositoryError) -> RepositoryError {
    RepositoryError::Failure(format!(
        "Redis read model decode failed for key '{key}': {error}"
    ))
}

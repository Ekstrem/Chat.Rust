use dtf_seedworks::RepositoryError;

/// Adds the attempted PostgreSQL operation to a sqlx error.
///
/// Mappers can use this helper without losing the original sqlx error message.
/// Not-found and concurrency semantics remain under the mapper's control.
pub fn map_sqlx_error(operation: &str, error: sqlx::Error) -> RepositoryError {
    RepositoryError::Failure(format!(
        "PostgreSQL operation '{operation}' failed: {error}"
    ))
}

#[cfg(test)]
mod tests {
    use dtf_seedworks::RepositoryError;

    use super::map_sqlx_error;

    #[test]
    fn sqlx_error_mapping_keeps_operation_and_source() {
        let error = map_sqlx_error("load message", sqlx::Error::RowNotFound);

        match error {
            RepositoryError::Failure(message) => {
                assert!(message.contains("PostgreSQL operation 'load message' failed"));
                assert!(message.contains("no rows returned"));
            }
            other => panic!("expected repository failure, got {other:?}"),
        }
    }
}

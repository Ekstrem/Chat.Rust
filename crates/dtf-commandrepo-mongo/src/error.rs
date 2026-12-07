use dtf_commandrepo_core::EventMappingError;
use dtf_seedworks::RepositoryError;
use mongodb::error::{Error as MongoDriverError, ErrorKind, WriteFailure};
use thiserror::Error;
use uuid::Uuid;

pub(crate) const ID_VERSION_INDEX: &str = "IX_Id_Version";
pub(crate) const CORRELATION_INDEX: &str = "IX_CorrelationToken";
pub(crate) const ACTED_ON_VERSION_INDEX: &str = "IX_Id_ActedOnVersion";
const DUPLICATE_KEY_CODE: i32 = 11_000;

/// The unique index responsible for a MongoDB duplicate-key failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateKeyKind {
    AggregateVersion,
    ActedOnVersion,
    CorrelationToken,
    Unknown,
}

/// Classifies a driver duplicate-key error without contacting a server.
pub fn duplicate_key_kind(error: &MongoDriverError) -> Option<DuplicateKeyKind> {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => {
            classify_duplicate(write.code, &write.message)
        }
        _ => None,
    }
}

fn classify_duplicate(code: i32, message: &str) -> Option<DuplicateKeyKind> {
    if code != DUPLICATE_KEY_CODE {
        return None;
    }
    let kind = if message.contains(ID_VERSION_INDEX) {
        DuplicateKeyKind::AggregateVersion
    } else if message.contains(CORRELATION_INDEX) {
        DuplicateKeyKind::CorrelationToken
    } else if message.contains(ACTED_ON_VERSION_INDEX) {
        DuplicateKeyKind::ActedOnVersion
    } else {
        DuplicateKeyKind::Unknown
    };
    Some(kind)
}

/// MongoDB-specific repository failure with explicit optimistic-concurrency
/// and duplicate-token variants.
#[derive(Debug, Error)]
pub enum MongoError {
    #[error("concurrency conflict for aggregate {aggregate_id}: expected version {expected}, actual {actual}")]
    Concurrency {
        aggregate_id: Uuid,
        expected: i64,
        actual: i64,
    },
    #[error("correlation token {correlation_token} is already assigned to another event")]
    DuplicateCorrelationToken { correlation_token: Uuid },
    #[error("duplicate MongoDB key for aggregate {aggregate_id}, resulting version {version}, correlation token {correlation_token}")]
    DuplicateKey {
        aggregate_id: Uuid,
        version: i64,
        correlation_token: Uuid,
    },
    #[error(transparent)]
    Mapping(#[from] EventMappingError),
    #[error("MongoDB operation '{operation}' failed: {source}")]
    Driver {
        operation: &'static str,
        #[source]
        source: MongoDriverError,
    },
}

impl MongoError {
    pub(crate) fn driver(operation: &'static str, source: MongoDriverError) -> Self {
        Self::Driver { operation, source }
    }
}

impl From<MongoError> for RepositoryError {
    fn from(error: MongoError) -> Self {
        match error {
            MongoError::Concurrency {
                aggregate_id,
                expected,
                actual,
            } => Self::Concurrency {
                aggregate_id,
                expected,
                actual,
            },
            other => Self::Failure(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_classifier_distinguishes_each_unique_index() {
        assert_eq!(
            classify_duplicate(11_000, "E11000 index: IX_Id_Version dup key"),
            Some(DuplicateKeyKind::AggregateVersion)
        );
        assert_eq!(
            classify_duplicate(11_000, "E11000 index: IX_Id_ActedOnVersion dup key"),
            Some(DuplicateKeyKind::ActedOnVersion)
        );
        assert_eq!(
            classify_duplicate(11_000, "E11000 index: IX_CorrelationToken dup key"),
            Some(DuplicateKeyKind::CorrelationToken)
        );
        assert_eq!(
            classify_duplicate(11_000, "E11000 index: legacy_index dup key"),
            Some(DuplicateKeyKind::Unknown)
        );
        assert_eq!(classify_duplicate(12_345, "IX_Id_Version"), None);
    }

    #[test]
    fn concurrency_conversion_preserves_expected_and_actual_versions() {
        let id = Uuid::new_v4();
        let converted = RepositoryError::from(MongoError::Concurrency {
            aggregate_id: id,
            expected: 7,
            actual: 9,
        });
        assert!(matches!(
            converted,
            RepositoryError::Concurrency {
                aggregate_id,
                expected: 7,
                actual: 9,
            } if aggregate_id == id
        ));
    }

    #[test]
    fn duplicate_token_is_not_misreported_as_concurrency() {
        let token = Uuid::new_v4();
        let converted = RepositoryError::from(MongoError::DuplicateCorrelationToken {
            correlation_token: token,
        });
        assert!(matches!(converted, RepositoryError::Failure(message)
            if message.contains("correlation token") && message.contains(&token.to_string())));
    }
}

use std::fmt;

use dtf_seedworks::RepositoryError;

/// Connection settings for a ScyllaDB read repository.
///
/// Contact points are host names or IP addresses with an optional port, for
/// example `127.0.0.1:9042`. The keyspace must already exist. Credentials are
/// intentionally not part of this configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct ScyllaReadStoreConfig {
    /// Initial ScyllaDB nodes used to establish the session.
    pub contact_points: Vec<String>,
    /// Existing keyspace selected on every connection in the session.
    pub keyspace: String,
}

impl ScyllaReadStoreConfig {
    /// Validates settings without opening a network connection.
    pub fn validate(&self) -> Result<(), RepositoryError> {
        if self.contact_points.is_empty() {
            return Err(RepositoryError::Failure(
                "ScyllaDB configuration requires at least one contact point".to_owned(),
            ));
        }

        if self
            .contact_points
            .iter()
            .any(|contact_point| contact_point.trim().is_empty())
        {
            return Err(RepositoryError::Failure(
                "ScyllaDB contact points must not be empty; values are redacted".to_owned(),
            ));
        }

        if self.keyspace.trim().is_empty() {
            return Err(RepositoryError::Failure(
                "ScyllaDB keyspace must not be empty".to_owned(),
            ));
        }

        Ok(())
    }
}

impl fmt::Debug for ScyllaReadStoreConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ScyllaReadStoreConfig")
            .field("contact_points", &"[redacted]")
            .field("contact_point_count", &self.contact_points.len())
            .field("keyspace", &self.keyspace)
            .finish()
    }
}

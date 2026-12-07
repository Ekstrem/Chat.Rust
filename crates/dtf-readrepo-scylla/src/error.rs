use std::fmt;

use dtf_seedworks::RepositoryError;
use scylla::errors::NewSessionError;

/// Adds the attempted ScyllaDB operation to a driver or mapping error.
///
/// This helper is intended for mapper implementations. Connection setup uses
/// [`map_scylla_connection_error`] instead, which redacts connection details.
pub fn map_scylla_error(operation: &str, error: impl fmt::Display) -> RepositoryError {
    RepositoryError::Failure(format!("ScyllaDB operation '{operation}' failed: {error}"))
}

/// Maps session creation to an explicit failure without exposing contact points.
///
/// The driver's connection error can contain the supplied host strings. Only a
/// stable failure category is retained so accidentally embedding credentials in
/// a contact point cannot leak them into repository errors and subsequent logs.
pub fn map_scylla_connection_error(error: NewSessionError) -> RepositoryError {
    let category = match &error {
        NewSessionError::FailedToResolveAnyHostname(_) => "contact point hostname resolution",
        NewSessionError::EmptyKnownNodesList => "contact point validation",
        NewSessionError::MetadataError(_) => "initial cluster metadata fetch",
        NewSessionError::UseKeyspaceError(_) => "configured keyspace selection",
        _ => "driver session setup",
    };

    RepositoryError::Failure(format!(
        "ScyllaDB session creation failed during {category}; connection details are redacted"
    ))
}

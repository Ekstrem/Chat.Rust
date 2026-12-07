//! Test helpers for QG-702/QG-707 without .NET reflection.

use std::{collections::BTreeSet, future::Future};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoverageError {
    #[error("no tests cover required operations/invariants (QG-702): {0:?}")]
    Missing(Vec<String>),
    #[error("Rebuild result differs from incremental projection (QG-707)")]
    RebuildMismatch,
    #[error("projection is not idempotent: repeated event changed state (QG-707)")]
    NonIdempotentProjection,
}

/// Explicit replacement for reflection-based test discovery in Rust.
#[derive(Debug, Default, Clone)]
pub struct CoverageManifest {
    required: BTreeSet<String>,
    covered: BTreeSet<String>,
}

impl CoverageManifest {
    pub fn require(mut self, name: impl Into<String>) -> Self {
        self.required.insert(name.into());
        self
    }

    pub fn cover(mut self, name: impl Into<String>) -> Self {
        self.covered.insert(name.into());
        self
    }

    pub fn verify(&self) -> Result<(), CoverageError> {
        let missing = self
            .required
            .difference(&self.covered)
            .cloned()
            .collect::<Vec<_>>();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(CoverageError::Missing(missing))
        }
    }
}

pub async fn verify_rebuild_equivalence<T, I, R>(
    incremental: I,
    rebuild: R,
) -> Result<(), CoverageError>
where
    T: PartialEq,
    I: Future<Output = T>,
    R: Future<Output = T>,
{
    if incremental.await == rebuild.await {
        Ok(())
    } else {
        Err(CoverageError::RebuildMismatch)
    }
}

pub async fn verify_projection_idempotency<T, F, A>(
    project_once: F,
    project_again: A,
) -> Result<(), CoverageError>
where
    T: PartialEq,
    F: Future<Output = T>,
    A: Future<Output = T>,
{
    if project_once.await == project_again.await {
        Ok(())
    } else {
        Err(CoverageError::NonIdempotentProjection)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_reports_missing_coverage() {
        let manifest = CoverageManifest::default()
            .require("SendMessage")
            .require("ReadMessage")
            .cover("SendMessage");
        assert_eq!(
            manifest.verify(),
            Err(CoverageError::Missing(vec!["ReadMessage".to_owned()]))
        );
    }

    #[tokio::test]
    async fn projection_behavior_assertions_execute() {
        verify_rebuild_equivalence(async { vec![1, 2] }, async { vec![1, 2] })
            .await
            .unwrap();
        verify_projection_idempotency(async { 10 }, async { 10 })
            .await
            .unwrap();
        assert_eq!(
            verify_rebuild_equivalence(async { 1 }, async { 2 }).await,
            Err(CoverageError::RebuildMismatch)
        );
    }
}

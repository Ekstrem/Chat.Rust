use std::{marker::PhantomData, sync::Arc};

use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, RebuildService, RepositoryError};

use crate::{DomainEventEntry, PostgresEventStore};

pub const DEFAULT_REBUILD_BATCH_SIZE: u32 = 500;
pub const MAX_REBUILD_BATCH_SIZE: u32 = 10_000;

/// Idempotent projection boundary used during rebuilds.
#[async_trait]
pub trait EventProjector: Send + Sync {
    async fn project(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError>;
}

/// Bounded-context-safe, sequential projection replay.
///
/// Unlike the demonstrated .NET implementation, every SQL read filters
/// `BoundedContext`. Keyset pagination bounds memory use and `(Version, Id)`
/// gives a deterministic global order even when timestamps tie. Each
/// `project` call is awaited before reading/applying the next event.
pub struct PostgresRebuildService<BC: BoundedContext> {
    store: PostgresEventStore<BC>,
    projector: Arc<dyn EventProjector>,
    batch_size: u32,
    bounded_context: PhantomData<fn() -> BC>,
}

impl<BC: BoundedContext> PostgresRebuildService<BC> {
    pub fn new(store: PostgresEventStore<BC>, projector: Arc<dyn EventProjector>) -> Self {
        Self {
            store,
            projector,
            batch_size: DEFAULT_REBUILD_BATCH_SIZE,
            bounded_context: PhantomData,
        }
    }

    pub fn with_batch_size(mut self, batch_size: u32) -> Result<Self, RepositoryError> {
        if batch_size == 0 || batch_size > MAX_REBUILD_BATCH_SIZE {
            return Err(RepositoryError::Failure(format!(
                "rebuild batch size must be between 1 and {MAX_REBUILD_BATCH_SIZE}, got {batch_size}"
            )));
        }
        self.batch_size = batch_size;
        Ok(self)
    }
}

#[async_trait]
impl<BC: BoundedContext> RebuildService for PostgresRebuildService<BC> {
    /// Replays the selected context and returns the number of projected events.
    /// Projector idempotency, projection reset, and coordination with live
    /// writes remain application responsibilities. An error stops the replay;
    /// a partial rebuild is never reported as successful.
    async fn rebuild_all(&self) -> Result<u64, RepositoryError> {
        let mut cursor = None;
        let mut projected = 0_u64;

        loop {
            let entries = self
                .store
                .read_rebuild_batch(cursor, self.batch_size)
                .await?;
            if entries.is_empty() {
                return Ok(projected);
            }

            for entry in &entries {
                self.projector.project(entry).await?;
                projected = projected.checked_add(1).ok_or_else(|| {
                    RepositoryError::Failure("rebuild projected-event count overflow".to_owned())
                })?;
            }

            let last = entries.last().expect("a non-empty batch has a last entry");
            cursor = Some((last.version, last.id));
        }
    }
}

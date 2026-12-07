use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, ReadModel, RepositoryError};
use sqlx::PgPool;
use uuid::Uuid;

/// Context-specific SQL and row mapping for one read model.
///
/// This trait is object-safe when used through `async_trait`; repositories hold
/// it as `Arc<dyn PostgresReadModelMapper<BC, RM>>`. Implementations own every
/// persistence decision, including table names, SQL, decoding, and handling of
/// affected-row counts. No database connection is established by this crate's
/// constructors.
#[async_trait]
pub trait PostgresReadModelMapper<BC, RM>: Send + Sync + 'static
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Loads one model by its identifier, returning `Ok(None)` when absent.
    async fn load_by_id(&self, pool: &PgPool, id: Uuid) -> Result<Option<RM>, RepositoryError>;

    /// Inserts or updates the supplied model.
    async fn upsert(&self, pool: &PgPool, model: &RM) -> Result<(), RepositoryError>;

    /// Deletes the model identified by `id`.
    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError>;
}

use async_trait::async_trait;
use dtf_seedworks::{BoundedContext, ReadModel, RepositoryError};
use scylla::client::session::Session;
use uuid::Uuid;

/// Context-specific CQL and row mapping for one ScyllaDB read model.
///
/// This trait is object-safe through `async_trait`; repositories hold it as
/// `Arc<dyn ScyllaReadModelMapper<BC, RM>>`. Implementations own every
/// persistence decision, including table names, explicit CQL, value binding,
/// row decoding, and empty-result handling. The repository never infers CQL
/// from a Rust type name. No connection is established by this trait.
#[async_trait]
pub trait ScyllaReadModelMapper<BC, RM>: Send + Sync + 'static
where
    BC: BoundedContext,
    RM: ReadModel<BC> + Send + Sync + 'static,
{
    /// Loads one model by its identifier, returning `Ok(None)` when absent.
    async fn load_by_id(&self, session: &Session, id: Uuid) -> Result<Option<RM>, RepositoryError>;

    /// Inserts or updates the supplied model using context-owned CQL.
    async fn upsert(&self, session: &Session, model: &RM) -> Result<(), RepositoryError>;

    /// Deletes the model identified by `id` using context-owned CQL.
    async fn delete(&self, session: &Session, id: Uuid) -> Result<(), RepositoryError>;
}

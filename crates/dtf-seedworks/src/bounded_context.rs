/// Stable, serializable description of a bounded context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundedContextDescription {
    pub context_name: &'static str,
    pub microservice_version: i32,
}

/// Marker trait separating domain types of different bounded contexts.
pub trait BoundedContext: Send + Sync + 'static {
    fn description() -> BoundedContextDescription;
}

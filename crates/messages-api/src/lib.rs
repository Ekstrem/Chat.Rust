//! Axum transport for the Chat Single and Budget CQRS deployment profiles.

mod budget_cqrs;
mod controllers;
mod deep_health;
mod identity;
mod jwt;
mod metrics;
mod notifications;
mod replica_query;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use axum::Router;
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{AnemicModelRepository, EventBus, EventBusConsumer};
use messages_application::{AccessVerdictClient, ChatCommands, ChatQueries, ChatQueryRepository};
use messages_domain::{Chat, ChatAnemicModel};
use messages_domain_services::AggregateProvider;
use messages_storage::{
    InMemoryChatStore, MessageEventHandler, MessageEventStoreHandler, PostgresChatStore,
};

pub use budget_cqrs::{
    build_budget_cqrs_host, build_cqrs_command_host, BudgetCqrsHost, BudgetCqrsOptions,
    BudgetCqrsSecurity,
};
pub use deep_health::DeepHealth;
pub use identity::{BudgetCqrsAuth, BudgetCqrsAuthError};
pub use replica_query::{build_replica_query_host, ReplicaQueryHost};

#[derive(Clone)]
pub(crate) struct QueryState {
    queries: Arc<ChatQueries>,
    notifications: Option<notifications::NotificationService>,
    auth: identity::AuthPolicy,
    access_verdict: Option<Arc<dyn AccessVerdictClient>>,
}

#[derive(Clone)]
pub(crate) struct AppState {
    commands: Arc<ChatCommands>,
    queries: Arc<ChatQueries>,
    single_projection_barrier: Option<Arc<InMemoryEventBus<Chat>>>,
    notifications: Option<notifications::NotificationService>,
    auth: identity::AuthPolicy,
    access_verdict: Option<Arc<dyn AccessVerdictClient>>,
}

/// Builds a self-contained Single API with one transactional in-memory store.
///
/// Durable persistence is subscribed before the read projection. Command
/// handlers wait for projection tasks so a following HTTP read is deterministic.
pub async fn build_single_app(allow_anonymous: bool) -> Router {
    let store = Arc::new(InMemoryChatStore::new());
    let bus = Arc::new(InMemoryEventBus::<Chat>::new());

    bus.subscribe(Arc::new(MessageEventStoreHandler::new(store.clone())))
        .await
        .expect("durable in-memory subscription must succeed");
    bus.subscribe(Arc::new(MessageEventHandler::new(store.clone())))
        .await
        .expect("projection in-memory subscription must succeed");

    let repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>> = store.clone();
    let event_bus: Arc<dyn EventBus<Chat>> = bus.clone();
    let provider = Arc::new(AggregateProvider::new(repository.clone(), event_bus));
    let query_repository: Arc<dyn ChatQueryRepository> = store;

    controllers::router(AppState {
        commands: Arc::new(ChatCommands::new(provider, repository)),
        queries: Arc::new(ChatQueries::new(query_repository)),
        single_projection_barrier: Some(bus),
        notifications: None,
        auth: identity::AuthPolicy::LegacyHeaders { allow_anonymous },
        access_verdict: None,
    })
    // No infrastructure behind the in-memory profile: deep health is trivially ready.
    .merge(DeepHealth::default().router())
}

/// Builds the same HTTP contract over PostgreSQL Event Store and Read Store.
/// The InMemory bus is still the Single-process transport; distributed profiles
/// plug in a different EventBus implementation without changing controllers.
pub async fn build_postgres_app(
    command_pool: sqlx::PgPool,
    read_pool: sqlx::PgPool,
    allow_anonymous: bool,
) -> Result<Router, dtf_seedworks::RepositoryError> {
    let deep = DeepHealth::default()
        .postgres("postgres_command", command_pool.clone())
        .postgres("postgres_read", read_pool.clone())
        .router();
    let store = PostgresChatStore::new(command_pool, read_pool);
    store.migrate().await?;
    let bus = Arc::new(InMemoryEventBus::<Chat>::new());
    bus.subscribe(Arc::new(store.durable_handler()))
        .await
        .expect("durable PostgreSQL subscription must succeed");
    bus.subscribe(Arc::new(store.projection_handler()))
        .await
        .expect("projection PostgreSQL subscription must succeed");

    let repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>> = store.repository();
    let event_bus: Arc<dyn EventBus<Chat>> = bus.clone();
    let provider = Arc::new(AggregateProvider::new(repository.clone(), event_bus));
    let query_repository: Arc<dyn ChatQueryRepository> = Arc::new(store.read_store().clone());

    Ok(controllers::router(AppState {
        commands: Arc::new(ChatCommands::new(provider, repository)),
        queries: Arc::new(ChatQueries::new(query_repository)),
        single_projection_barrier: Some(bus),
        notifications: None,
        auth: identity::AuthPolicy::LegacyHeaders { allow_anonymous },
        access_verdict: None,
    })
    .merge(deep))
}

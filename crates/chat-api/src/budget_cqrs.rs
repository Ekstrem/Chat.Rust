use std::{future::Future, num::NonZeroUsize, sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::Router;
use chat_application::{AccessVerdictClient, ChatCommands, ChatQueries, ChatQueryRepository};
use chat_domain::{Chat, ChatAnemicModel};
use chat_domain_services::AggregateProvider;
use chat_storage::{IntegrationEventLog, PostgresChatStore};
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{
    AnemicModelRepository, AsyncDomainEventHandler, DomainEventData, EventBus, EventBusConsumer,
    EventHandlerError, EventHandlerRole, RepositoryError,
};
use sqlx::PgPool;
use tokio::net::TcpListener;

use crate::{
    controllers,
    identity::{AuthPolicy, BudgetCqrsAuth, BudgetCqrsAuthError},
    metrics::MessagesMetrics,
    notifications::NotificationService,
    AppState,
};

/// The authenticated profile always has an AccessControl verdict port. The
/// separate bypass constructor is only for isolated development/benchmarks.
pub struct BudgetCqrsSecurity {
    auth: BudgetCqrsAuth,
    access: Option<Arc<dyn AccessVerdictClient>>,
}

impl BudgetCqrsSecurity {
    pub fn bypass() -> Self {
        Self {
            auth: BudgetCqrsAuth::bypass(),
            access: None,
        }
    }

    pub fn required(
        signing_key: &str,
        access: Arc<dyn AccessVerdictClient>,
    ) -> Result<Self, BudgetCqrsAuthError> {
        Ok(Self {
            auth: BudgetCqrsAuth::required(signing_key)?,
            access: Some(access),
        })
    }

    pub fn is_bypass(&self) -> bool {
        self.auth.is_bypass()
    }
}

/// The all-in-one Messages host for PostgreSQL Budget CQRS. HTTP commands wait
/// for the ordered durable subscribers, not the async Read Store projector.
pub struct BudgetCqrsHost {
    router: Router,
    bus: Arc<InMemoryEventBus<Chat>>,
    storage: PostgresChatStore,
    log: IntegrationEventLog,
    notifications: NotificationService,
}

pub struct BudgetCqrsOptions {
    pub notification_heartbeat: Duration,
    pub max_notification_streams: NonZeroUsize,
}

impl Default for BudgetCqrsOptions {
    fn default() -> Self {
        Self {
            notification_heartbeat: Duration::from_secs(15),
            max_notification_streams: NonZeroUsize::new(128).expect("nonzero constant"),
        }
    }
}

/// Compose the same persistence roles as .NET Messages. The two pools may
/// connect to the same database (Commands and ReadModel are separate schemas).
pub async fn build_budget_cqrs_host(
    command_pool: PgPool,
    read_pool: PgPool,
    options: BudgetCqrsOptions,
    security: BudgetCqrsSecurity,
) -> Result<BudgetCqrsHost, RepositoryError> {
    let log = IntegrationEventLog::new(read_pool.clone());
    let metrics =
        MessagesMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let notifications = NotificationService::new(log.clone(), metrics)
        .with_heartbeat(options.notification_heartbeat)
        .with_max_streams(options.max_notification_streams);
    let storage = PostgresChatStore::new(command_pool, read_pool);
    storage.migrate().await?;

    let bus = Arc::new(InMemoryEventBus::<Chat>::new());
    // The DTF bus awaits these in subscription order and won't schedule
    // projections if a durable subscriber fails.
    bus.subscribe(Arc::new(storage.durable_handler()))
        .await
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;
    bus.subscribe(Arc::new(DurableIntegrationLog(log.clone())))
        .await
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;
    bus.subscribe(Arc::new(storage.projection_handler()))
        .await
        .map_err(|error| RepositoryError::Failure(error.to_string()))?;

    let repository: Arc<dyn AnemicModelRepository<Chat, ChatAnemicModel>> = storage.repository();
    let event_bus: Arc<dyn EventBus<Chat>> = bus.clone();
    let provider = Arc::new(AggregateProvider::new(repository.clone(), event_bus));
    let queries: Arc<dyn ChatQueryRepository> = Arc::new(storage.read_store().clone());
    let router = controllers::router(AppState {
        commands: Arc::new(ChatCommands::new(provider, repository)),
        queries: Arc::new(ChatQueries::new(queries)),
        single_projection_barrier: None,
        notifications: Some(notifications.clone()),
        auth: AuthPolicy::Budget(security.auth),
        access_verdict: security.access,
    });
    Ok(BudgetCqrsHost {
        router,
        bus,
        storage,
        log,
        notifications,
    })
}

impl BudgetCqrsHost {
    /// A clone of the router for loopback or in-process acceptance tests.
    pub fn router(&self) -> Router {
        self.router.clone()
    }

    /// Run one repair pass, e.g. after a process died between the two commits.
    pub async fn repair_notification_log(&self) -> Result<u64, RepositoryError> {
        self.log.recover(self.storage.event_store().clone()).await
    }

    /// Stop HTTP, close SSE subscriptions, then drain the DTF projection queue.
    pub async fn serve(
        self,
        listener: TcpListener,
        stop: impl Future<Output = ()> + Send + 'static,
    ) -> std::io::Result<()> {
        let stop_streams = self.notifications.clone();
        let server = axum::serve(listener, self.router()).with_graceful_shutdown(async move {
            stop.await;
            stop_streams.shutdown();
        });
        let result = tokio::select! {
            result = server => result,
            () = self.periodic_repair() => unreachable!("notification repair is a continuous task"),
        };
        self.notifications.shutdown();
        self.bus.wait_for_idle().await;
        result
    }

    async fn periodic_repair(&self) {
        let mut next = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(2),
            Duration::from_secs(5 * 60),
        );
        next.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            next.tick().await;
            if let Err(error) = self.repair_notification_log().await {
                tracing::error!(%error, "Messages integration log repair failed");
            }
        }
    }
}

struct DurableIntegrationLog(IntegrationEventLog);

#[async_trait]
impl AsyncDomainEventHandler<Chat> for DurableIntegrationLog {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        self.0
            .append(&event)
            .await
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

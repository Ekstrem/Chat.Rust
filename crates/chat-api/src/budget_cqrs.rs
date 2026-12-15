use std::{future::Future, num::NonZeroUsize, sync::Arc, time::Duration};

use async_trait::async_trait;
use axum::{middleware, Router};
use chat_application::{AccessVerdictClient, ChatCommands, ChatQueries, ChatQueryRepository};
use chat_domain::{Chat, ChatAnemicModel};
use chat_domain_services::AggregateProvider;
use chat_storage::{IntegrationEventLog, PostgresChatStore};
use dtf_eventbus_inmemory::InMemoryEventBus;
use dtf_seedworks::{
    AnemicModelRepository, AsyncDomainEventHandler, DomainEventData, EventBus, EventBusConsumer,
    EventHandlerError, EventHandlerRole, RebuildService, RepositoryError,
};
use sqlx::PgPool;
use tokio::net::TcpListener;

use crate::{
    controllers,
    identity::{AuthPolicy, BudgetCqrsAuth, BudgetCqrsAuthError},
    metrics::{observe_http, MessagesMetrics},
    notifications::NotificationService,
    AppState,
};

/// The authenticated profile always has an AccessControl verdict port. The
/// separate bypass constructor is only for isolated development/benchmarks.
pub struct BudgetCqrsSecurity {
    pub(crate) auth: BudgetCqrsAuth,
    pub(crate) access: Option<Arc<dyn AccessVerdictClient>>,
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
    notifications: Option<NotificationService>,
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
    build_host(command_pool, read_pool, Some(options), security).await
}

/// The write side owns both primaries, including projection and compatibility inbox writes.
/// Before binding HTTP, repair read models from the authoritative DTF Event Store.
pub async fn build_cqrs_command_host(
    command_pool: PgPool,
    read_primary: PgPool,
    security: BudgetCqrsSecurity,
) -> Result<BudgetCqrsHost, RepositoryError> {
    let (command, read) = tokio::try_join!(
        write_database(&command_pool, true),
        write_database(&read_primary, false)
    )?;
    if command == read {
        return Err(RepositoryError::Failure(
            "CQRS requires separate Command and Read databases".to_owned(),
        ));
    }
    build_host(command_pool, read_primary, None, security).await
}

async fn write_database(pool: &PgPool, command: bool) -> Result<(String, i64), RepositoryError> {
    // Use the server start instant rather than socket address so network aliases
    // of the same PostgreSQL instance cannot disguise a shared database.
    let (db, instance_started, standby, event_store, read_store): (String, i64, bool, bool, bool) =
        sqlx::query_as(r#"SELECT current_database(), (EXTRACT(EPOCH FROM pg_postmaster_start_time()) * 1000000)::bigint, pg_is_in_recovery(),
                               to_regclass('"Commands"."DomainEvents"') IS NOT NULL,
                               to_regclass('"ReadModel"."messages"') IS NOT NULL"#)
            .fetch_one(pool).await.map_err(|error| RepositoryError::Failure(format!("check CQRS PostgreSQL primary: {error}")))?;
    if standby || (command && read_store) || (!command && event_store) {
        return Err(RepositoryError::Failure(
            "CQRS primary is a standby or has tables from the other store".to_owned(),
        ));
    }
    Ok((db, instance_started))
}

async fn build_host(
    command_pool: PgPool,
    read_pool: PgPool,
    query_options: Option<BudgetCqrsOptions>,
    security: BudgetCqrsSecurity,
) -> Result<BudgetCqrsHost, RepositoryError> {
    let log = IntegrationEventLog::new(read_pool.clone());
    let storage = PostgresChatStore::new(command_pool, read_pool);
    storage.migrate().await?;
    let notifications = if let Some(options) = query_options {
        let metrics =
            MessagesMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
        Some(
            NotificationService::new(log.clone(), metrics)
                .with_heartbeat(options.notification_heartbeat)
                .with_max_streams(options.max_notification_streams),
        )
    } else {
        // Do not truncate: replay idempotently and leave legacy inbox cursors intact.
        let projections = storage.rebuild_service().rebuild_all().await?;
        let pointers = log.recover(storage.event_store().clone()).await?;
        tracing::info!(projections, pointers, "CQRS startup replay completed");
        None
    };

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
    let state = AppState {
        commands: Arc::new(ChatCommands::new(provider, repository)),
        queries: Arc::new(ChatQueries::new(queries)),
        single_projection_barrier: None,
        notifications: notifications.clone(),
        auth: AuthPolicy::Budget(security.auth),
        access_verdict: security.access,
    };
    let router = if let Some(notifications) = &notifications {
        controllers::router(state).route_layer(middleware::from_fn_with_state(
            notifications.metrics().clone(),
            observe_http,
        ))
    } else {
        controllers::command_routes(state).merge(controllers::health_routes())
    };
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
            if let Some(streams) = stop_streams {
                streams.shutdown();
            }
        });
        let result = tokio::select! {
            result = server => result,
            () = self.periodic_repair() => unreachable!("notification repair is a continuous task"),
        };
        if let Some(streams) = &self.notifications {
            streams.shutdown();
        }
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

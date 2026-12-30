//! Query side of the split CQRS profile. It never migrates or writes its database.

use std::{future::Future, sync::Arc};

use axum::{http::StatusCode, routing::get, Router};
use dtf_seedworks::RepositoryError;
use messages_application::ChatQueries;
use messages_storage::{IntegrationEventLog, PostgresChatReadStore};
use sqlx::PgPool;
use tokio::net::TcpListener;

use crate::{
    controllers, identity::AuthPolicy, metrics::MessagesMetrics,
    notifications::NotificationService, BudgetCqrsOptions, BudgetCqrsSecurity, DeepHealth,
    QueryState,
};

pub struct ReplicaQueryHost {
    router: Router,
    notifications: NotificationService,
}

/// The pool must point to a PostgreSQL hot standby of the migrated Read Store.
/// No Event Store, write-primary pool, migration runner or bus is constructed here.
pub async fn build_replica_query_host(
    standby: PgPool,
    options: BudgetCqrsOptions,
    security: BudgetCqrsSecurity,
) -> Result<ReplicaQueryHost, RepositoryError> {
    check_replica(&standby).await?;
    let metrics =
        MessagesMetrics::new().map_err(|error| RepositoryError::Failure(error.to_string()))?;
    let notifications =
        NotificationService::new(IntegrationEventLog::new(standby.clone()), metrics)
            .with_heartbeat(options.notification_heartbeat)
            .with_max_streams(options.max_notification_streams);
    let state = QueryState {
        queries: Arc::new(ChatQueries::new(Arc::new(PostgresChatReadStore::new(
            standby.clone(),
        )))),
        notifications: Some(notifications.clone()),
        auth: AuthPolicy::Budget(security.auth),
        access_verdict: security.access,
    };
    let deep = DeepHealth::default()
        .postgres("postgres_query", standby.clone())
        .router();
    let router = controllers::query_routes(state)
        .route(
            "/health",
            get(move || async move {
                match check_replica(&standby).await {
                    Ok(()) => StatusCode::OK,
                    Err(error) => {
                        tracing::warn!(%error, "Query replica not ready");
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                }
            }),
        )
        .merge(controllers::liveness_route())
        .merge(deep);
    Ok(ReplicaQueryHost {
        router,
        notifications,
    })
}

async fn check_replica(pool: &PgPool) -> Result<(), RepositoryError> {
    let (standby, ready): (bool, bool) = sqlx::query_as(
        r#"SELECT pg_is_in_recovery(),
                  to_regclass('"ReadModel"."messages"') IS NOT NULL
                  AND to_regclass('"ReadModel"."last_read"') IS NOT NULL
                  AND to_regclass('"ReadModel"."integration_events"') IS NOT NULL
                  AND to_regclass('"Commands"."DomainEvents"') IS NULL"#,
    )
    .fetch_one(pool)
    .await
    .map_err(|error| {
        RepositoryError::Failure(format!("check PostgreSQL Read Store replica: {error}"))
    })?;
    if !standby {
        return Err(RepositoryError::Failure(
            "Query requires a PostgreSQL hot standby, not a writable primary".to_owned(),
        ));
    }
    if !ready {
        return Err(RepositoryError::Failure(
            "Query standby must contain the migrated Read Store and no Event Store".to_owned(),
        ));
    }
    Ok(())
}

impl ReplicaQueryHost {
    pub fn router(&self) -> Router {
        self.router.clone()
    }

    pub async fn serve(
        self,
        listener: TcpListener,
        stop: impl Future<Output = ()> + Send + 'static,
    ) -> std::io::Result<()> {
        let stop_streams = self.notifications.clone();
        let result = axum::serve(listener, self.router)
            .with_graceful_shutdown(async move {
                stop.await;
                stop_streams.shutdown();
            })
            .await;
        self.notifications.shutdown();
        result
    }
}

use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use dtf_seedworks::{
    AsyncDomainEventHandler, BoundedContext, DomainEventData, EventBusConsumer, EventBusError,
    EventBusProducer, EventHandlerRole,
};
use tokio::{sync::Mutex, task::JoinSet};

/// An in-memory event bus for one bounded context.
///
/// Subscriptions are ordered. Each publication snapshots that order, awaits all
/// durable handlers sequentially, and only then spawns projection handlers as
/// independent Tokio tasks. Projection failures are logged and do not fail the
/// publication.
pub struct InMemoryEventBus<BC: BoundedContext> {
    handlers: RwLock<Vec<Arc<dyn AsyncDomainEventHandler<BC>>>>,
    projection_tasks: Mutex<JoinSet<()>>,
}

impl<BC: BoundedContext> InMemoryEventBus<BC> {
    pub fn new() -> Self {
        Self {
            handlers: RwLock::new(Vec::new()),
            projection_tasks: Mutex::new(JoinSet::new()),
        }
    }

    /// Waits until all currently tracked projection tasks have finished.
    ///
    /// Projection handler errors and task panics are logged. Callers must stop
    /// publishing before using this method as a graceful-shutdown barrier.
    pub async fn wait_for_idle(&self) {
        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.join_next().await {
            log_projection_task_result(result);
        }
    }
}

impl<BC: BoundedContext> Default for InMemoryEventBus<BC> {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusConsumer<BC> for InMemoryEventBus<BC> {
    async fn subscribe(
        &self,
        handler: Arc<dyn AsyncDomainEventHandler<BC>>,
    ) -> Result<(), EventBusError> {
        self.handlers
            .write()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .push(handler);
        Ok(())
    }
}

#[async_trait]
impl<BC: BoundedContext> EventBusProducer<BC> for InMemoryEventBus<BC> {
    async fn publish(&self, event: DomainEventData<BC>) -> Result<(), EventBusError> {
        let handlers = self
            .handlers
            .read()
            .map_err(|_| EventBusError::Failure("event handler registry lock is poisoned".into()))?
            .clone();
        let (durable, projections): (Vec<_>, Vec<_>) = handlers
            .into_iter()
            .partition(|handler| handler.role() == EventHandlerRole::Durable);
        let event = Arc::new(event);

        for handler in durable {
            handler
                .handle(Arc::clone(&event))
                .await
                .map_err(|error| EventBusError::Failure(error.to_string()))?;
        }

        let mut tasks = self.projection_tasks.lock().await;
        while let Some(result) = tasks.try_join_next() {
            log_projection_task_result(result);
        }
        for handler in projections {
            let event = Arc::clone(&event);
            tasks.spawn(async move {
                if let Err(error) = handler.handle(Arc::clone(&event)).await {
                    tracing::error!(
                        event_id = %event.id,
                        bounded_context = BC::description().context_name,
                        error = %error,
                        "Projection event handler failed"
                    );
                }
            });
        }

        Ok(())
    }
}

fn log_projection_task_result(result: Result<(), tokio::task::JoinError>) {
    if let Err(error) = result {
        tracing::error!(error = %error, "Projection task failed");
    }
}

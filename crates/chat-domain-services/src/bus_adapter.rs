use std::sync::Mutex;

use chat_domain::{Chat, ChatAnemicModel};
use dtf_seedworks::{AggregateResult, DomainEventData, EventBus};
use tokio::sync::oneshot;

use crate::DomainServicesError;

pub(crate) type CompletionSender = oneshot::Sender<Result<(), DomainServicesError>>;

/// Observer of aggregate results. Synchronous by design: BusAdapter starts the
/// asynchronous durable publish and completion resolves only after it finishes.
pub trait AggregateObserver<BC, M>: Send + Sync
where
    BC: dtf_seedworks::BoundedContext,
    M: dtf_seedworks::AnemicModel<BC>,
{
    fn on_next(&self, result: &AggregateResult<BC, M>);
}

pub struct BusAdapter {
    event_bus: std::sync::Arc<dyn EventBus<Chat>>,
    completion: Mutex<Option<CompletionSender>>,
}

impl BusAdapter {
    pub(crate) fn new(
        event_bus: std::sync::Arc<dyn EventBus<Chat>>,
        completion: CompletionSender,
    ) -> Self {
        Self {
            event_bus,
            completion: Mutex::new(Some(completion)),
        }
    }

    fn complete(&self, result: Result<(), DomainServicesError>) {
        if let Some(sender) = self.completion.lock().expect("completion mutex").take() {
            let _ = sender.send(result);
        }
    }

    async fn publish(
        event_bus: std::sync::Arc<dyn EventBus<Chat>>,
        event: DomainEventData<Chat>,
    ) -> Result<(), DomainServicesError> {
        event_bus
            .publish(event)
            .await
            .map_err(|error| DomainServicesError::Publish(error.to_string()))
    }
}

impl AggregateObserver<Chat, ChatAnemicModel> for BusAdapter {
    fn on_next(&self, result: &AggregateResult<Chat, ChatAnemicModel>) {
        if !result.is_publishable() {
            self.complete(Ok(()));
            return;
        }
        let event = match result.try_event() {
            Ok(event) => event,
            Err(error) => {
                self.complete(Err(DomainServicesError::Publish(error.to_string())));
                return;
            }
        };
        let bus = self.event_bus.clone();
        let sender = self.completion.lock().expect("completion mutex").take();
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move {
                    let result = Self::publish(bus, event).await;
                    if let Some(sender) = sender {
                        let _ = sender.send(result);
                    }
                });
            }
            Err(error) => {
                if let Some(sender) = sender {
                    let _ = sender.send(Err(DomainServicesError::Runtime(error.to_string())));
                }
            }
        }
    }
}

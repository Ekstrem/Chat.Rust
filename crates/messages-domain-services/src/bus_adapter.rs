use std::sync::Mutex;

use dtf_seedworks::{AggregateResult, DomainEventData, EventBus};
use messages_domain::{Chat, ChatAnemicModel};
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

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use dtf_eventbus_inmemory::InMemoryEventBus;
    use dtf_seedworks::{
        AsyncDomainEventHandler, EventBusConsumer, EventHandlerError, EventHandlerRole,
    };
    use messages_domain::{Aggregate, ChatAggregate};
    use uuid::Uuid;

    #[derive(Default)]
    struct Capture {
        events: Mutex<Vec<(Uuid, i64, Uuid)>>,
    }

    #[async_trait]
    impl AsyncDomainEventHandler<Chat> for Capture {
        fn role(&self) -> EventHandlerRole {
            EventHandlerRole::Durable
        }

        async fn handle(
            &self,
            event: std::sync::Arc<DomainEventData<Chat>>,
        ) -> Result<(), EventHandlerError> {
            self.events.lock().expect("capture lock").push((
                event.id,
                event.version,
                event.command.correlation_token,
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn warning_result_publishes_event_and_completion() {
        let bus = std::sync::Arc::new(InMemoryEventBus::<Chat>::new());
        let capture = std::sync::Arc::new(Capture::default());
        bus.subscribe(capture.clone()).await.unwrap();
        let (sender, receiver) = oneshot::channel();
        let adapter = BusAdapter::new(bus, sender);
        let token = Uuid::new_v4();
        let result =
            Aggregate::create_legacy_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
                .send_message(
                    &dtf_seedworks::CommandToAggregate::commit(token, "SendMessage", "@BE", 100),
                    "Chat",
                    "@BE",
                    "@DO",
                    "hello",
                    None,
                    None,
                    None,
                );
        let first = result.business_operation_data().model().clone();
        let result = Aggregate::create_legacy_instance(first).add_attachment(
            &dtf_seedworks::CommandToAggregate::commit(token, "AddAttachment", "@BE", 100),
            Uuid::new_v4(),
        );
        assert_eq!(
            result.result(),
            messages_domain::DomainOperationResult::WithWarnings
        );
        let expected = result.try_event().unwrap();
        adapter.on_next(&result);
        receiver.await.unwrap().unwrap();
        let events = capture.events.lock().expect("capture lock");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, expected.id);
        assert_eq!(events[0].1, expected.version);
        assert_eq!(events[0].2, token);
    }
}

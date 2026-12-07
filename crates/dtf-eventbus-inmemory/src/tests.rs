use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::Duration,
};

use async_trait::async_trait;
use dtf_seedworks::{
    empty_changed_values, AsyncDomainEventHandler, BoundedContext, BoundedContextDescription,
    CommandToAggregate, DomainEventData, DomainOperationResult, EventBusConsumer, EventBusProducer,
    EventHandlerError, EventHandlerRole,
};
use tokio::{sync::Notify, time::timeout};
use uuid::Uuid;

use crate::InMemoryEventBus;

struct TestContext;

impl BoundedContext for TestContext {
    fn description() -> BoundedContextDescription {
        BoundedContextDescription {
            context_name: "Test",
            microservice_version: 1,
        }
    }
}

fn event() -> DomainEventData<TestContext> {
    DomainEventData::new(
        Uuid::new_v4(),
        0,
        CommandToAggregate::commit(Uuid::new_v4(), "TestCommand", "TestSubject", 1),
        empty_changed_values(),
        DomainOperationResult::Success,
        String::new(),
    )
}

type Calls = Arc<StdMutex<Vec<&'static str>>>;

struct RecordingHandler {
    name: &'static str,
    role: EventHandlerRole,
    calls: Calls,
    failure: Option<&'static str>,
}

impl RecordingHandler {
    fn new(name: &'static str, role: EventHandlerRole, calls: Calls) -> Self {
        Self {
            name,
            role,
            calls,
            failure: None,
        }
    }

    fn failing(name: &'static str, role: EventHandlerRole, calls: Calls) -> Self {
        Self {
            name,
            role,
            calls,
            failure: Some("handler failed"),
        }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<TestContext> for RecordingHandler {
    fn role(&self) -> EventHandlerRole {
        self.role
    }

    async fn handle(
        &self,
        _event: Arc<DomainEventData<TestContext>>,
    ) -> Result<(), EventHandlerError> {
        self.calls.lock().unwrap().push(self.name);
        match self.failure {
            Some(message) => Err(EventHandlerError::Failure(message.into())),
            None => Ok(()),
        }
    }
}

#[tokio::test]
async fn durable_handlers_precede_projections_and_keep_subscription_order() {
    let bus = InMemoryEventBus::new();
    let calls = Calls::default();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "durable-1",
        EventHandlerRole::Durable,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "projection-1",
        EventHandlerRole::Projection,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "durable-2",
        EventHandlerRole::Durable,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "projection-2",
        EventHandlerRole::Projection,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();

    bus.publish(event()).await.unwrap();
    bus.wait_for_idle().await;

    let calls = calls.lock().unwrap();
    assert_eq!(&calls[..2], &["durable-1", "durable-2"]);
    let mut projections = calls[2..].to_vec();
    projections.sort_unstable();
    assert_eq!(projections, ["projection-1", "projection-2"]);
}

#[tokio::test]
async fn durable_failure_is_returned_and_blocks_later_handlers_and_projections() {
    let bus = InMemoryEventBus::new();
    let calls = Calls::default();
    for (name, failing) in [
        ("durable-before", false),
        ("durable-failure", true),
        ("durable-after", false),
    ] {
        let handler = if failing {
            RecordingHandler::failing(name, EventHandlerRole::Durable, Arc::clone(&calls))
        } else {
            RecordingHandler::new(name, EventHandlerRole::Durable, Arc::clone(&calls))
        };
        bus.subscribe(Arc::new(handler)).await.unwrap();
    }
    bus.subscribe(Arc::new(RecordingHandler::new(
        "projection",
        EventHandlerRole::Projection,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();

    let error = bus.publish(event()).await.unwrap_err();
    assert!(error.to_string().contains("handler failed"));
    bus.wait_for_idle().await;

    assert_eq!(
        *calls.lock().unwrap(),
        ["durable-before", "durable-failure"]
    );
}

#[tokio::test]
async fn projection_failure_does_not_fail_publish_or_other_projections() {
    let bus = InMemoryEventBus::new();
    let calls = Calls::default();
    bus.subscribe(Arc::new(RecordingHandler::failing(
        "projection-failure",
        EventHandlerRole::Projection,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "projection-success",
        EventHandlerRole::Projection,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();

    bus.publish(event()).await.unwrap();
    bus.wait_for_idle().await;

    let mut calls = calls.lock().unwrap().clone();
    calls.sort_unstable();
    assert_eq!(calls, ["projection-failure", "projection-success"]);
}

struct GatedDurable {
    started: Arc<Notify>,
    release: Arc<Notify>,
    calls: Calls,
}

#[async_trait]
impl AsyncDomainEventHandler<TestContext> for GatedDurable {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(
        &self,
        _event: Arc<DomainEventData<TestContext>>,
    ) -> Result<(), EventHandlerError> {
        self.calls.lock().unwrap().push("durable-first-started");
        self.started.notify_one();
        self.release.notified().await;
        self.calls.lock().unwrap().push("durable-first-finished");
        Ok(())
    }
}

#[tokio::test]
async fn durable_handlers_are_awaited_sequentially() {
    let bus = Arc::new(InMemoryEventBus::new());
    let calls = Calls::default();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    bus.subscribe(Arc::new(GatedDurable {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        calls: Arc::clone(&calls),
    }))
    .await
    .unwrap();
    bus.subscribe(Arc::new(RecordingHandler::new(
        "durable-second",
        EventHandlerRole::Durable,
        Arc::clone(&calls),
    )))
    .await
    .unwrap();

    let publisher = Arc::clone(&bus);
    let publication = tokio::spawn(async move { publisher.publish(event()).await });
    timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("first durable handler did not start");
    assert_eq!(*calls.lock().unwrap(), ["durable-first-started"]);
    assert!(!publication.is_finished());

    release.notify_one();
    timeout(Duration::from_secs(1), publication)
        .await
        .expect("publication did not finish")
        .unwrap()
        .unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "durable-first-started",
            "durable-first-finished",
            "durable-second",
        ]
    );
}

struct BlockingProjection {
    started: Arc<Notify>,
    release: Arc<Notify>,
    finished: Arc<AtomicBool>,
}

#[async_trait]
impl AsyncDomainEventHandler<TestContext> for BlockingProjection {
    async fn handle(
        &self,
        _event: Arc<DomainEventData<TestContext>>,
    ) -> Result<(), EventHandlerError> {
        self.started.notify_one();
        self.release.notified().await;
        self.finished.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test]
async fn publish_does_not_await_projection_and_wait_for_idle_drains_it() {
    let bus = InMemoryEventBus::new();
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let finished = Arc::new(AtomicBool::new(false));
    bus.subscribe(Arc::new(BlockingProjection {
        started: Arc::clone(&started),
        release: Arc::clone(&release),
        finished: Arc::clone(&finished),
    }))
    .await
    .unwrap();

    timeout(Duration::from_secs(1), bus.publish(event()))
        .await
        .expect("publish must not wait for the projection")
        .unwrap();
    timeout(Duration::from_secs(1), started.notified())
        .await
        .expect("projection did not start");
    assert!(!finished.load(Ordering::Acquire));

    assert!(
        timeout(Duration::from_millis(50), bus.wait_for_idle())
            .await
            .is_err(),
        "wait_for_idle returned while the projection was blocked"
    );

    release.notify_one();
    timeout(Duration::from_secs(1), bus.wait_for_idle())
        .await
        .expect("wait_for_idle did not drain the released projection");
    assert!(finished.load(Ordering::Acquire));

    timeout(Duration::from_millis(100), bus.wait_for_idle())
        .await
        .expect("an idle bus must remain awaitable");
}

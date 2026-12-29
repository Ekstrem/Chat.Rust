use tokio::sync::broadcast;

use crate::RegistryStoredEvent;

/// Per-process fanout. There is intentionally no cross-replica transport.
#[derive(Clone)]
pub struct RegistryEventHub {
    sender: broadcast::Sender<RegistryStoredEvent>,
}

impl RegistryEventHub {
    pub fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self { sender }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RegistryStoredEvent> {
        self.sender.subscribe()
    }

    pub fn publish(&self, event: RegistryStoredEvent) {
        let _ = self.sender.send(event);
    }
}

#[cfg(test)]
mod tests {
    use agents_internal_contracts::AgentRegistryEvent;
    use tokio::sync::broadcast::error::{RecvError, TryRecvError};
    use uuid::Uuid;

    use super::*;

    fn event(version: i64) -> RegistryStoredEvent {
        RegistryStoredEvent {
            sequence: version,
            event: AgentRegistryEvent {
                event_id: Uuid::new_v4(),
                event_type: AgentRegistryEvent::REGISTERED_TYPE.into(),
                occurred_at: version,
                version,
                product: "Chat".into(),
                role: "@BE".into(),
                session_id: Some("s".into()),
                registered_at: Some(version),
                correlation_id: Some(Uuid::new_v4()),
            },
        }
    }

    #[tokio::test]
    async fn bounded_hub_reports_lag_and_does_not_publish_to_other_hubs() {
        let hub = RegistryEventHub::new(2);
        let other = RegistryEventHub::new(2);
        let mut receiver = hub.subscribe();
        let mut other_receiver = other.subscribe();
        for version in 0..3 {
            hub.publish(event(version));
        }
        assert!(matches!(receiver.recv().await, Err(RecvError::Lagged(_))));
        assert!(matches!(
            other_receiver.try_recv(),
            Err(TryRecvError::Empty)
        ));
    }
}

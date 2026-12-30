use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use dtf_seedworks::{
    AnemicModelRepository, AsyncDomainEventHandler, CommandToAggregate, DomainEventData,
    EventHandlerError, EventHandlerRole, RebuildService, RepositoryError, ValueObjectMap,
};
use messages_application::{ChatQueryRepository, InboxPage, SearchQuery};
use messages_domain::{Chat, ChatAnemicModel, DomainOperationResult};
use messages_internal_contracts::{
    deterministic_id, InboxRowReadModel, LastReadReadModel, MessageReadModel,
};
use uuid::Uuid;

use crate::{apply_event, build_inbox_rows, build_message, search_matches};

struct StoredChatEvent {
    id: Uuid,
    acted_on_version: i64,
    command: CommandToAggregate,
    changed_value_objects: ValueObjectMap,
    result: DomainOperationResult,
    reason: String,
}

impl StoredChatEvent {
    fn from_event(event: &DomainEventData<Chat>) -> Self {
        Self {
            id: event.id,
            acted_on_version: event.version,
            command: event.command.clone(),
            changed_value_objects: event.changed_value_objects.clone(),
            result: event.result,
            reason: event.reason.clone(),
        }
    }

    fn to_event(&self) -> DomainEventData<Chat> {
        DomainEventData::new(
            self.id,
            self.acted_on_version,
            self.command.clone(),
            self.changed_value_objects.clone(),
            self.result,
            self.reason.clone(),
        )
    }
}

#[derive(Default)]
struct State {
    events: Vec<StoredChatEvent>,
    messages: HashMap<Uuid, MessageReadModel>,
    inbox: HashMap<Uuid, InboxRowReadModel>,
    cursors: HashMap<Uuid, LastReadReadModel>,
}

/// Transactional in-memory implementation of the Single deployment profile.
#[derive(Default)]
pub struct InMemoryChatStore {
    state: RwLock<State>,
}

impl InMemoryChatStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn event_count(&self) -> usize {
        self.state.read().expect("store lock").events.len()
    }

    pub fn correlation_event_count(&self, correlation_token: Uuid) -> usize {
        self.state
            .read()
            .expect("store lock")
            .events
            .iter()
            .filter(|event| event.command.correlation_token == correlation_token)
            .count()
    }

    pub fn message(&self, id: Uuid) -> Option<MessageReadModel> {
        self.state
            .read()
            .expect("store lock")
            .messages
            .get(&id)
            .cloned()
    }

    fn append(&self, event: &DomainEventData<Chat>) -> Result<(), RepositoryError> {
        let mut state = self.state.write().expect("store lock");
        if let Some(stored) = state
            .events
            .iter()
            .find(|stored| stored.command.correlation_token == event.command.correlation_token)
        {
            if stored.id == event.id && stored.command.version == event.command.version {
                return Ok(());
            }
            // Fail durable dispatch so the losing candidate never reaches the projector.
            return Err(RepositoryError::Failure(
                "correlation token is already assigned to another event".to_owned(),
            ));
        }
        let actual = state
            .events
            .iter()
            .filter(|stored| stored.id == event.id)
            .map(|stored| stored.command.version)
            .max()
            .unwrap_or(0);
        if actual != event.version {
            return Err(RepositoryError::Concurrency {
                aggregate_id: event.id,
                expected: event.version,
                actual,
            });
        }
        state.events.push(StoredChatEvent::from_event(event));
        Ok(())
    }

    fn rehydrate(&self, id: Uuid, through_version: Option<i64>) -> Vec<ChatAnemicModel> {
        let state = self.state.read().expect("store lock");
        let mut events = state
            .events
            .iter()
            .filter(|event| {
                event.id == id
                    && through_version.is_none_or(|version| event.command.version <= version)
            })
            .map(StoredChatEvent::to_event)
            .collect::<Vec<_>>();
        events.sort_by_key(|event| event.command.version);
        let mut model = ChatAnemicModel::default_empty(id);
        let mut states = Vec::with_capacity(events.len());
        for event in events {
            apply_event(&mut model, &event);
            states.push(model.clone());
        }
        states
    }

    fn project(&self, event: &DomainEventData<Chat>) -> Result<(), RepositoryError> {
        let mut state = self.state.write().expect("store lock");
        let projected_version = state.messages.get(&event.id).map_or(0, |row| row.version);
        if projected_version >= event.command.version {
            return Ok(());
        }
        if projected_version > event.version {
            return Err(RepositoryError::Concurrency {
                aggregate_id: event.id,
                expected: event.version,
                actual: projected_version,
            });
        }
        if projected_version < event.version {
            // Live delivery can reach the projector out of order. Compensate only
            // from the durable history of this aggregate, before exposing any rows.
            let mut prefix = state
                .events
                .iter()
                .filter(|stored| {
                    stored.id == event.id
                        && stored.command.version > projected_version
                        && stored.command.version <= event.version
                })
                .map(StoredChatEvent::to_event)
                .collect::<Vec<_>>();
            prefix.sort_unstable_by_key(|stored| stored.command.version);

            let mut predecessor = projected_version;
            for stored in &prefix {
                if stored.version != predecessor {
                    return Err(RepositoryError::Concurrency {
                        aggregate_id: event.id,
                        expected: stored.version,
                        actual: predecessor,
                    });
                }
                predecessor = stored.command.version;
            }
            if predecessor != event.version {
                return Err(RepositoryError::Concurrency {
                    aggregate_id: event.id,
                    expected: event.version,
                    actual: predecessor,
                });
            }
            for stored in &prefix {
                Self::project_ordered(&mut state, stored);
            }
        }
        Self::project_ordered(&mut state, event);
        Ok(())
    }

    fn project_ordered(state: &mut State, event: &DomainEventData<Chat>) {
        let existing = state.messages.get(&event.id);
        if existing.is_some_and(|row| row.version >= event.command.version) {
            return;
        }
        let message = build_message(event, existing);
        let command_name = event.command.command_name.as_str();
        state.messages.insert(message.id, message.clone());

        if command_name == "SendMessage" {
            for mut row in build_inbox_rows(&message) {
                let existing = state.inbox.values().find(|existing| {
                    existing.product == row.product
                        && existing.role == row.role
                        && existing.message_id == row.message_id
                });
                if let Some(existing) = existing {
                    row.id = existing.id;
                    row.read_at = existing.read_at;
                }
                state.inbox.insert(row.id, row);
            }
        }
        if command_name == "ReadMessage" {
            for receipt in &message.read_receipts {
                let matching = state
                    .inbox
                    .iter_mut()
                    .find(|(_, row)| {
                        row.product.as_deref() == Some(receipt.product.as_str())
                            && row.role == receipt.role
                            && row.message_id == message.id
                    })
                    .map(|(_, row)| row);
                if let Some(row) = matching {
                    row.read_at = Some(receipt.moment);
                }

                let cursor = state.cursors.values_mut().find(|cursor| {
                    cursor.role == receipt.role && cursor.product == receipt.product
                });
                match cursor {
                    Some(cursor)
                        if cursor
                            .last_read_at
                            .is_none_or(|value| value < receipt.moment) =>
                    {
                        cursor.last_read_at = Some(receipt.moment);
                    }
                    Some(_) => {}
                    None => {
                        let cursor = LastReadReadModel {
                            id: deterministic_id(&["last_read", &receipt.product, &receipt.role]),
                            product: receipt.product.clone(),
                            role: receipt.role.clone(),
                            last_read_at: Some(receipt.moment),
                        };
                        state.cursors.insert(cursor.id, cursor);
                    }
                }
            }
        }
    }
}

#[async_trait]
impl AnemicModelRepository<Chat, ChatAnemicModel> for InMemoryChatStore {
    async fn get_by_id(&self, id: Uuid) -> Result<Vec<ChatAnemicModel>, RepositoryError> {
        Ok(self.rehydrate(id, None))
    }

    async fn get_by_id_and_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Option<ChatAnemicModel>, RepositoryError> {
        Ok(self.rehydrate(id, Some(version)).last().cloned())
    }

    async fn get_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<ChatAnemicModel>, RepositoryError> {
        let target = self
            .state
            .read()
            .expect("store lock")
            .events
            .iter()
            .find(|event| event.command.correlation_token == correlation_token)
            .map(|event| (event.id, event.command.version));
        match target {
            Some((id, version)) => self.get_by_id_and_version(id, version).await,
            None => Ok(None),
        }
    }
}

#[async_trait]
impl ChatQueryRepository for InMemoryChatStore {
    async fn inbox_page(
        &self,
        role: &str,
        product: Option<&str>,
        since: Option<i64>,
    ) -> Result<InboxPage, RepositoryError> {
        let state = self.state.read().expect("store lock");
        let matching = state.inbox.values().filter(|row| match product {
            Some(product) => {
                row.product.as_deref() == Some(product) && (row.role == role || row.role == "ALL")
            }
            None => row.role == role,
        });
        let mut page = InboxPage::default();
        for row in matching {
            page.store_version = page.store_version.max(row.version);
            if since.is_none_or(|cursor| row.timestamp > cursor) {
                page.unread.push(row.clone());
            }
        }
        Ok(page)
    }

    async fn cursor(
        &self,
        role: &str,
        product: &str,
    ) -> Result<Option<LastReadReadModel>, RepositoryError> {
        Ok(self
            .state
            .read()
            .expect("store lock")
            .cursors
            .values()
            .find(|cursor| cursor.role == role && cursor.product == product)
            .cloned())
    }

    async fn upsert_cursor(&self, cursor: LastReadReadModel) -> Result<(), RepositoryError> {
        let mut state = self.state.write().expect("store lock");
        if let Some(current) = state
            .cursors
            .values_mut()
            .find(|current| current.product == cursor.product && current.role == cursor.role)
        {
            current.last_read_at = current.last_read_at.max(cursor.last_read_at);
        } else {
            state.cursors.insert(cursor.id, cursor);
        }
        Ok(())
    }

    async fn recent_messages(
        &self,
        since: i64,
        limit: i32,
        product: Option<&str>,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let state = self.state.read().expect("store lock");
        let mut rows = state
            .messages
            .values()
            .filter(|row| row.timestamp > since)
            .filter(|row| product.is_none_or(|value| row.product == value))
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by_key(|row| std::cmp::Reverse(row.timestamp));
        rows.truncate(if limit <= 0 { 200 } else { limit as usize });
        Ok(rows)
    }

    async fn search_messages(
        &self,
        query: &SearchQuery,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let state = self.state.read().expect("store lock");
        let mut rows = state
            .messages
            .values()
            .filter(|row| search_matches(row, query))
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by_key(|row| std::cmp::Reverse(row.timestamp));
        rows.truncate(if query.limit <= 0 {
            100
        } else {
            query.limit as usize
        });
        Ok(rows)
    }

    async fn last_timestamp(&self) -> Result<i64, RepositoryError> {
        Ok(self
            .state
            .read()
            .expect("store lock")
            .messages
            .values()
            .map(|row| row.timestamp)
            .max()
            .unwrap_or(0))
    }

    async fn scan_messages(
        &self,
        product: Option<&str>,
        since: Option<i64>,
        role: Option<&str>,
        limit: i32,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let state = self.state.read().expect("store lock");
        let mut rows = state
            .messages
            .values()
            .filter(|row| product.is_none_or(|value| row.product == value))
            .filter(|row| since.is_none_or(|value| row.timestamp > value))
            .filter(|row| role.is_none_or(|value| row.role == value))
            .cloned()
            .collect::<Vec<_>>();
        rows.sort_by_key(|row| row.timestamp);
        rows.truncate(limit as usize);
        Ok(rows)
    }
}

#[async_trait]
impl RebuildService for InMemoryChatStore {
    async fn rebuild_all(&self) -> Result<u64, RepositoryError> {
        let mut state = self.state.write().expect("store lock");
        state.messages.clear();
        state.inbox.clear();
        // Cursors may be advanced by read_inbox itself and are not fully derivable
        // from domain events; preserve them rather than moving users backwards.
        let mut events = state
            .events
            .iter()
            .map(StoredChatEvent::to_event)
            .collect::<Vec<_>>();
        events.sort_by(|left, right| {
            left.command
                .version
                .cmp(&right.command.version)
                .then_with(|| left.id.cmp(&right.id))
        });
        for event in &events {
            Self::project_ordered(&mut state, event);
        }
        Ok(events.len() as u64)
    }
}

pub struct MessageEventStoreHandler {
    store: Arc<InMemoryChatStore>,
}

impl MessageEventStoreHandler {
    pub fn new(store: Arc<InMemoryChatStore>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for MessageEventStoreHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Durable
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        self.store
            .append(&event)
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

pub struct MessageEventHandler {
    store: Arc<InMemoryChatStore>,
}

impl MessageEventHandler {
    pub fn new(store: Arc<InMemoryChatStore>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for MessageEventHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        self.store
            .project(&event)
            .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

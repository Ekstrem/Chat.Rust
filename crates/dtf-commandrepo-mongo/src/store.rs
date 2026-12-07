use std::marker::PhantomData;

use async_trait::async_trait;
use bson::{doc, Document};
use dtf_commandrepo_core::{DomainEventEntry, EventRecordStore};
use dtf_seedworks::{
    BoundedContext, CommandRepository, DomainEventData, JsonEnvelopeValueObjectSerializer,
    RepositoryError,
};
use futures_util::TryStreamExt;
use mongodb::{
    options::{FindOneOptions, FindOptions},
    Client, Collection, Database,
};
use uuid::Uuid;

use crate::{
    duplicate_key_kind, event_index_models, DomainEventDocument, DuplicateKeyKind, MongoError,
    MongoEventStoreOptions,
};

/// Async MongoDB event store bound to one bounded context.
///
/// Appends are single-document writes and do not require transactions or a
/// replica set. A partial unique `(Id, ActedOnVersion)` index is the optimistic
/// fence for concurrent Rust writers; unique `(Id, Version)` and global
/// `CorrelationToken` indexes preserve stream and idempotency invariants.
pub struct MongoEventStore<BC: BoundedContext> {
    events: Collection<DomainEventDocument>,
    serializer: JsonEnvelopeValueObjectSerializer,
    bounded_context: PhantomData<fn() -> BC>,
}

impl<BC: BoundedContext> Clone for MongoEventStore<BC> {
    fn clone(&self) -> Self {
        Self {
            events: self.events.clone(),
            serializer: self.serializer.clone(),
            bounded_context: PhantomData,
        }
    }
}

impl<BC: BoundedContext> MongoEventStore<BC> {
    /// Creates a store with the .NET defaults (`EventStore`, no prefix).
    pub fn new(client: &Client, serializer: JsonEnvelopeValueObjectSerializer) -> Self {
        Self::with_options(client, MongoEventStoreOptions::default(), serializer)
    }

    pub fn with_options(
        client: &Client,
        options: MongoEventStoreOptions,
        serializer: JsonEnvelopeValueObjectSerializer,
    ) -> Self {
        let database = client.database(&options.database_name);
        let events = database.collection::<DomainEventDocument>(&options.events_collection_name());
        Self::from_collection(events, serializer)
    }

    /// Creates a store from an existing database handle and collection prefix.
    pub fn from_database(
        database: &Database,
        collection_prefix: &str,
        serializer: JsonEnvelopeValueObjectSerializer,
    ) -> Self {
        let collection_name = format!("{collection_prefix}DomainEvents");
        Self::from_collection(
            database.collection::<DomainEventDocument>(&collection_name),
            serializer,
        )
    }

    fn from_collection(
        events: Collection<DomainEventDocument>,
        serializer: JsonEnvelopeValueObjectSerializer,
    ) -> Self {
        Self {
            events,
            serializer,
            bounded_context: PhantomData,
        }
    }

    pub fn events(&self) -> &Collection<DomainEventDocument> {
        &self.events
    }

    pub fn serializer(&self) -> &JsonEnvelopeValueObjectSerializer {
        &self.serializer
    }

    pub fn bounded_context_name() -> &'static str {
        BC::description().context_name
    }

    /// Creates all required indexes. Existing duplicate data is reported by the
    /// server instead of being silently accepted or deleted.
    pub async fn ensure_indexes(&self) -> Result<(), MongoError> {
        self.events
            .create_indexes(event_index_models(), None)
            .await
            .map_err(|error| MongoError::driver("create event indexes", error))?;
        Ok(())
    }

    /// Appends an event with optimistic concurrency and correlation-token
    /// idempotency. Repeating the same aggregate id/resulting version/token is
    /// successful; reusing a token for another event is an explicit error.
    pub async fn save(&self, event: &DomainEventData<BC>) -> Result<(), MongoError> {
        let entry = DomainEventEntry::from_event(event, &self.serializer)?;

        if let Some(existing) = self
            .find_correlated(event.command.correlation_token, false)
            .await?
        {
            return if same_event(&existing, &entry) {
                Ok(())
            } else {
                Err(MongoError::DuplicateCorrelationToken {
                    correlation_token: entry.correlation_token,
                })
            };
        }

        let actual = self.current_version(event.id).await?;
        if actual != event.version {
            return Err(MongoError::Concurrency {
                aggregate_id: event.id,
                expected: event.version,
                actual,
            });
        }

        let document = DomainEventDocument::for_append(entry.clone(), event.version);
        match self.events.insert_one(document, None).await {
            Ok(_) => {
                tracing::debug!(
                    aggregate_id = %event.id,
                    resulting_version = event.command.version,
                    bounded_context = Self::bounded_context_name(),
                    "MongoDB domain event appended"
                );
                Ok(())
            }
            Err(error) => {
                let Some(kind) = duplicate_key_kind(&error) else {
                    return Err(MongoError::driver("insert domain event", error));
                };
                self.resolve_duplicate(kind, &entry, event.version).await
            }
        }
    }

    /// Loads and deserializes a complete stream in resulting-version order.
    /// See the crate-level .NET version/reason compatibility note in the core
    /// crate: the original acted-on version and reason are not restored.
    pub async fn load(&self, id: Uuid) -> Result<Vec<DomainEventData<BC>>, MongoError> {
        self.load_entries(id)
            .await?
            .iter()
            .map(|entry| {
                entry
                    .to_event::<BC>(&self.serializer)
                    .map_err(MongoError::from)
            })
            .collect()
    }

    /// Loads raw .NET-compatible records for one aggregate and bounded context.
    pub async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, MongoError> {
        self.fetch_entries(doc! {
            "Id": id,
            "BoundedContext": Self::bounded_context_name(),
        })
        .await
    }

    /// Loads history through the requested resulting version (inclusive).
    pub async fn load_entries_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<DomainEventEntry>, MongoError> {
        self.fetch_entries(doc! {
            "Id": id,
            "BoundedContext": Self::bounded_context_name(),
            "Version": { "$lte": version },
        })
        .await
    }

    /// Finds the correlated event in this bounded context. Sorting also makes
    /// reads deterministic if legacy data was written before the unique index.
    pub async fn get_entry_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventEntry>, MongoError> {
        self.find_correlated(correlation_token, true).await
    }

    /// Deserializes the event associated with a correlation token.
    pub async fn get_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventData<BC>>, MongoError> {
        self.get_entry_by_correlation_token(correlation_token)
            .await?
            .map(|entry| {
                entry
                    .to_event::<BC>(&self.serializer)
                    .map_err(MongoError::from)
            })
            .transpose()
    }

    pub async fn event_count(&self, id: Uuid) -> Result<u64, MongoError> {
        self.events
            .count_documents(
                doc! {
                    "Id": id,
                    "BoundedContext": Self::bounded_context_name(),
                },
                None,
            )
            .await
            .map_err(|error| MongoError::driver("count aggregate events", error))
    }

    /// Returns the latest resulting version, or zero for an absent stream.
    pub async fn current_version(&self, id: Uuid) -> Result<i64, MongoError> {
        let latest = self
            .events
            .find_one(
                doc! {
                    "Id": id,
                    "BoundedContext": Self::bounded_context_name(),
                },
                FindOneOptions::builder()
                    .sort(doc! { "Version": -1 })
                    .build(),
            )
            .await
            .map_err(|error| MongoError::driver("read current aggregate version", error))?;
        Ok(latest.map_or(0, |document| document.version))
    }

    async fn fetch_entries(&self, filter: Document) -> Result<Vec<DomainEventEntry>, MongoError> {
        let mut cursor = self
            .events
            .find(
                filter,
                FindOptions::builder().sort(doc! { "Version": 1 }).build(),
            )
            .await
            .map_err(|error| MongoError::driver("load aggregate event stream", error))?;
        let mut entries = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| MongoError::driver("decode aggregate event stream", error))?
        {
            entries.push(document.into_entry());
        }
        Ok(entries)
    }

    async fn find_correlated(
        &self,
        correlation_token: Uuid,
        scoped_to_context: bool,
    ) -> Result<Option<DomainEventEntry>, MongoError> {
        let mut filter = doc! { "CorrelationToken": correlation_token };
        if scoped_to_context {
            filter.insert("BoundedContext", Self::bounded_context_name());
        }
        self.events
            .find_one(
                filter,
                FindOneOptions::builder()
                    .sort(doc! { "Version": 1, "Id": 1 })
                    .build(),
            )
            .await
            .map(|document| document.map(DomainEventDocument::into_entry))
            .map_err(|error| MongoError::driver("load event by correlation token", error))
    }

    async fn resolve_duplicate(
        &self,
        kind: DuplicateKeyKind,
        entry: &DomainEventEntry,
        expected: i64,
    ) -> Result<(), MongoError> {
        // A concurrent retry can lose the unique-index race. It is still a
        // successful idempotent append if the persisted event is identical for
        // the storage contract's id/version/token identity.
        if let Some(existing) = self.find_correlated(entry.correlation_token, false).await? {
            return if same_event(&existing, entry) {
                Ok(())
            } else {
                Err(MongoError::DuplicateCorrelationToken {
                    correlation_token: entry.correlation_token,
                })
            };
        }

        let actual = match kind {
            DuplicateKeyKind::AggregateVersion | DuplicateKeyKind::ActedOnVersion => {
                self.current_version(entry.id).await?
            }
            DuplicateKeyKind::CorrelationToken | DuplicateKeyKind::Unknown => entry.version,
        };
        Err(duplicate_error(kind, entry, expected, actual))
    }
}

fn duplicate_error(
    kind: DuplicateKeyKind,
    entry: &DomainEventEntry,
    expected: i64,
    actual: i64,
) -> MongoError {
    match kind {
        DuplicateKeyKind::AggregateVersion | DuplicateKeyKind::ActedOnVersion => {
            MongoError::Concurrency {
                aggregate_id: entry.id,
                expected,
                actual,
            }
        }
        DuplicateKeyKind::CorrelationToken => MongoError::DuplicateCorrelationToken {
            correlation_token: entry.correlation_token,
        },
        DuplicateKeyKind::Unknown => MongoError::DuplicateKey {
            aggregate_id: entry.id,
            version: entry.version,
            correlation_token: entry.correlation_token,
        },
    }
}

fn same_event(existing: &DomainEventEntry, candidate: &DomainEventEntry) -> bool {
    existing.id == candidate.id
        && existing.version == candidate.version
        && existing.bounded_context == candidate.bounded_context
        && existing.correlation_token == candidate.correlation_token
}

#[async_trait]
impl<BC: BoundedContext> CommandRepository<BC> for MongoEventStore<BC> {
    async fn save_event(&self, event: &DomainEventData<BC>) -> Result<(), RepositoryError> {
        self.save(event).await.map_err(RepositoryError::from)
    }

    async fn load_events(&self, id: Uuid) -> Result<Vec<DomainEventData<BC>>, RepositoryError> {
        self.load(id).await.map_err(RepositoryError::from)
    }
}

#[async_trait]
impl<BC: BoundedContext> EventRecordStore<BC> for MongoEventStore<BC> {
    async fn load_entries(&self, id: Uuid) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        MongoEventStore::load_entries(self, id)
            .await
            .map_err(RepositoryError::from)
    }

    async fn load_entries_through_version(
        &self,
        id: Uuid,
        version: i64,
    ) -> Result<Vec<DomainEventEntry>, RepositoryError> {
        MongoEventStore::load_entries_through_version(self, id, version)
            .await
            .map_err(RepositoryError::from)
    }

    async fn get_entry_by_correlation_token(
        &self,
        correlation_token: Uuid,
    ) -> Result<Option<DomainEventEntry>, RepositoryError> {
        MongoEventStore::get_entry_by_correlation_token(self, correlation_token)
            .await
            .map_err(RepositoryError::from)
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    fn entry() -> DomainEventEntry {
        DomainEventEntry {
            id: Uuid::new_v4(),
            version: 42,
            correlation_token: Uuid::new_v4(),
            bounded_context: "MongoMappingTest".to_owned(),
            command_name: "Test".to_owned(),
            subject_name: "@test".to_owned(),
            changed_value_objects_json: "[]".to_owned(),
            result: "Success".to_owned(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn stream_duplicates_map_to_concurrency_without_a_server() {
        for kind in [
            DuplicateKeyKind::AggregateVersion,
            DuplicateKeyKind::ActedOnVersion,
        ] {
            let entry = entry();
            assert!(matches!(
                duplicate_error(kind, &entry, 41, 43),
                MongoError::Concurrency {
                    aggregate_id,
                    expected: 41,
                    actual: 43,
                } if aggregate_id == entry.id
            ));
        }
    }

    #[test]
    fn token_and_unknown_duplicates_remain_distinct() {
        let entry = entry();
        assert!(matches!(
            duplicate_error(DuplicateKeyKind::CorrelationToken, &entry, 41, 42),
            MongoError::DuplicateCorrelationToken { correlation_token }
                if correlation_token == entry.correlation_token
        ));
        assert!(matches!(
            duplicate_error(DuplicateKeyKind::Unknown, &entry, 41, 42),
            MongoError::DuplicateKey {
                aggregate_id,
                version: 42,
                correlation_token,
            } if aggregate_id == entry.id && correlation_token == entry.correlation_token
        ));
    }

    #[test]
    fn idempotency_identity_is_scoped_to_the_same_stream_and_result() {
        let entry = entry();
        assert!(same_event(&entry, &entry.clone()));

        let mut other = entry.clone();
        other.version += 1;
        assert!(!same_event(&entry, &other));
        other = entry.clone();
        other.bounded_context = "OtherContext".to_owned();
        assert!(!same_event(&entry, &other));
    }
}

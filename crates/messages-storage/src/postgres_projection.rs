use std::sync::Arc;

use async_trait::async_trait;
use dtf_commandrepo_postgres::{DomainEventEntry, EventProjector, PostgresEventStore};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};
use messages_domain::Chat;
use messages_internal_contracts::{deterministic_id, LastReadReadModel, MessageReadModel};
use sqlx::{PgConnection, PgPool};

use crate::{
    build_inbox_rows, build_message,
    postgres_diagnostics::measure_postgres_stage,
    postgres_read::{
        load_inbox_row_by_target, load_last_read_by_target, load_message_by_id, upsert_inbox_row,
        upsert_last_read, upsert_message,
    },
};

/// Applies Chat events to all read models inside one PostgreSQL transaction.
#[derive(Clone)]
pub struct PostgresMessageProjectionWriter {
    pool: PgPool,
    serializer: JsonEnvelopeValueObjectSerializer,
}

impl PostgresMessageProjectionWriter {
    pub fn new(pool: PgPool, serializer: JsonEnvelopeValueObjectSerializer) -> Self {
        Self { pool, serializer }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub fn serializer(&self) -> &JsonEnvelopeValueObjectSerializer {
        &self.serializer
    }

    /// Projects one already ordered event (Rebuild), with live writes paused.
    pub async fn project(&self, event: &DomainEventData<Chat>) -> Result<(), RepositoryError> {
        self.project_with_history(event, None).await
    }

    async fn project_with_history(
        &self,
        event: &DomainEventData<Chat>,
        history: Option<&PostgresEventStore<Chat>>,
    ) -> Result<(), RepositoryError> {
        let mut transaction = self
            .pool
            .begin_with("BEGIN ISOLATION LEVEL READ COMMITTED")
            .await
            .map_err(|error| map_sqlx_error("begin message projection transaction", error))?;
        if history.is_some() {
            // Live handlers run independently. Serialize only the read-model
            // updates for this message; the version read below sees the prior commit.
            const PROJECTION_LOCK_NAMESPACE: i32 = i32::from_be_bytes(*b"MSGS");
            sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext($2::uuid::text))")
                .bind(PROJECTION_LOCK_NAMESPACE)
                .bind(event.id)
                .execute(&mut *transaction)
                .await
                .map_err(|error| map_sqlx_error("lock message projection", error))?;
        }
        let mut existing = load_message_by_id(&mut *transaction, event.id).await?;
        let projected_version = existing.as_ref().map_or(0, |row| row.version);
        if projected_version < event.command.version {
            if let Some(history) = history.filter(|_| projected_version != event.version) {
                if projected_version > event.version {
                    return Err(RepositoryError::Concurrency {
                        aggregate_id: event.id,
                        expected: event.version,
                        actual: projected_version,
                    });
                }
                // The live event carries the acted-on version. Only its committed
                // predecessors are loaded; stored entries only preserve resulting versions.
                let prefix = history
                    .load_entries_through_version(event.id, event.version)
                    .await?;
                let has_base = if existing.is_some() {
                    prefix
                        .iter()
                        .any(|entry| entry.version == projected_version)
                } else {
                    prefix
                        .first()
                        .is_some_and(|entry| entry.command_name == "SendMessage")
                };
                if !has_base
                    || prefix
                        .last()
                        .is_none_or(|entry| entry.version != event.version)
                {
                    return Err(RepositoryError::Failure(format!(
                        "incomplete durable projection history through version {} for message {}",
                        event.version, event.id
                    )));
                }
                for entry in prefix
                    .into_iter()
                    .filter(|entry| entry.version > projected_version)
                {
                    let previous = entry.to_event::<Chat>(&self.serializer).map_err(|error| {
                        RepositoryError::Failure(format!("decode projection predecessor: {error}"))
                    })?;
                    existing = Some(
                        Self::apply_projected_event(&mut transaction, &previous, existing.as_ref())
                            .await?,
                    );
                }
            }
            Self::apply_projected_event(&mut transaction, event, existing.as_ref()).await?;
        }

        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit message projection transaction", error))
    }

    async fn apply_projected_event(
        connection: &mut PgConnection,
        event: &DomainEventData<Chat>,
        existing: Option<&MessageReadModel>,
    ) -> Result<MessageReadModel, RepositoryError> {
        let message = build_message(event, existing);
        upsert_message(&mut *connection, &message).await?;

        match event.command.command_name.as_str() {
            "SendMessage" => {
                for mut row in build_inbox_rows(&message) {
                    let product = row.product.as_deref().unwrap_or_default();
                    let existing = load_inbox_row_by_target(
                        &mut *connection,
                        product,
                        &row.role,
                        row.message_id,
                    )
                    .await?;
                    if let Some(existing) = existing {
                        row.id = existing.id;
                        row.read_at = existing.read_at;
                    }
                    upsert_inbox_row(&mut *connection, &row).await?;
                }
            }
            "ReadMessage" => {
                for receipt in &message.read_receipts {
                    let existing = load_inbox_row_by_target(
                        &mut *connection,
                        &receipt.product,
                        &receipt.role,
                        message.id,
                    )
                    .await?;
                    if let Some(mut row) = existing {
                        row.read_at = Some(receipt.moment);
                        upsert_inbox_row(&mut *connection, &row).await?;
                    }

                    let existing =
                        load_last_read_by_target(&mut *connection, &receipt.role, &receipt.product)
                            .await?;
                    match existing {
                        Some(mut cursor) => {
                            if advance_cursor(&mut cursor, receipt.moment) {
                                upsert_last_read(&mut *connection, &cursor).await?;
                            }
                        }
                        None => {
                            let cursor = LastReadReadModel {
                                id: deterministic_id(&[
                                    "last_read",
                                    &receipt.product,
                                    &receipt.role,
                                ]),
                                product: receipt.product.clone(),
                                role: receipt.role.clone(),
                                last_read_at: Some(receipt.moment),
                            };
                            upsert_last_read(&mut *connection, &cursor).await?;
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(message)
    }

    /// Clears only event-derived read models before a rebuild. Cursors are
    /// preserved because read_inbox can advance them without a domain event.
    pub async fn clear_projections_for_rebuild(&self) -> Result<(), RepositoryError> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| map_sqlx_error("begin projection cleanup transaction", error))?;
        sqlx::query(r#"DELETE FROM "ReadModel"."inbox""#)
            .execute(&mut *transaction)
            .await
            .map_err(|error| map_sqlx_error("clear inbox projections", error))?;
        sqlx::query(r#"DELETE FROM "ReadModel"."messages""#)
            .execute(&mut *transaction)
            .await
            .map_err(|error| map_sqlx_error("clear message projections", error))?;
        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit projection cleanup transaction", error))
    }
}

#[async_trait]
impl EventProjector for PostgresMessageProjectionWriter {
    async fn project(&self, entry: &DomainEventEntry) -> Result<(), RepositoryError> {
        let event = entry.to_event::<Chat>(&self.serializer).map_err(|error| {
            RepositoryError::Failure(format!("map persisted Chat event for projection: {error}"))
        })?;
        PostgresMessageProjectionWriter::project(self, &event).await
    }
}

/// Live event-bus adapter for the transactional PostgreSQL projection writer.
#[derive(Clone)]
pub struct PostgresMessageEventHandler {
    writer: PostgresMessageProjectionWriter,
    history: PostgresEventStore<Chat>,
}

impl PostgresMessageEventHandler {
    pub fn new(writer: PostgresMessageProjectionWriter, history: PostgresEventStore<Chat>) -> Self {
        Self { writer, history }
    }

    pub fn writer(&self) -> &PostgresMessageProjectionWriter {
        &self.writer
    }
}

#[async_trait]
impl AsyncDomainEventHandler<Chat> for PostgresMessageEventHandler {
    fn role(&self) -> EventHandlerRole {
        EventHandlerRole::Projection
    }

    async fn handle(&self, event: Arc<DomainEventData<Chat>>) -> Result<(), EventHandlerError> {
        measure_postgres_stage(
            "read_projection",
            &event,
            self.writer
                .project_with_history(&event, Some(&self.history)),
        )
        .await
        .map_err(|error| EventHandlerError::Failure(error.to_string()))
    }
}

/// Advances a cursor without ever moving an existing value backwards.
fn advance_cursor(cursor: &mut LastReadReadModel, moment: i64) -> bool {
    if cursor.last_read_at.is_none_or(|value| value < moment) {
        cursor.last_read_at = Some(moment);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use messages_internal_contracts::LastReadReadModel;
    use uuid::Uuid;

    use super::advance_cursor;

    #[test]
    fn cursor_updates_are_max_monotonic() {
        let mut cursor = LastReadReadModel {
            id: Uuid::nil(),
            product: "Chat".to_owned(),
            role: "@DO".to_owned(),
            last_read_at: Some(200),
        };

        assert!(!advance_cursor(&mut cursor, 100));
        assert_eq!(cursor.last_read_at, Some(200));
        assert!(!advance_cursor(&mut cursor, 200));
        assert_eq!(cursor.last_read_at, Some(200));
        assert!(advance_cursor(&mut cursor, 201));
        assert_eq!(cursor.last_read_at, Some(201));
    }

    #[test]
    fn empty_cursor_accepts_the_first_receipt() {
        let mut cursor = LastReadReadModel {
            id: Uuid::nil(),
            product: "Chat".to_owned(),
            role: "@DO".to_owned(),
            last_read_at: None,
        };

        assert!(advance_cursor(&mut cursor, 100));
        assert_eq!(cursor.last_read_at, Some(100));
    }
}

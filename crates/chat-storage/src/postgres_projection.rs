use std::sync::Arc;

use async_trait::async_trait;
use chat_domain::Chat;
use chat_internal_contracts::{deterministic_id, LastReadReadModel};
use dtf_commandrepo_postgres::{DomainEventEntry, EventProjector};
use dtf_readrepo_postgres::map_sqlx_error;
use dtf_seedworks::{
    AsyncDomainEventHandler, DomainEventData, EventHandlerError, EventHandlerRole,
    JsonEnvelopeValueObjectSerializer, RepositoryError,
};
use sqlx::PgPool;

use crate::{
    build_inbox_rows, build_message,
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

    /// Projects one event atomically. Any error before the final commit rolls
    /// back the message, inbox rows, and cursors together.
    pub async fn project(&self, event: &DomainEventData<Chat>) -> Result<(), RepositoryError> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| map_sqlx_error("begin message projection transaction", error))?;
        let existing = load_message_by_id(&mut *transaction, event.id).await?;
        if existing
            .as_ref()
            .is_some_and(|message| message.version >= event.command.version)
        {
            transaction.commit().await.map_err(|error| {
                map_sqlx_error("commit skipped message projection transaction", error)
            })?;
            return Ok(());
        }

        let message = build_message(event, existing.as_ref());
        upsert_message(&mut *transaction, &message).await?;

        match event.command.command_name.as_str() {
            "SendMessage" => {
                for mut row in build_inbox_rows(&message) {
                    let product = row.product.as_deref().unwrap_or_default();
                    let existing = load_inbox_row_by_target(
                        &mut *transaction,
                        product,
                        &row.role,
                        row.message_id,
                    )
                    .await?;
                    if let Some(existing) = existing {
                        row.id = existing.id;
                        row.read_at = existing.read_at;
                    }
                    upsert_inbox_row(&mut *transaction, &row).await?;
                }
            }
            "ReadMessage" => {
                for receipt in &message.read_receipts {
                    let existing = load_inbox_row_by_target(
                        &mut *transaction,
                        &receipt.product,
                        &receipt.role,
                        message.id,
                    )
                    .await?;
                    if let Some(mut row) = existing {
                        row.read_at = Some(receipt.moment);
                        upsert_inbox_row(&mut *transaction, &row).await?;
                    }

                    let existing = load_last_read_by_target(
                        &mut *transaction,
                        &receipt.role,
                        &receipt.product,
                    )
                    .await?;
                    match existing {
                        Some(mut cursor) => {
                            if advance_cursor(&mut cursor, receipt.moment) {
                                upsert_last_read(&mut *transaction, &cursor).await?;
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
                            upsert_last_read(&mut *transaction, &cursor).await?;
                        }
                    }
                }
            }
            _ => {}
        }

        transaction
            .commit()
            .await
            .map_err(|error| map_sqlx_error("commit message projection transaction", error))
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
}

impl PostgresMessageEventHandler {
    pub fn new(writer: PostgresMessageProjectionWriter) -> Self {
        Self { writer }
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
        self.writer
            .project(&event)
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
    use chat_internal_contracts::LastReadReadModel;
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

use std::collections::BTreeMap;

use async_trait::async_trait;
use dtf_readrepo_postgres::{map_sqlx_error, PostgresReadModelMapper};
use dtf_seedworks::RepositoryError;
use messages_application::{ChatQueryRepository, InboxPage, SearchQuery};
use messages_domain::Chat;
use messages_internal_contracts::{
    AddresseeView, InboxRowReadModel, LastReadReadModel, MessageReadModel, ReadReceiptView,
};
use sqlx::{postgres::PgRow, types::Json, PgPool, Postgres, QueryBuilder, Row};
use uuid::Uuid;

const MESSAGE_SELECT_SQL: &str = r#"SELECT
    "Id", "Product", "Role", "Timestamp", "To", "Text", "Attachments",
    "ReplyTo", "ExtendedFields", "ReadReceipts", "Version", "CreatedAt", "UpdatedAt"
FROM "ReadModel"."messages""#;

const INBOX_SELECT_SQL: &str = r#"SELECT
    "Id", "Role", "MessageId", "From", "Text", "Timestamp", "ReadAt",
    "Product", "SourceProduct", "Version"
FROM "ReadModel"."inbox""#;

const LAST_READ_SELECT_SQL: &str = r#"SELECT
    "Id", "Role", "LastReadAt", "Product"
FROM "ReadModel"."last_read""#;

/// PostgreSQL mapping for the Chat message read model.
#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresMessageMapper;

/// PostgreSQL mapping for the Chat inbox read model.
#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresInboxMapper;

/// PostgreSQL mapping for the Chat last-read cursor.
#[derive(Debug, Clone, Copy, Default)]
pub struct PostgresLastReadMapper;

#[async_trait]
impl PostgresReadModelMapper<Chat, MessageReadModel> for PostgresMessageMapper {
    async fn load_by_id(
        &self,
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<MessageReadModel>, RepositoryError> {
        load_message_by_id(pool, id).await
    }

    async fn upsert(&self, pool: &PgPool, model: &MessageReadModel) -> Result<(), RepositoryError> {
        upsert_message(pool, model).await
    }

    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        sqlx::query(r#"DELETE FROM "ReadModel"."messages" WHERE "Id" = $1"#)
            .bind(id)
            .execute(pool)
            .await
            .map(|_| ())
            .map_err(|error| map_sqlx_error("delete message", error))
    }
}

#[async_trait]
impl PostgresReadModelMapper<Chat, InboxRowReadModel> for PostgresInboxMapper {
    async fn load_by_id(
        &self,
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<InboxRowReadModel>, RepositoryError> {
        load_inbox_row_by_id(pool, id).await
    }

    async fn upsert(
        &self,
        pool: &PgPool,
        model: &InboxRowReadModel,
    ) -> Result<(), RepositoryError> {
        upsert_inbox_row(pool, model).await
    }

    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        sqlx::query(r#"DELETE FROM "ReadModel"."inbox" WHERE "Id" = $1"#)
            .bind(id)
            .execute(pool)
            .await
            .map(|_| ())
            .map_err(|error| map_sqlx_error("delete inbox row", error))
    }
}

#[async_trait]
impl PostgresReadModelMapper<Chat, LastReadReadModel> for PostgresLastReadMapper {
    async fn load_by_id(
        &self,
        pool: &PgPool,
        id: Uuid,
    ) -> Result<Option<LastReadReadModel>, RepositoryError> {
        load_last_read_by_id(pool, id).await
    }

    async fn upsert(
        &self,
        pool: &PgPool,
        model: &LastReadReadModel,
    ) -> Result<(), RepositoryError> {
        upsert_last_read(pool, model).await
    }

    async fn delete(&self, pool: &PgPool, id: Uuid) -> Result<(), RepositoryError> {
        sqlx::query(r#"DELETE FROM "ReadModel"."last_read" WHERE "Id" = $1"#)
            .bind(id)
            .execute(pool)
            .await
            .map(|_| ())
            .map_err(|error| map_sqlx_error("delete last-read cursor", error))
    }
}

pub(crate) async fn load_message_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> Result<Option<MessageReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let mut query = QueryBuilder::<Postgres>::new(MESSAGE_SELECT_SQL);
    query.push(" WHERE \"Id\" = ").push_bind(id);
    let row = query
        .build()
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load message by id", error))?;

    row.map(decode_message).transpose()
}

pub(crate) async fn upsert_message<'e, E>(
    executor: E,
    model: &MessageReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."messages" (
            "Id", "Product", "Role", "Timestamp", "To", "Text", "Attachments",
            "ReplyTo", "ExtendedFields", "ReadReceipts", "Version", "CreatedAt", "UpdatedAt"
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13
        )
        ON CONFLICT ("Id") DO UPDATE SET
            "Product" = EXCLUDED."Product",
            "Role" = EXCLUDED."Role",
            "Timestamp" = EXCLUDED."Timestamp",
            "To" = EXCLUDED."To",
            "Text" = EXCLUDED."Text",
            "Attachments" = EXCLUDED."Attachments",
            "ReplyTo" = EXCLUDED."ReplyTo",
            "ExtendedFields" = EXCLUDED."ExtendedFields",
            "ReadReceipts" = EXCLUDED."ReadReceipts",
            "Version" = EXCLUDED."Version",
            "CreatedAt" = EXCLUDED."CreatedAt",
            "UpdatedAt" = EXCLUDED."UpdatedAt""#,
    )
    .bind(model.id)
    .bind(&model.product)
    .bind(&model.role)
    .bind(model.timestamp)
    .bind(Json(&model.to))
    .bind(&model.text)
    .bind(Json(&model.attachments))
    .bind(model.reply_to)
    .bind(Json(&model.extended_fields))
    .bind(Json(&model.read_receipts))
    .bind(model.version)
    .bind(&model.created_at)
    .bind(&model.updated_at)
    .execute(executor)
    .await
    .map(|_| ())
    .map_err(|error| map_sqlx_error("upsert message", error))
}

pub(crate) async fn load_inbox_row_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> Result<Option<InboxRowReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let mut query = QueryBuilder::<Postgres>::new(INBOX_SELECT_SQL);
    query.push(" WHERE \"Id\" = ").push_bind(id);
    let row = query
        .build()
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load inbox row by id", error))?;

    row.map(decode_inbox_row).transpose()
}

pub(crate) async fn load_inbox_row_by_target<'e, E>(
    executor: E,
    product: &str,
    role: &str,
    message_id: Uuid,
) -> Result<Option<InboxRowReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let mut query = QueryBuilder::<Postgres>::new(INBOX_SELECT_SQL);
    query
        .push(" WHERE \"Product\" = ")
        .push_bind(product)
        .push(" AND \"Role\" = ")
        .push_bind(role)
        .push(" AND \"MessageId\" = ")
        .push_bind(message_id);
    let row = query
        .build()
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load inbox row by target", error))?;

    row.map(decode_inbox_row).transpose()
}

pub(crate) async fn upsert_inbox_row<'e, E>(
    executor: E,
    model: &InboxRowReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."inbox" (
            "Id", "Role", "MessageId", "From", "Text", "Timestamp", "ReadAt",
            "Product", "SourceProduct", "Version"
        ) VALUES (
            $1, $2, $3, $4, $5, $6, $7, $8, $9, $10
        )
        ON CONFLICT ("Id") DO UPDATE SET
            "Role" = EXCLUDED."Role",
            "MessageId" = EXCLUDED."MessageId",
            "From" = EXCLUDED."From",
            "Text" = EXCLUDED."Text",
            "Timestamp" = EXCLUDED."Timestamp",
            "ReadAt" = EXCLUDED."ReadAt",
            "Product" = EXCLUDED."Product",
            "SourceProduct" = EXCLUDED."SourceProduct",
            "Version" = EXCLUDED."Version""#,
    )
    .bind(model.id)
    .bind(&model.role)
    .bind(model.message_id)
    .bind(&model.from)
    .bind(&model.text)
    .bind(model.timestamp)
    .bind(model.read_at)
    .bind(model.product.as_deref())
    .bind(model.source_product.as_deref())
    .bind(model.version)
    .execute(executor)
    .await
    .map(|_| ())
    .map_err(|error| map_sqlx_error("upsert inbox row", error))
}

pub(crate) async fn load_last_read_by_id<'e, E>(
    executor: E,
    id: Uuid,
) -> Result<Option<LastReadReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let mut query = QueryBuilder::<Postgres>::new(LAST_READ_SELECT_SQL);
    query.push(" WHERE \"Id\" = ").push_bind(id);
    let row = query
        .build()
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load last-read cursor by id", error))?;

    row.map(decode_last_read).transpose()
}

pub(crate) async fn load_last_read_by_target<'e, E>(
    executor: E,
    role: &str,
    product: &str,
) -> Result<Option<LastReadReadModel>, RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    let mut query = QueryBuilder::<Postgres>::new(LAST_READ_SELECT_SQL);
    query
        .push(" WHERE \"Role\" = ")
        .push_bind(role)
        .push(" AND \"Product\" = ")
        .push_bind(product);
    let row = query
        .build()
        .fetch_optional(executor)
        .await
        .map_err(|error| map_sqlx_error("load last-read cursor", error))?;

    row.map(decode_last_read).transpose()
}

pub(crate) async fn upsert_last_read<'e, E>(
    executor: E,
    model: &LastReadReadModel,
) -> Result<(), RepositoryError>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query(
        r#"INSERT INTO "ReadModel"."last_read" AS saved (
            "Id", "Role", "LastReadAt", "Product"
        ) VALUES (
            $1, $2, $3, $4
        )
        ON CONFLICT ("Product", "Role") DO UPDATE SET "LastReadAt" = EXCLUDED."LastReadAt"
        WHERE EXCLUDED."LastReadAt" IS NOT NULL
          AND (saved."LastReadAt" IS NULL OR EXCLUDED."LastReadAt" > saved."LastReadAt")"#,
    )
    .bind(model.id)
    .bind(&model.role)
    .bind(model.last_read_at)
    .bind(&model.product)
    .execute(executor)
    .await
    .map(|_| ())
    .map_err(|error| map_sqlx_error("upsert last-read cursor", error))
}

/// PostgreSQL implementation of the Chat read-side query port.
#[derive(Clone, Debug)]
pub struct PostgresChatReadStore {
    pool: PgPool,
}

impl PostgresChatReadStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Applies the read-store migrations embedded from the crate-root directory.
    pub async fn migrate(&self) -> Result<(), RepositoryError> {
        sqlx::migrate!("./migrations")
            .run(&self.pool)
            .await
            .map_err(|error| {
                RepositoryError::Failure(format!(
                    "PostgreSQL operation 'migrate chat read store' failed: {error}"
                ))
            })
    }
}

#[async_trait]
impl ChatQueryRepository for PostgresChatReadStore {
    async fn inbox_page(
        &self,
        role: &str,
        product: Option<&str>,
        since: Option<i64>,
    ) -> Result<InboxPage, RepositoryError> {
        // Both branches see the same PostgreSQL snapshot. The pre-cursor MAX can
        // scan just versions, and only unread payloads cross the wire.
        let mut query = QueryBuilder::<Postgres>::new("WITH matching AS NOT MATERIALIZED (");
        query.push(INBOX_SELECT_SQL);
        query.push(" WHERE ");
        if let Some(product) = product {
            // Match .NET ReadInbox: the explicit role and ALL are both restricted
            // to the requested product, including the separate product filter.
            query
                .push("(\"Role\" = ")
                .push_bind(role)
                .push(" OR \"Role\" = 'ALL') AND \"Product\" = ")
                .push_bind(product);
        } else {
            query.push("\"Role\" = ").push_bind(role);
        }

        query.push(
            r#") SELECT matching.*, watermark."StoreVersion"
            FROM (SELECT COALESCE(MAX("Version"), 0) AS "StoreVersion" FROM matching) watermark
            LEFT JOIN matching ON TRUE"#,
        );
        if let Some(since) = since {
            query
                .push(" AND matching.\"Timestamp\" > ")
                .push_bind(since);
        }

        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("load inbox page", error))?;
        let store_version = rows
            .first()
            .map(|row| row.try_get("StoreVersion"))
            .transpose()
            .map_err(|error| map_sqlx_error("decode inbox watermark", error))?
            .unwrap_or(0);
        let mut unread = Vec::new();
        for row in rows {
            // LEFT JOIN retains the watermark even when no messages are unread.
            let id: Option<Uuid> = row
                .try_get("Id")
                .map_err(|error| map_sqlx_error("decode inbox row ID", error))?;
            if id.is_some() {
                unread.push(decode_inbox_row(row)?);
            }
        }
        Ok(InboxPage {
            store_version,
            unread,
        })
    }

    async fn cursor(
        &self,
        role: &str,
        product: &str,
    ) -> Result<Option<LastReadReadModel>, RepositoryError> {
        load_last_read_by_target(&self.pool, role, product).await
    }

    async fn upsert_cursor(&self, cursor: LastReadReadModel) -> Result<(), RepositoryError> {
        upsert_last_read(&self.pool, &cursor).await
    }

    async fn recent_messages(
        &self,
        since: i64,
        limit: i32,
        product: Option<&str>,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let limit = if limit <= 0 {
            200_i64
        } else {
            i64::from(limit)
        };
        let mut query = QueryBuilder::new(MESSAGE_SELECT_SQL);
        query.push(" WHERE \"Timestamp\" > ").push_bind(since);
        if let Some(product) = product {
            query.push(" AND \"Product\" = ").push_bind(product);
        }
        query
            .push(" ORDER BY \"Timestamp\" DESC LIMIT ")
            .push_bind(limit);

        let rows = query
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("load recent messages", error))?;
        rows.into_iter().map(decode_message).collect()
    }

    async fn search_messages(
        &self,
        query: &SearchQuery,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let mut sql = QueryBuilder::<Postgres>::new(MESSAGE_SELECT_SQL);
        sql.push(" WHERE 1 = 1");
        if let Some(text) = non_empty_filter(&query.text) {
            sql.push(" AND strpos(\"Text\", ")
                .push_bind(text)
                .push(") > 0");
        }
        if let Some(from) = non_empty_filter(&query.from) {
            sql.push(" AND \"Role\" = ").push_bind(from);
        }
        if let Some(product) = non_empty_filter(&query.product) {
            sql.push(" AND \"Product\" = ").push_bind(product);
        }
        if let Some(timestamp) = query.timestamp {
            sql.push(" AND \"Timestamp\" = ").push_bind(timestamp);
        }
        let limit = if query.limit <= 0 { 100 } else { query.limit };
        let addressee = non_empty_filter(&query.to);
        sql.push(" ORDER BY \"Timestamp\" DESC");
        if addressee.is_none() {
            sql.push(" LIMIT ").push_bind(i64::from(limit));
        }

        let rows = sql
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("search messages", error))?;
        let mut messages = rows
            .into_iter()
            .map(decode_message)
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(addressee) = addressee {
            // Match .NET recipient semantics before limiting the result.
            messages.retain(|row| {
                row.to
                    .iter()
                    .any(|item| crate::matches_addressee(item, addressee))
            });
            messages.truncate(limit as usize);
        }
        Ok(messages)
    }

    async fn last_timestamp(&self) -> Result<i64, RepositoryError> {
        sqlx::query_scalar::<_, i64>(
            r#"SELECT COALESCE(MAX("Timestamp"), 0) FROM "ReadModel"."messages""#,
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|error| map_sqlx_error("load last message timestamp", error))
    }

    async fn scan_messages(
        &self,
        product: Option<&str>,
        since: Option<i64>,
        role: Option<&str>,
        limit: i32,
    ) -> Result<Vec<MessageReadModel>, RepositoryError> {
        let mut sql = QueryBuilder::<Postgres>::new(MESSAGE_SELECT_SQL);
        sql.push(" WHERE 1 = 1");
        if let Some(product) = product {
            sql.push(" AND \"Product\" = ").push_bind(product);
        }
        if let Some(since) = since {
            sql.push(" AND \"Timestamp\" > ").push_bind(since);
        }
        if let Some(role) = role {
            sql.push(" AND \"Role\" = ").push_bind(role);
        }
        sql.push(" ORDER BY \"Timestamp\" LIMIT ")
            .push_bind(i64::from(limit));
        let rows = sql
            .build()
            .fetch_all(&self.pool)
            .await
            .map_err(|error| map_sqlx_error("scan messages", error))?;
        rows.into_iter().map(decode_message).collect()
    }
}

fn non_empty_filter(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.trim().is_empty())
}

fn decode_message(row: PgRow) -> Result<MessageReadModel, RepositoryError> {
    decode_message_fields(&row).map_err(|error| map_sqlx_error("decode message", error))
}

fn decode_message_fields(row: &PgRow) -> Result<MessageReadModel, sqlx::Error> {
    Ok(MessageReadModel {
        id: row.try_get("Id")?,
        product: row.try_get("Product")?,
        role: row.try_get("Role")?,
        timestamp: row.try_get("Timestamp")?,
        to: row.try_get::<Json<Vec<AddresseeView>>, _>("To")?.0,
        text: row.try_get("Text")?,
        attachments: row.try_get::<Json<Vec<Uuid>>, _>("Attachments")?.0,
        reply_to: row.try_get("ReplyTo")?,
        extended_fields: row
            .try_get::<Json<BTreeMap<String, String>>, _>("ExtendedFields")?
            .0,
        read_receipts: row
            .try_get::<Json<Vec<ReadReceiptView>>, _>("ReadReceipts")?
            .0,
        version: row.try_get("Version")?,
        created_at: row.try_get("CreatedAt")?,
        updated_at: row.try_get("UpdatedAt")?,
    })
}

fn decode_inbox_row(row: PgRow) -> Result<InboxRowReadModel, RepositoryError> {
    decode_inbox_fields(&row).map_err(|error| map_sqlx_error("decode inbox row", error))
}

fn decode_inbox_fields(row: &PgRow) -> Result<InboxRowReadModel, sqlx::Error> {
    Ok(InboxRowReadModel {
        id: row.try_get("Id")?,
        role: row.try_get("Role")?,
        product: row.try_get("Product")?,
        source_product: row.try_get("SourceProduct")?,
        message_id: row.try_get("MessageId")?,
        from: row.try_get("From")?,
        text: row.try_get("Text")?,
        timestamp: row.try_get("Timestamp")?,
        version: row.try_get("Version")?,
        read_at: row.try_get("ReadAt")?,
    })
}

fn decode_last_read(row: PgRow) -> Result<LastReadReadModel, RepositoryError> {
    decode_last_read_fields(&row).map_err(|error| map_sqlx_error("decode last-read cursor", error))
}

fn decode_last_read_fields(row: &PgRow) -> Result<LastReadReadModel, sqlx::Error> {
    Ok(LastReadReadModel {
        id: row.try_get("Id")?,
        product: row.try_get("Product")?,
        role: row.try_get("Role")?,
        last_read_at: row.try_get("LastReadAt")?,
    })
}

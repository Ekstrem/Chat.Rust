use std::sync::Arc;

use async_trait::async_trait;
use chat_internal_contracts::{
    deterministic_id, InboxItemView, InboxRowReadModel, InboxView, LastReadReadModel,
    MessageReadModel, MessageView, ProjectionCheckView, ReadCursorView, SummaryItemView,
    SummaryView,
};
use dtf_seedworks::RepositoryError;
use uuid::Uuid;

/// Read-side port. No domain or Event Store access is exposed to query handlers.
#[async_trait]
pub trait ChatQueryRepository: Send + Sync {
    /// Unread rows and the pre-cursor watermark from one Read Store snapshot.
    async fn inbox_page(
        &self,
        role: &str,
        product: Option<&str>,
        since: Option<i64>,
    ) -> Result<InboxPage, RepositoryError>;

    /// Version of this exact recipient's inbox row, independent of the read cursor.
    async fn inbox_row_version(
        &self,
        product: &str,
        role: &str,
        message_id: Uuid,
    ) -> Result<Option<i64>, RepositoryError>;

    async fn cursor(
        &self,
        role: &str,
        product: &str,
    ) -> Result<Option<LastReadReadModel>, RepositoryError>;

    async fn upsert_cursor(&self, cursor: LastReadReadModel) -> Result<(), RepositoryError>;

    async fn recent_messages(
        &self,
        since: i64,
        limit: i32,
        product: Option<&str>,
    ) -> Result<Vec<MessageReadModel>, RepositoryError>;

    async fn search_messages(
        &self,
        query: &SearchQuery,
    ) -> Result<Vec<MessageReadModel>, RepositoryError>;

    async fn last_timestamp(&self) -> Result<i64, RepositoryError>;
}

#[derive(Debug, Default)]
pub struct InboxPage {
    pub store_version: i64,
    pub unread: Vec<InboxRowReadModel>,
}

#[derive(Debug, Clone, Default)]
pub struct SearchQuery {
    pub text: Option<String>,
    pub to: Option<String>,
    pub from: Option<String>,
    pub product: Option<String>,
    pub limit: i32,
    pub timestamp: Option<i64>,
}

pub struct ChatQueries {
    repository: Arc<dyn ChatQueryRepository>,
}

impl ChatQueries {
    pub fn new(repository: Arc<dyn ChatQueryRepository>) -> Self {
        Self { repository }
    }

    pub async fn check_projection(
        &self,
        product: &str,
        role: &str,
        message_id: Uuid,
    ) -> Result<ProjectionCheckView, RepositoryError> {
        let version = self
            .repository
            .inbox_row_version(product, role, message_id)
            .await?;
        Ok(ProjectionCheckView {
            present: version.is_some(),
            version,
        })
    }

    pub async fn read_inbox(
        &self,
        role: &str,
        product: Option<&str>,
    ) -> Result<InboxView, RepositoryError> {
        let normalized_product = product.map(str::trim).filter(|value| !value.is_empty());
        let product_key = normalized_product.unwrap_or("");
        let cursor = self.repository.cursor(role, product_key).await?;
        let since = cursor.as_ref().and_then(|row| row.last_read_at);
        let InboxPage {
            store_version,
            unread: mut rows,
        } = self
            .repository
            .inbox_page(role, normalized_product, since)
            .await?;
        rows.sort_by_key(|row| row.timestamp);
        let read_up_to = rows
            .iter()
            .map(|row| row.timestamp)
            .max()
            .or(since)
            .unwrap_or(0);

        if !rows.is_empty() && read_up_to > since.unwrap_or(0) {
            self.repository
                .upsert_cursor(LastReadReadModel {
                    id: cursor
                        .as_ref()
                        .map(|row| row.id)
                        .unwrap_or_else(|| deterministic_id(&["last_read", product_key, role])),
                    product: product_key.to_owned(),
                    role: role.to_owned(),
                    last_read_at: Some(read_up_to),
                })
                .await?;
        }

        Ok(InboxView {
            role: role.to_owned(),
            product: product.map(str::to_owned),
            since,
            read_up_to,
            store_version,
            messages: rows
                .into_iter()
                .map(|row| InboxItemView {
                    message_id: row.message_id,
                    product: row.source_product.or(row.product).unwrap_or_default(),
                    from: row.from,
                    timestamp: row.timestamp,
                    text: row.text,
                })
                .collect(),
        })
    }

    pub async fn read_cursor(
        &self,
        role: &str,
        product: &str,
    ) -> Result<ReadCursorView, RepositoryError> {
        let cursor = self.repository.cursor(role, product).await?;
        Ok(ReadCursorView {
            role: role.to_owned(),
            product: product.to_owned(),
            last_read_at: cursor.and_then(|row| row.last_read_at),
        })
    }

    pub async fn recent(
        &self,
        since: i64,
        limit: i32,
        product: Option<&str>,
    ) -> Result<SummaryView, RepositoryError> {
        let mut rows = self
            .repository
            .recent_messages(since, limit, product)
            .await?;
        rows.sort_by_key(|row| row.timestamp);
        Ok(SummaryView {
            product: product.map(str::to_owned),
            since,
            messages: rows
                .into_iter()
                .map(|row| SummaryItemView {
                    message_id: row.id,
                    product: row.product,
                    from: row.role,
                    to: row.to,
                    timestamp: row.timestamp,
                    text: row.text,
                })
                .collect(),
        })
    }

    pub async fn search(&self, query: &SearchQuery) -> Result<Vec<MessageView>, RepositoryError> {
        self.repository
            .search_messages(query)
            .await
            .map(|rows| rows.into_iter().map(MessageView::from).collect())
    }

    pub async fn last_timestamp(&self) -> Result<i64, RepositoryError> {
        self.repository.last_timestamp().await
    }
}

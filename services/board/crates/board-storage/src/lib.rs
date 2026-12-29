//! Board projection-only PostgreSQL Read Store. No aggregate or Event Store.

mod publisher;
mod read;

pub use publisher::{BoardHeadGuard, PublishInput, PublishOutcome};

use board_contracts::BoardCursorError;
use chrono::{DateTime, Utc};
use sqlx::PgPool;

#[derive(Debug, thiserror::Error)]
pub enum BoardError {
    #[error("snapshot not built")]
    NotBuilt,
    #[error("snapshot changed; reread list")]
    CursorConflict,
    #[error("{0}")]
    BadRequest(String),
    #[error("board rules conflict: {0}")]
    RulesConflict(String),
    #[error("{0}")]
    Failure(String),
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
}

impl From<BoardCursorError> for BoardError {
    fn from(_: BoardCursorError) -> Self {
        Self::BadRequest("Некорректный cursor (Parameter 'cursor')".into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct BoardSyncRow {
    pub product: String,
    pub active_generation: Option<i64>,
    pub max_published_epoch: Option<i64>,
    pub last_checked_at: Option<DateTime<Utc>>,
    pub last_successful_check_at: Option<DateTime<Utc>>,
    pub last_attempt_result: String,
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct BoardGenerationRow {
    pub product: String,
    pub generation: i64,
    pub commit_sha: String,
    pub rules_version: String,
    pub rules_epoch: i64,
    pub published_at: DateTime<Utc>,
}

#[derive(Clone)]
pub struct BoardStore {
    pool: PgPool,
}

impl BoardStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        Ok(Self::new(PgPool::connect(url).await?))
    }
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    pub async fn migrate(&self) -> Result<(), BoardError> {
        sqlx::raw_sql(include_str!("../migrations/0001_board_read_store.sql"))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn sync(&self, product: &str) -> Result<Option<BoardSyncRow>, BoardError> {
        Ok(sqlx::query_as::<_, BoardSyncRow>(
            r#"SELECT "Product" AS product, "ActiveGeneration" AS active_generation,
               "MaxPublishedEpoch" AS max_published_epoch, "LastCheckedAt" AS last_checked_at,
               "LastSuccessfulCheckAt" AS last_successful_check_at,
               "LastAttemptResult" AS last_attempt_result
               FROM board.board_sync WHERE "Product"=$1"#,
        )
        .bind(product)
        .fetch_optional(&self.pool)
        .await?)
    }
}

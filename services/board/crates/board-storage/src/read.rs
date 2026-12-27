use board_contracts::{
    BoardCardDto, BoardCursorCodec, BoardItemDto, BoardListDto, BoardSnapshotDto,
};
use chrono::{Duration, Utc};
use sqlx::{PgPool, Postgres, Transaction};

use crate::{BoardError, BoardGenerationRow, BoardStore, BoardSyncRow};

const STATUSES: [&str; 8] = [
    "Идея",
    "На проработке",
    "ToDo",
    "В работе",
    "В паузе",
    "На проверке",
    "Закрыта",
    "Отклонена",
];

#[derive(Debug, sqlx::FromRow)]
struct CardRow {
    card_id: String,
    title: String,
    status: String,
    source_path: String,
    next_action: Option<String>,
    next_role: Option<String>,
    block_reason: Option<String>,
    unblock_condition: Option<String>,
    diagnostic: Option<String>,
}

impl From<CardRow> for BoardCardDto {
    fn from(row: CardRow) -> Self {
        Self {
            card_id: row.card_id,
            title: row.title,
            status: row.status,
            source_path: row.source_path,
            next_action: row.next_action,
            next_role: row.next_role,
            block_reason: row.block_reason,
            unblock_condition: row.unblock_condition,
            diagnostic: row.diagnostic,
        }
    }
}

impl BoardStore {
    #[allow(clippy::too_many_arguments)]
    pub async fn list(
        &self,
        product: &str,
        subject: &str,
        role: &str,
        status: Option<&str>,
        limit: i32,
        cursor: Option<&str>,
        my_actions: bool,
        codec: &BoardCursorCodec,
        max_age_seconds: i64,
    ) -> Result<BoardListDto, BoardError> {
        if !(1..=100).contains(&limit) {
            return Err(BoardError::BadRequest("limit: допустимо 1..100".into()));
        }
        if status.is_some_and(|status| !STATUSES.contains(&status)) {
            return Err(BoardError::BadRequest("Неподдерживаемый status".into()));
        }
        let mut tx = repeatable_read(self.pool()).await?;
        let snapshot = snapshot(&mut tx, product, max_age_seconds).await?;
        let filter = if my_actions {
            "my-actions"
        } else {
            status.unwrap_or("")
        };
        let total = sqlx::query_scalar::<_, i64>(
            r#"SELECT COUNT(*) FROM board.board_card
               WHERE "Product"=$1 AND "Generation"=$2
                 AND (NOT $3 OR "NextRole"=$4)
                 AND ($3 OR $5::text IS NULL OR "Status"=$5)"#,
        )
        .bind(product)
        .bind(snapshot.generation)
        .bind(my_actions)
        .bind(role)
        .bind(status)
        .fetch_one(&mut *tx)
        .await?;
        let after = if let Some(cursor) = cursor.filter(|cursor| !cursor.is_empty()) {
            let decoded = codec.decode(cursor)?;
            if decoded.generation != snapshot.generation {
                return Err(BoardError::CursorConflict);
            }
            if decoded.product != product || decoded.subject != subject || decoded.filter != filter
            {
                return Err(BoardError::BadRequest(
                    "Cursor привязан к другому запросу".into(),
                ));
            }
            Some(decoded.card_id)
        } else {
            None
        };
        let mut page = sqlx::query_as::<_, CardRow>(
            r#"SELECT "CardId" AS card_id, "Title" AS title, "Status" AS status,
               "SourcePath" AS source_path, "NextAction" AS next_action, "NextRole" AS next_role,
               "BlockReason" AS block_reason, "UnblockCondition" AS unblock_condition,
               "Diagnostic" AS diagnostic FROM board.board_card
               WHERE "Product"=$1 AND "Generation"=$2
                 AND (NOT $3 OR "NextRole"=$4)
                 AND ($3 OR $5::text IS NULL OR "Status"=$5)
                 AND ($6::text IS NULL OR "CardId" > $6)
               ORDER BY "CardId" LIMIT $7"#,
        )
        .bind(product)
        .bind(snapshot.generation)
        .bind(my_actions)
        .bind(role)
        .bind(status)
        .bind(after.as_deref())
        .bind((limit + 1) as i64)
        .fetch_all(&mut *tx)
        .await?;
        let has_more = page.len() > limit as usize;
        if has_more {
            page.truncate(limit as usize);
        }
        let next_cursor = has_more.then(|| {
            codec.encode(
                snapshot.generation,
                product,
                subject,
                filter,
                &page.last().unwrap().card_id,
            )
        });
        tx.commit().await?;
        Ok(BoardListDto {
            snapshot,
            items: page.into_iter().map(BoardCardDto::from).collect(),
            total,
            next_cursor,
        })
    }

    pub async fn card(
        &self,
        product: &str,
        card_id: &str,
        max_age_seconds: i64,
    ) -> Result<Option<BoardItemDto>, BoardError> {
        let mut tx = repeatable_read(self.pool()).await?;
        let snapshot = snapshot(&mut tx, product, max_age_seconds).await?;
        let row = sqlx::query_as::<_, CardRow>(
            r#"SELECT "CardId" AS card_id, "Title" AS title, "Status" AS status,
               "SourcePath" AS source_path, "NextAction" AS next_action, "NextRole" AS next_role,
               "BlockReason" AS block_reason, "UnblockCondition" AS unblock_condition,
               "Diagnostic" AS diagnostic FROM board.board_card
               WHERE "Product"=$1 AND "Generation"=$2 AND "CardId"=$3"#,
        )
        .bind(product)
        .bind(snapshot.generation)
        .bind(card_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row.map(|row| BoardItemDto {
            snapshot,
            item: row.into(),
        }))
    }

    pub async fn generation_count(&self, product: &str) -> Result<i64, BoardError> {
        Ok(
            sqlx::query_scalar(r#"SELECT COUNT(*) FROM board.board_generation WHERE "Product"=$1"#)
                .bind(product)
                .fetch_one(self.pool())
                .await?,
        )
    }

    pub async fn card_count(&self, product: &str, generation: i64) -> Result<i64, BoardError> {
        Ok(sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM board.board_card WHERE "Product"=$1 AND "Generation"=$2"#,
        )
        .bind(product)
        .bind(generation)
        .fetch_one(self.pool())
        .await?)
    }
}

async fn repeatable_read(pool: &PgPool) -> Result<Transaction<'_, Postgres>, BoardError> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

async fn snapshot(
    tx: &mut Transaction<'_, Postgres>,
    product: &str,
    max_age_seconds: i64,
) -> Result<BoardSnapshotDto, BoardError> {
    let sync = sqlx::query_as::<_, BoardSyncRow>(
        r#"SELECT "Product" AS product, "ActiveGeneration" AS active_generation,
           "MaxPublishedEpoch" AS max_published_epoch, "LastCheckedAt" AS last_checked_at,
           "LastSuccessfulCheckAt" AS last_successful_check_at,
           "LastAttemptResult" AS last_attempt_result
           FROM board.board_sync WHERE "Product"=$1"#,
    )
    .bind(product)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(active) = sync.as_ref().and_then(|sync| sync.active_generation) else {
        return Err(BoardError::NotBuilt);
    };
    let generation = sqlx::query_as::<_, BoardGenerationRow>(
        r#"SELECT "Product" AS product, "Generation" AS generation, "CommitSha" AS commit_sha,
           "RulesVersion" AS rules_version, "RulesEpoch" AS rules_epoch, "PublishedAt" AS published_at
           FROM board.board_generation WHERE "Product"=$1 AND "Generation"=$2"#,
    ).bind(product).bind(active).fetch_one(&mut **tx).await?;
    let sync = sync.unwrap();
    let max_age = Duration::seconds(max_age_seconds.max(1));
    let fresh = sync.last_attempt_result == "ok"
        && sync
            .last_successful_check_at
            .is_some_and(|last| Utc::now() - last <= max_age);
    Ok(BoardSnapshotDto {
        generation: generation.generation,
        commit_sha: generation.commit_sha,
        rules_version: generation.rules_version,
        published_at: generation.published_at,
        last_checked_at: sync.last_checked_at,
        freshness: if fresh { "fresh" } else { "stale" }.into(),
    })
}

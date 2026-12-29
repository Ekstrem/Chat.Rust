use std::collections::HashSet;

use crate::{BoardError, BoardStore};
use async_trait::async_trait;
use board_contracts::BoardSourceCard;
use chrono::Utc;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone)]
pub struct PublishInput {
    pub product: String,
    pub commit_sha: String,
    pub rules_version: String,
    pub rules_epoch: i64,
    pub cards: Vec<BoardSourceCard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishOutcome {
    Published(i64),
    Unchanged(i64),
    Superseded,
    EpochFenced,
}

#[async_trait]
pub trait BoardHeadGuard: Send + Sync {
    async fn check(&self) -> Result<(), BoardError>;
}

impl BoardStore {
    pub async fn observed_generation(&self, product: &str) -> Result<Option<i64>, BoardError> {
        Ok(sqlx::query_scalar(
            r#"SELECT "ActiveGeneration" FROM board.board_sync WHERE "Product"=$1"#,
        )
        .bind(product)
        .fetch_optional(self.pool())
        .await?
        .flatten())
    }

    pub async fn publish(
        &self,
        input: &PublishInput,
        observed_generation: Option<i64>,
        head_guard: Option<&dyn BoardHeadGuard>,
    ) -> Result<PublishOutcome, BoardError> {
        let result = self
            .publish_inner(input, observed_generation, head_guard)
            .await;
        if result.is_err() {
            self.mark_failure(
                &input.product,
                input.rules_epoch,
                Some(&input.rules_version),
                observed_generation,
            )
            .await?;
        }
        result
    }

    async fn publish_inner(
        &self,
        input: &PublishInput,
        observed_generation: Option<i64>,
        head_guard: Option<&dyn BoardHeadGuard>,
    ) -> Result<PublishOutcome, BoardError> {
        if input.rules_epoch <= 0 {
            return Err(BoardError::Failure(
                "Board:Projects:RulesEpoch должен быть положительным".into(),
            ));
        }
        let ids = input
            .cards
            .iter()
            .map(|card| card.card_id.as_str())
            .collect::<HashSet<_>>();
        if ids.len() != input.cards.len() {
            return Err(BoardError::Failure("Дубли cardId в манифесте".into()));
        }
        let mut tx = self.pool().begin().await?;
        lock_project(&mut tx, &input.product).await?;
        ensure_sync(&mut tx, &input.product).await?;
        let sync = load_sync_for_update(&mut tx, &input.product).await?;
        let active = if let Some(generation) = sync.active_generation {
            Some(load_generation(&mut tx, &input.product, generation).await?)
        } else {
            None
        };
        if sync
            .max_published_epoch
            .is_some_and(|epoch| input.rules_epoch < epoch)
        {
            tx.commit().await?;
            return Ok(PublishOutcome::EpochFenced);
        }
        if sync.max_published_epoch == Some(input.rules_epoch)
            && active
                .as_ref()
                .is_some_and(|row| row.rules_version != input.rules_version)
        {
            return Err(BoardError::RulesConflict(input.product.clone()));
        }
        if sync.active_generation != observed_generation {
            tx.commit().await?;
            return Ok(PublishOutcome::Superseded);
        }
        if let Some(guard) = head_guard {
            guard.check().await?;
        }
        let now = Utc::now();
        if sync.max_published_epoch == Some(input.rules_epoch)
            && active.as_ref().is_some_and(|row| {
                row.commit_sha == input.commit_sha && row.rules_version == input.rules_version
            })
        {
            sqlx::query(
                r#"UPDATE board.board_sync SET "LastCheckedAt"=$2,
                "LastSuccessfulCheckAt"=$2, "LastAttemptResult"='ok' WHERE "Product"=$1"#,
            )
            .bind(&input.product)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(PublishOutcome::Unchanged(sync.active_generation.unwrap()));
        }
        let generation = sync.active_generation.unwrap_or(0) + 1;
        sqlx::query(
            r#"INSERT INTO board.board_generation
            ("Product","Generation","CommitSha","RulesVersion","RulesEpoch","PublishedAt")
            VALUES ($1,$2,$3,$4,$5,$6)"#,
        )
        .bind(&input.product)
        .bind(generation)
        .bind(&input.commit_sha)
        .bind(&input.rules_version)
        .bind(input.rules_epoch)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        for card in &input.cards {
            sqlx::query(r#"INSERT INTO board.board_card
                ("Product","Generation","CardId","Title","Status","SourcePath","NextAction","NextRole","BlockReason","UnblockCondition","Diagnostic")
                VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)"#)
                .bind(&input.product).bind(generation).bind(&card.card_id).bind(&card.title)
                .bind(&card.status).bind(&card.source_path).bind(&card.next_action)
                .bind(&card.next_role).bind(&card.block_reason).bind(&card.unblock_condition)
                .bind(&card.diagnostic).execute(&mut *tx).await?;
        }
        sqlx::query(
            r#"UPDATE board.board_sync SET "ActiveGeneration"=$2,
            "MaxPublishedEpoch"=$3, "LastCheckedAt"=$4, "LastSuccessfulCheckAt"=$4,
            "LastAttemptResult"='ok' WHERE "Product"=$1"#,
        )
        .bind(&input.product)
        .bind(generation)
        .bind(input.rules_epoch)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(PublishOutcome::Published(generation))
    }

    pub async fn mark_failure(
        &self,
        product: &str,
        rules_epoch: i64,
        rules_version: Option<&str>,
        observed_generation: Option<i64>,
    ) -> Result<(), BoardError> {
        let mut tx = self.pool().begin().await?;
        lock_project(&mut tx, product).await?;
        ensure_sync(&mut tx, product).await?;
        let sync = load_sync_for_update(&mut tx, product).await?;
        if sync.active_generation != observed_generation
            || sync
                .max_published_epoch
                .is_some_and(|published| rules_epoch < published)
        {
            tx.commit().await?;
            return Ok(());
        }
        if sync.max_published_epoch == Some(rules_epoch) {
            let Some(active_generation) = sync.active_generation else {
                return Err(BoardError::Failure(
                    "active generation missing for published epoch".into(),
                ));
            };
            let active = load_generation(&mut tx, product, active_generation).await?;
            if rules_version.is_none_or(|rules| active.rules_version != rules) {
                tx.commit().await?;
                return Ok(());
            }
        }
        sqlx::query(
            r#"UPDATE board.board_sync SET "LastCheckedAt"=$2,
            "LastAttemptResult"='error' WHERE "Product"=$1"#,
        )
        .bind(product)
        .bind(Utc::now())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn lock_project(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    product: &str,
) -> Result<(), BoardError> {
    let digest = Sha256::digest(format!("board:{product}").as_bytes());
    let key = i64::from_be_bytes(digest[..8].try_into().unwrap());
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(key)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn ensure_sync(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    product: &str,
) -> Result<(), BoardError> {
    sqlx::query(
        r#"INSERT INTO board.board_sync ("Product","LastAttemptResult")
        VALUES ($1,'unbuilt') ON CONFLICT ("Product") DO NOTHING"#,
    )
    .bind(product)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn load_sync_for_update(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    product: &str,
) -> Result<crate::BoardSyncRow, BoardError> {
    Ok(sqlx::query_as::<_, crate::BoardSyncRow>(
        r#"SELECT "Product" AS product, "ActiveGeneration" AS active_generation,
           "MaxPublishedEpoch" AS max_published_epoch, "LastCheckedAt" AS last_checked_at,
           "LastSuccessfulCheckAt" AS last_successful_check_at,
           "LastAttemptResult" AS last_attempt_result
           FROM board.board_sync WHERE "Product"=$1 FOR UPDATE"#,
    )
    .bind(product)
    .fetch_one(&mut **tx)
    .await?)
}

async fn load_generation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    product: &str,
    generation: i64,
) -> Result<crate::BoardGenerationRow, BoardError> {
    Ok(sqlx::query_as::<_, crate::BoardGenerationRow>(
        r#"SELECT "Product" AS product, "Generation" AS generation, "CommitSha" AS commit_sha,
           "RulesVersion" AS rules_version, "RulesEpoch" AS rules_epoch, "PublishedAt" AS published_at
           FROM board.board_generation WHERE "Product"=$1 AND "Generation"=$2"#,
    ).bind(product).bind(generation).fetch_one(&mut **tx).await?)
}

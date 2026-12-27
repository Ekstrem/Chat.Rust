use std::{collections::HashSet, sync::Arc};

use async_trait::async_trait;
use board_contracts::{BoardOptions, BoardProjectOptions};
use board_storage::{BoardError, BoardHeadGuard, BoardStore, PublishInput, PublishOutcome};

use crate::{
    git::{validate_path, GitSnapshotReader},
    BoardCardParser, BoardIndexError, BoardRulesVersion,
};

#[async_trait]
pub trait GitRead: Send + Sync {
    async fn read_head(&self, repo_root: &str, branch: &str) -> Result<String, BoardIndexError>;
    async fn read_card_text(
        &self,
        repo_root: &str,
        commit_sha: &str,
        relative_path: &str,
    ) -> Result<String, BoardIndexError>;
}

#[async_trait]
impl<T: GitRead + ?Sized> GitRead for Arc<T> {
    async fn read_head(&self, repo_root: &str, branch: &str) -> Result<String, BoardIndexError> {
        (**self).read_head(repo_root, branch).await
    }
    async fn read_card_text(
        &self,
        repo_root: &str,
        commit_sha: &str,
        relative_path: &str,
    ) -> Result<String, BoardIndexError> {
        (**self)
            .read_card_text(repo_root, commit_sha, relative_path)
            .await
    }
}

#[async_trait]
impl GitRead for GitSnapshotReader {
    async fn read_head(&self, repo_root: &str, branch: &str) -> Result<String, BoardIndexError> {
        GitSnapshotReader::read_head(self, repo_root, branch).await
    }
    async fn read_card_text(
        &self,
        repo_root: &str,
        commit_sha: &str,
        relative_path: &str,
    ) -> Result<String, BoardIndexError> {
        GitSnapshotReader::read_card_text(self, repo_root, commit_sha, relative_path).await
    }
}

pub struct BoardIndexer<R = GitSnapshotReader> {
    reader: R,
    parser: BoardCardParser,
}

impl Default for BoardIndexer<GitSnapshotReader> {
    fn default() -> Self {
        Self::new(GitSnapshotReader)
    }
}

impl<R: GitRead> BoardIndexer<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            parser: BoardCardParser,
        }
    }

    pub async fn publish(
        &self,
        store: &BoardStore,
        options: &BoardOptions,
        product: &str,
    ) -> Result<PublishOutcome, BoardIndexError> {
        let project = options.projects.get(product).ok_or_else(|| {
            BoardIndexError::InvalidArgument("Продукт отсутствует в доверенной конфигурации".into())
        })?;
        let observed = store.observed_generation(product).await?;
        let mut rules_version = None;
        let result = self
            .publish_inner(
                store,
                options,
                product,
                project,
                observed,
                &mut rules_version,
            )
            .await;
        if result.is_err() && !matches!(&result, Err(BoardIndexError::Board(_))) {
            store
                .mark_failure(
                    product,
                    project.rules_epoch,
                    rules_version.as_deref(),
                    observed,
                )
                .await?;
        }
        result
    }

    async fn publish_inner(
        &self,
        store: &BoardStore,
        options: &BoardOptions,
        product: &str,
        project: &BoardProjectOptions,
        observed: Option<i64>,
        rules_version: &mut Option<String>,
    ) -> Result<PublishOutcome, BoardIndexError> {
        if project.rules_epoch <= 0 {
            return Err(BoardIndexError::InvalidArgument(
                "Board:Projects:RulesEpoch должен быть положительным".into(),
            ));
        }
        if project.card_paths.iter().collect::<HashSet<_>>().len() != project.card_paths.len() {
            return Err(BoardIndexError::InvalidData(
                "Дубли путей в манифесте".into(),
            ));
        }
        for path in &project.card_paths {
            validate_path(path)?;
        }
        let rules = BoardRulesVersion::compute(options, project);
        *rules_version = Some(rules.clone());
        let sha = self
            .reader
            .read_head(&project.repository_path, &project.branch)
            .await?;
        let mut cards = Vec::with_capacity(project.card_paths.len());
        for path in &project.card_paths {
            let text = self
                .reader
                .read_card_text(&project.repository_path, &sha, path)
                .await?;
            cards.push(self.parser.parse(
                path,
                &text,
                project.coordinator_role.as_deref(),
                &project.known_roles,
            )?);
        }
        if cards
            .iter()
            .map(|card| card.card_id.as_str())
            .collect::<HashSet<_>>()
            .len()
            != cards.len()
        {
            return Err(BoardIndexError::InvalidData(
                "Дубли cardId в манифесте".into(),
            ));
        }
        let input = PublishInput {
            product: product.into(),
            commit_sha: sha.clone(),
            rules_version: rules,
            rules_epoch: project.rules_epoch,
            cards,
        };
        let guard = GitHeadGuard {
            reader: &self.reader,
            repo: &project.repository_path,
            branch: &project.branch,
            expected: &sha,
        };
        Ok(store.publish(&input, observed, Some(&guard)).await?)
    }
}

struct GitHeadGuard<'a, R> {
    reader: &'a R,
    repo: &'a str,
    branch: &'a str,
    expected: &'a str,
}

#[async_trait]
impl<R: GitRead> BoardHeadGuard for GitHeadGuard<'_, R> {
    async fn check(&self) -> Result<(), BoardError> {
        let latest = self
            .reader
            .read_head(self.repo, self.branch)
            .await
            .map_err(|error| BoardError::Failure(error.to_string()))?;
        if latest != self.expected {
            return Err(BoardError::Failure(
                "HEAD изменился до публикации; будет повторная сборка".into(),
            ));
        }
        Ok(())
    }
}

pub async fn poll_once<R: GitRead>(
    indexer: &BoardIndexer<R>,
    store: &BoardStore,
    options: &BoardOptions,
) -> Vec<(String, Result<PublishOutcome, BoardIndexError>)> {
    let mut results = Vec::new();
    for product in options.projects.keys() {
        results.push((
            product.clone(),
            indexer.publish(store, options, product).await,
        ));
    }
    results
}

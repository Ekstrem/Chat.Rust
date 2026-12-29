use async_trait::async_trait;
use board_contracts::{BoardCursorCodec, BoardOptions, BoardProjectOptions};
use board_indexer::{BoardIndexError, BoardIndexer, GitRead, GitSnapshotReader};
use board_storage::{BoardError, BoardStore, PublishOutcome};
use sqlx::PgPool;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::Duration,
};
use uuid::Uuid;

const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";
struct Repo {
    root: PathBuf,
}
impl Repo {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("board-concurrency-git-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-b", "main"]);
        repo
    }
    fn path(&self) -> &str {
        self.root.to_str().unwrap()
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Board Concurrency",
            "-c",
            "user.email=board@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let name = self
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if self.root.parent() == Some(Path::new(&std::env::temp_dir()))
            && name.starts_with("board-concurrency-git-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}
async fn store() -> BoardStore {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("board_concurrency_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{database}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url.rsplit_once('/').unwrap();
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    let store = BoardStore::connect(&format!("{base}/{database}?{query}"))
        .await
        .unwrap();
    store.migrate().await.unwrap();
    store
}
fn options(repo: &str, paths: &[&str], epoch: i64) -> BoardOptions {
    let project = BoardProjectOptions {
        repository_path: repo.into(),
        branch: "main".into(),
        card_paths: paths.iter().map(|v| v.to_string()).collect(),
        rules_epoch: epoch,
        known_roles: ["@BE", "@LM"].into_iter().map(Into::into).collect(),
        coordinator_role: Some("@LM".into()),
    };
    BoardOptions {
        projects: BTreeMap::from([("Chat".into(), project)]),
        poll_seconds: 30,
        max_age_seconds: 30,
        parser_version: "board-card-v1".into(),
        next_action_version: "board-next-v1".into(),
    }
}
async fn list(store: &BoardStore) -> board_contracts::BoardListDto {
    store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            50,
            None,
            false,
            &BoardCursorCodec::new(KEY).unwrap(),
            30,
        )
        .await
        .unwrap()
}

struct BlockingGit {
    inner: GitSnapshotReader,
    fail: bool,
    started: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
impl BlockingGit {
    fn new(fail: bool) -> Self {
        Self {
            inner: GitSnapshotReader,
            fail,
            started: tokio::sync::Notify::new(),
            release: tokio::sync::Notify::new(),
        }
    }
    async fn wait_started(&self) {
        self.started.notified().await;
    }
    fn release(&self) {
        self.release.notify_one();
    }
}
#[async_trait]
impl GitRead for BlockingGit {
    async fn read_head(&self, repo: &str, branch: &str) -> Result<String, BoardIndexError> {
        self.inner.read_head(repo, branch).await
    }
    async fn read_card_text(
        &self,
        repo: &str,
        sha: &str,
        path: &str,
    ) -> Result<String, BoardIndexError> {
        self.started.notify_one();
        self.release.notified().await;
        if self.fail {
            return Err(BoardIndexError::Git(
                "Simulated old-indexer read failure".into(),
            ));
        }
        self.inner.read_card_text(repo, sha, path).await
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn superseded_build_success_or_failure_cannot_overwrite_or_mark_new_snapshot_stale() {
    for old_build_fails in [false, true] {
        let repo = Repo::new();
        repo.write("cards/BE-001.md", "# BE-001 — Старое\n**Статус:** ToDo\n");
        repo.commit();
        let store = store().await;
        let options = options(repo.path(), &["cards/BE-001.md"], 1);
        let blocking = Arc::new(BlockingGit::new(old_build_fails));
        let old_indexer = BoardIndexer::new(blocking.clone());
        let old_store = store.clone();
        let old_options = options.clone();
        let old_task =
            tokio::spawn(
                async move { old_indexer.publish(&old_store, &old_options, "Chat").await },
            );
        tokio::time::timeout(Duration::from_secs(10), blocking.wait_started())
            .await
            .unwrap();
        repo.write(
            "cards/BE-001.md",
            "# BE-001 — Новое\n**Статус:** В работе\n**Исполнитель:** @BE\n",
        );
        let latest_sha = repo.commit();
        assert_eq!(
            BoardIndexer::default()
                .publish(&store, &options, "Chat")
                .await
                .unwrap(),
            PublishOutcome::Published(1)
        );
        let current_sync = store.sync("Chat").await.unwrap().unwrap();
        blocking.release();
        let old_result = old_task.await.unwrap();
        if old_build_fails {
            assert!(old_result.is_err());
        } else {
            assert_eq!(old_result.unwrap(), PublishOutcome::Superseded);
        }
        let result = list(&store).await;
        assert_eq!(result.snapshot.commit_sha, latest_sha);
        assert_eq!(result.snapshot.freshness, "fresh");
        assert_eq!(result.snapshot.generation, 1);
        assert_eq!(result.items[0].title, "Новое");
        assert_eq!(result.items.len(), 1);
        let after = store.sync("Chat").await.unwrap().unwrap();
        assert_eq!(after.active_generation, current_sync.active_generation);
        assert_eq!(after.last_checked_at, current_sync.last_checked_at);
        assert_eq!(
            after.last_successful_check_at,
            current_sync.last_successful_check_at
        );
        assert_eq!(after.last_attempt_result, "ok");
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn rules_epoch_fences_old_worker_rejects_equal_conflict_and_allows_explicit_rollback() {
    let repo = Repo::new();
    repo.write("cards/BE-001.md", "# BE-001 — Первая\n**Статус:** ToDo\n");
    repo.write(
        "cards/BE-002.md",
        "# BE-002 — Вторая\n**Статус:** В работе\n**Исполнитель:** @BE\n",
    );
    let same_sha = repo.commit();
    let store = store().await;
    let old = options(repo.path(), &["cards/BE-001.md"], 1);
    let updated = options(repo.path(), &["cards/BE-001.md", "cards/BE-002.md"], 2);
    let indexer = BoardIndexer::default();
    indexer.publish(&store, &old, "Chat").await.unwrap();
    let first = list(&store).await;
    assert_eq!(first.items.len(), 1);
    indexer.publish(&store, &updated, "Chat").await.unwrap();
    let second = list(&store).await;
    assert_eq!(second.snapshot.commit_sha, same_sha);
    assert_ne!(second.snapshot.rules_version, first.snapshot.rules_version);
    assert_eq!(second.snapshot.generation, first.snapshot.generation + 1);
    assert_eq!(second.items.len(), 2);
    let state = store.sync("Chat").await.unwrap().unwrap();
    assert_eq!(state.max_published_epoch, Some(2));

    assert_eq!(
        indexer.publish(&store, &old, "Chat").await.unwrap(),
        PublishOutcome::EpochFenced
    );
    let fenced = store.sync("Chat").await.unwrap().unwrap();
    assert_eq!(fenced.active_generation, state.active_generation);
    assert_eq!(fenced.last_checked_at, state.last_checked_at);
    assert_eq!(fenced.last_attempt_result, "ok");
    let old_invalid = options(repo.path(), &["cards/BE-404.md"], 1);
    assert!(indexer.publish(&store, &old_invalid, "Chat").await.is_err());
    let after_failure = store.sync("Chat").await.unwrap().unwrap();
    assert_eq!(after_failure.active_generation, state.active_generation);
    assert_eq!(after_failure.last_checked_at, state.last_checked_at);
    assert_eq!(after_failure.last_attempt_result, "ok");

    let conflict = options(repo.path(), &["cards/BE-001.md"], 2);
    assert!(matches!(
        indexer.publish(&store, &conflict, "Chat").await,
        Err(BoardIndexError::Board(BoardError::RulesConflict(_)))
    ));
    let after_conflict = store.sync("Chat").await.unwrap().unwrap();
    assert_eq!(after_conflict.active_generation, state.active_generation);
    assert_eq!(after_conflict.last_checked_at, state.last_checked_at);
    assert_eq!(after_conflict.last_attempt_result, "ok");

    let rollback = options(repo.path(), &["cards/BE-001.md"], 3);
    indexer.publish(&store, &rollback, "Chat").await.unwrap();
    let restored = list(&store).await;
    assert_eq!(restored.snapshot.commit_sha, same_sha);
    assert_eq!(
        restored.snapshot.rules_version,
        first.snapshot.rules_version
    );
    assert_eq!(restored.snapshot.generation, second.snapshot.generation + 1);
    assert_eq!(restored.items.len(), 1);
    assert_eq!(
        store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .max_published_epoch,
        Some(3)
    );
    assert_eq!(
        indexer.publish(&store, &updated, "Chat").await.unwrap(),
        PublishOutcome::EpochFenced
    );
    assert_eq!(
        store.sync("Chat").await.unwrap().unwrap().active_generation,
        Some(restored.snapshot.generation)
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn parallel_same_commit_and_restart_keep_one_consistent_generation() {
    let repo = Repo::new();
    repo.write("cards/BE-001.md", "# BE-001 — Одна\n**Статус:** ToDo\n");
    repo.commit();
    let store = store().await;
    let options = options(repo.path(), &["cards/BE-001.md"], 1);
    let indexer = BoardIndexer::default();
    let (left, right) = tokio::join!(
        indexer.publish(&store, &options, "Chat"),
        indexer.publish(&store, &options, "Chat")
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, PublishOutcome::Published(1)))
            .count(),
        1
    );
    assert!(outcomes.iter().all(|outcome| matches!(
        outcome,
        PublishOutcome::Published(1) | PublishOutcome::Unchanged(1) | PublishOutcome::Superseded
    )));
    assert_eq!(store.generation_count("Chat").await.unwrap(), 1);
    assert_eq!(store.card_count("Chat", 1).await.unwrap(), 1);
    let restarted_store = BoardStore::new(store.pool().clone());
    let restarted = BoardIndexer::default();
    assert_eq!(
        restarted
            .publish(&restarted_store, &options, "Chat")
            .await
            .unwrap(),
        PublishOutcome::Unchanged(1)
    );
    assert_eq!(restarted_store.generation_count("Chat").await.unwrap(), 1);
    let result = list(&restarted_store).await;
    assert_eq!(result.snapshot.freshness, "fresh");
    assert_eq!(result.items.len(), 1);
}

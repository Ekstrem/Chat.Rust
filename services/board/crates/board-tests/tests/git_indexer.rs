use async_trait::async_trait;
use board_contracts::{BoardCursorCodec, BoardOptions, BoardProjectOptions};
use board_indexer::{poll_once, BoardIndexError, BoardIndexer, GitRead};
use board_storage::{BoardError, BoardStore, PublishOutcome};
use sqlx::PgPool;
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
};
use uuid::Uuid;

const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";

struct GitRepo {
    root: PathBuf,
}
impl GitRepo {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("board-rust-git-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-b", "main"]);
        repo
    }
    fn path(&self) -> &str {
        self.root.to_str().unwrap()
    }
    fn write(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    fn commit(&self) -> String {
        self.git(&["add", "-A"]);
        self.commit_index()
    }
    fn commit_index(&self) -> String {
        self.git(&[
            "-c",
            "user.name=Board Rust Test",
            "-c",
            "user.email=board@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "fixture",
        ]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }
    fn symlink_entry(&self, relative: &str, target: &str) {
        let mut child = Command::new("git")
            .args(["hash-object", "-w", "--stdin"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(target.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let blob = String::from_utf8(output.stdout).unwrap().trim().to_owned();
        self.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{blob},{relative}"),
        ]);
        self.commit_index();
    }
    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .args(args)
            .current_dir(&self.root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for GitRepo {
    fn drop(&mut self) {
        let name = self
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if self.root.parent() == Some(Path::new(&std::env::temp_dir()))
            && name.starts_with("board-rust-git-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

async fn store() -> BoardStore {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("board_git_{}", Uuid::new_v4().simple());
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

fn project(repo: &str, paths: &[&str], epoch: i64) -> BoardProjectOptions {
    BoardProjectOptions {
        repository_path: repo.into(),
        branch: "main".into(),
        card_paths: paths.iter().map(|path| path.to_string()).collect(),
        rules_epoch: epoch,
        known_roles: ["@LM", "@BE", "@AR"].into_iter().map(Into::into).collect(),
        coordinator_role: Some("@LM".into()),
    }
}
fn options(projects: impl IntoIterator<Item = (String, BoardProjectOptions)>) -> BoardOptions {
    BoardOptions {
        projects: projects.into_iter().collect::<BTreeMap<_, _>>(),
        poll_seconds: 30,
        max_age_seconds: 30,
        parser_version: "board-card-v1".into(),
        next_action_version: "board-next-v1".into(),
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn real_git_invalid_snapshot_stays_stale_then_recovers() {
    let repo = GitRepo::new();
    repo.write(
        "cards/BE-001.md",
        "# BE-001 — Работа\n**Статус:** На проверке\n**Проверяет:** @AR\n",
    );
    let first_sha = repo.commit();
    let store = store().await;
    let indexer = BoardIndexer::default();
    let options = options([("Chat".into(), project(repo.path(), &["cards/BE-001.md"], 1))]);
    assert_eq!(
        indexer.publish(&store, &options, "Chat").await.unwrap(),
        PublishOutcome::Published(1)
    );
    let codec = BoardCursorCodec::new(KEY).unwrap();
    let first = store
        .list(
            "Chat",
            "Chat|@AR|agent",
            "@AR",
            None,
            50,
            None,
            true,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(first.snapshot.commit_sha, first_sha);
    assert_eq!(first.items[0].next_role.as_deref(), Some("@AR"));
    assert_eq!(
        indexer.publish(&store, &options, "Chat").await.unwrap(),
        PublishOutcome::Unchanged(1)
    );
    repo.write(
        "cards/BE-001.md",
        "# BE-001 — Работа\n**Статус:** Неверный\n",
    );
    repo.commit();
    assert!(indexer.publish(&store, &options, "Chat").await.is_err());
    let stale = store
        .list(
            "Chat",
            "Chat|@AR|agent",
            "@AR",
            None,
            50,
            None,
            true,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(stale.snapshot.generation, 1);
    assert_eq!(stale.snapshot.commit_sha, first_sha);
    assert_eq!(stale.snapshot.freshness, "stale");
    assert_eq!(stale.items[0].next_role.as_deref(), Some("@AR"));
    repo.write(
        "cards/BE-001.md",
        "# BE-001 — Работа\n**Статус:** В работе\n**Исполнитель:** @BE\n",
    );
    let recovered_sha = repo.commit();
    assert_eq!(
        indexer.publish(&store, &options, "Chat").await.unwrap(),
        PublishOutcome::Published(2)
    );
    let recovered = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            50,
            None,
            true,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(recovered.snapshot.freshness, "fresh");
    assert_eq!(recovered.snapshot.commit_sha, recovered_sha);
    assert_eq!(recovered.items[0].next_role.as_deref(), Some("@BE"));
    assert_eq!(
        store
            .list(
                "Chat",
                "Chat|@AR|agent",
                "@AR",
                None,
                50,
                None,
                true,
                &codec,
                30
            )
            .await
            .unwrap()
            .total,
        0
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn missing_duplicate_and_symlink_never_publish_partial_generation() {
    let repo = GitRepo::new();
    repo.write("cards/BE-001.md", "# BE-001 — Одна\n**Статус:** ToDo\n");
    repo.commit();
    let store = store().await;
    let indexer = BoardIndexer::default();
    let missing = options([("Chat".into(), project(repo.path(), &["cards/BE-404.md"], 1))]);
    assert!(indexer.publish(&store, &missing, "Chat").await.is_err());
    assert_eq!(
        store.sync("Chat").await.unwrap().unwrap().active_generation,
        None
    );
    assert_eq!(
        store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .last_attempt_result,
        "error"
    );
    assert_eq!(store.generation_count("Chat").await.unwrap(), 0);
    let duplicate_path = options([(
        "Chat".into(),
        project(repo.path(), &["cards/BE-001.md", "cards/BE-001.md"], 1),
    )]);
    assert!(indexer
        .publish(&store, &duplicate_path, "Chat")
        .await
        .is_err());
    repo.write(
        "cards/BE-001-copy.md",
        "# BE-001 — Дубль\n**Статус:** ToDo\n",
    );
    repo.commit();
    let duplicate_id = options([(
        "Chat".into(),
        project(repo.path(), &["cards/BE-001.md", "cards/BE-001-copy.md"], 1),
    )]);
    assert!(indexer
        .publish(&store, &duplicate_id, "Chat")
        .await
        .is_err());
    assert_eq!(store.generation_count("Chat").await.unwrap(), 0);
    repo.symlink_entry("cards/BE-001.md", "cards/target.md");
    let symlink = options([("Chat".into(), project(repo.path(), &["cards/BE-001.md"], 1))]);
    assert!(indexer.publish(&store, &symlink, "Chat").await.is_err());
    assert_eq!(store.generation_count("Chat").await.unwrap(), 0);
    assert!(matches!(
        store.card("Chat", "BE-001", 30).await,
        Err(BoardError::NotBuilt)
    ));
}

struct ChangingGit {
    calls: Mutex<u32>,
    first: String,
    second: String,
}
#[async_trait]
impl GitRead for ChangingGit {
    async fn read_head(&self, _repo: &str, _branch: &str) -> Result<String, BoardIndexError> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        Ok(if *calls == 1 {
            self.first.clone()
        } else {
            self.second.clone()
        })
    }
    async fn read_card_text(
        &self,
        _repo: &str,
        _sha: &str,
        _path: &str,
    ) -> Result<String, BoardIndexError> {
        Ok("# BE-001 — Изменился HEAD\n**Статус:** ToDo\n".into())
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn head_guard_and_poller_failure_isolation_preserve_consistency() {
    let head_store = store().await;
    let changing = ChangingGit {
        calls: Mutex::new(0),
        first: "a".repeat(40),
        second: "b".repeat(40),
    };
    let indexer = BoardIndexer::new(changing);
    let head_options = options([("Chat".into(), project("unused", &["cards/BE-001.md"], 1))]);
    assert!(indexer
        .publish(&head_store, &head_options, "Chat")
        .await
        .is_err());
    assert_eq!(head_store.generation_count("Chat").await.unwrap(), 0);
    assert_eq!(
        head_store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .last_attempt_result,
        "error"
    );
    let repo = GitRepo::new();
    repo.write("cards/BE-001.md", "# BE-001 — Валидная\n**Статус:** ToDo\n");
    repo.commit();
    let poll_store = store().await;
    let poll_options = options([
        ("A".into(), project(repo.path(), &["cards/missing.md"], 1)),
        ("Chat".into(), project(repo.path(), &["cards/BE-001.md"], 1)),
    ]);
    let results = poll_once(&BoardIndexer::default(), &poll_store, &poll_options).await;
    assert_eq!(results.len(), 2);
    assert!(results[0].1.is_err());
    assert!(results[1].1.is_ok());
    assert_eq!(
        poll_store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .active_generation,
        Some(1)
    );
}

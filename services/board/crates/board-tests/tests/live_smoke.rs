use serde_json::Value;
use sqlx::PgPool;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};
use uuid::Uuid;

const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";

struct Repo {
    root: PathBuf,
}
impl Repo {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("board-live-git-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let repo = Self { root };
        repo.git(&["init", "-b", "main"]);
        repo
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
            "user.name=Board Live Test",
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
            && name.starts_with("board-live-git-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn database() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("board_live_{}", Uuid::new_v4().simple());
    sqlx::query(&format!("CREATE DATABASE \"{name}\""))
        .execute(&admin)
        .await
        .unwrap();
    admin.close().await;
    let (base, current) = admin_url.rsplit_once('/').unwrap();
    let query = current
        .split_once('?')
        .map(|(_, query)| query)
        .unwrap_or("");
    format!("{base}/{name}?{query}")
}

fn http_get(port: u16, path: &str, token: Option<&str>) -> std::io::Result<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Connection: close\r\n\r\n"
    )?;
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes)?;
    let split = bytes
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap();
    let headers = String::from_utf8_lossy(&bytes[..split]);
    let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
    let mut body = &bytes[split + 4..];
    let mut decoded = Vec::new();
    if headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        loop {
            let end = body
                .windows(2)
                .position(|window| window == b"\r\n")
                .unwrap();
            let size =
                usize::from_str_radix(std::str::from_utf8(&body[..end]).unwrap(), 16).unwrap();
            body = &body[end + 2..];
            if size == 0 {
                break;
            }
            decoded.extend_from_slice(&body[..size]);
            body = &body[size + 2..];
        }
    } else {
        decoded.extend_from_slice(body);
    }
    Ok((status, String::from_utf8(decoded).unwrap()))
}

#[tokio::test]
#[ignore = "requires BOARD_LIVE_SMOKE=1, BOARD_API_BIN and disposable PostgreSQL"]
async fn isolated_standalone_process_polls_git_and_serves_authenticated_snapshot() {
    assert_eq!(std::env::var("BOARD_LIVE_SMOKE").as_deref(), Ok("1"));
    let binary = std::env::var("BOARD_API_BIN").expect("BOARD_API_BIN required");
    let repo = Repo::new();
    repo.write(
        "cards/BE-001.md",
        "# BE-001 — Живой smoke\n**Статус:** В работе\n**Исполнитель:** @BE\n",
    );
    let sha = repo.commit();
    let database = database().await;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let child = Command::new(binary)
        .env("CHAT_BIND_ADDR", format!("127.0.0.1:{port}"))
        .env("CHAT_BOARD_POSTGRES_URL", database)
        .env("CHAT_JWT_SIGNING_KEY", KEY)
        .env("Board__EnablePoller", "true")
        .env("Board__PollSeconds", "1")
        .env("Board__MaxAgeSeconds", "30")
        .env(
            "Board__Projects__Chat__RepositoryPath",
            repo.root.to_str().unwrap(),
        )
        .env("Board__Projects__Chat__Branch", "main")
        .env("Board__Projects__Chat__RulesEpoch", "1")
        .env("Board__Projects__Chat__KnownRoles__0", "@BE")
        .env("Board__Projects__Chat__CardPaths__0", "cards/BE-001.md")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let _child = ChildGuard(child);
    let token = jsonwebtoken::encode(&jsonwebtoken::Header::default(), &serde_json::json!({
        "iss":"chat","aud":"chat","exp":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()+600,
        "product":"Chat","role":"@BE","kind":"agent"
    }), &jsonwebtoken::EncodingKey::from_secret(KEY.as_bytes())).unwrap();
    let mut visible = None;
    for _ in 0..60 {
        if let Ok((status, body)) = http_get(port, "/api/boards/Chat/my-actions", Some(&token)) {
            if status == 200 {
                visible = Some(serde_json::from_str::<Value>(&body).unwrap());
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let visible = visible.expect("standalone Board did not publish");
    assert_eq!(visible["snapshot"]["commitSha"], serde_json::json!(sha));
    assert_eq!(visible["items"][0]["nextRole"], "@BE");
    assert_eq!(
        http_get(port, "/api/boards/Chat/my-actions", None)
            .unwrap()
            .0,
        401
    );
    assert_eq!(http_get(port, "/health", None).unwrap().0, 200);
}

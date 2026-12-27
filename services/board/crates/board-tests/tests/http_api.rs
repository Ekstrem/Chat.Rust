use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use board_api::build_app;
use board_contracts::{BoardOptions, BoardProjectOptions, BoardSourceCard};
use board_indexer::BoardIndexer;
use board_storage::{BoardStore, PublishInput, PublishOutcome};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";

#[derive(Serialize)]
struct Claims<'a> {
    iss: &'a str,
    aud: &'a str,
    exp: usize,
    nbf: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    product: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<&'a str>,
}

fn custom_token(
    issuer: &str,
    audience: &str,
    key: &str,
    seconds: i64,
    product: Option<&str>,
    role: Option<&str>,
    kind: Option<&str>,
) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    encode(
        &Header::default(),
        &Claims {
            iss: issuer,
            aud: audience,
            exp: (now + seconds) as usize,
            nbf: (now - 1) as usize,
            product,
            role,
            kind,
        },
        &EncodingKey::from_secret(key.as_bytes()),
    )
    .unwrap()
}
fn token(product: &str, role: &str) -> String {
    custom_token(
        "chat",
        "chat",
        KEY,
        600,
        Some(product),
        Some(role),
        Some("agent"),
    )
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    token: Option<&str>,
) -> (StatusCode, String, axum::http::HeaderMap) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    if let Some(token) = token {
        builder.headers_mut().insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
    }
    let response = app.clone().oneshot(builder).await.unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8(bytes.to_vec()).unwrap(), headers)
}
async fn get(app: &Router, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let (status, body, _) = request(app, "GET", path, token).await;
    (
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&body).unwrap_or_else(|_| json!(body))
        },
    )
}

async fn store() -> BoardStore {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("board_http_{}", Uuid::new_v4().simple());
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
fn project(repo: &str, paths: &[&str], roles: &[&str]) -> BoardProjectOptions {
    BoardProjectOptions {
        repository_path: repo.into(),
        branch: "main".into(),
        card_paths: paths.iter().map(|v| v.to_string()).collect(),
        rules_epoch: 1,
        known_roles: roles.iter().map(|v| v.to_string()).collect(),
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
fn card(id: &str, title: &str, status: &str, next_role: Option<&str>) -> BoardSourceCard {
    BoardSourceCard {
        card_id: id.into(),
        title: title.into(),
        status: status.into(),
        source_path: format!("cards/{id}.md"),
        next_action: next_role.map(|_| "Исполнить".into()),
        next_role: next_role.map(Into::into),
        block_reason: None,
        unblock_condition: None,
        diagnostic: None,
    }
}
fn input(product: &str, sha: char, cards: Vec<BoardSourceCard>) -> PublishInput {
    PublishInput {
        product: product.into(),
        commit_sha: sha.to_string().repeat(40),
        rules_version: "rules-1".into(),
        rules_epoch: 1,
        cards,
    }
}

struct GitRepo {
    root: PathBuf,
}
impl GitRepo {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("board-http-git-{}", Uuid::new_v4().simple()));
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
            "user.name=Board HTTP Test",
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
impl Drop for GitRepo {
    fn drop(&mut self) {
        let name = self
            .root
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        if self.root.parent() == Some(Path::new(&std::env::temp_dir()))
            && name.starts_with("board-http-git-")
        {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL and local git"]
async fn standalone_http_git_product_isolation_health_and_no_write() {
    let repo = GitRepo::new();
    repo.write(
        "cards/BE-001.md",
        "# BE-001 — Тестовая задача\n**Статус:** В работе\n**Исполнитель:** @BE\n",
    );
    repo.write(
        "diary/BE-001.md",
        "# BE-001 — Другой проект\n**Статус:** В работе\n**Исполнитель:** @FE\n",
    );
    let sha = repo.commit();
    let store = store().await;
    let options = options([
        (
            "Chat".into(),
            project(repo.path(), &["cards/BE-001.md"], &["@BE", "@LM"]),
        ),
        (
            "XDiary".into(),
            project(repo.path(), &["diary/BE-001.md"], &["@FE", "@LM"]),
        ),
    ]);
    let app = build_app(store.clone(), options.clone(), KEY).unwrap();
    assert_eq!(
        get(&app, "/api/boards/Chat/cards", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let chat_token = token("Chat", "@BE");
    let (unbuilt, body) = get(&app, "/api/boards/Chat/cards", Some(&chat_token)).await;
    assert_eq!(unbuilt, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "snapshot not built");
    let indexer = BoardIndexer::default();
    indexer.publish(&store, &options, "Chat").await.unwrap();
    indexer.publish(&store, &options, "XDiary").await.unwrap();
    let (status, actions) = get(&app, "/api/boards/Chat/my-actions", Some(&chat_token)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(actions["snapshot"]["commitSha"], json!(sha));
    assert_eq!(actions["snapshot"]["freshness"], "fresh");
    assert_eq!(actions["total"], 1);
    assert_eq!(actions["items"][0]["nextRole"], "@BE");
    assert_eq!(actions["items"][0]["sourcePath"], "cards/BE-001.md");
    let (detail_status, detail) =
        get(&app, "/api/boards/Chat/cards/BE-001", Some(&chat_token)).await;
    assert_eq!(detail_status, StatusCode::OK);
    assert_eq!(detail["item"]["title"], "Тестовая задача");
    assert_eq!(
        get(&app, "/api/boards/XDiary/cards/BE-001", Some(&chat_token))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let diary_token = token("XDiary", "@FE");
    let (_, diary) = get(&app, "/api/boards/XDiary/my-actions", Some(&diary_token)).await;
    assert_eq!(diary["items"][0]["title"], "Другой проект");
    assert_eq!(
        request(
            &app,
            "POST",
            "/api/boards/XDiary/cards/BE-001/close",
            Some(&diary_token)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, health, _) = request(&app, "GET", "/hc", None).await;
    assert_eq!(health, "Healthy");
    assert_eq!(get(&app, "/health", None).await.1["status"], "ok");
    assert_eq!(get(&app, "/metrics", None).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cursor_pagination_validation_and_generation_conflict_match_contract() {
    let store = store().await;
    let options = options([
        ("Chat".into(), project("unused", &[], &["@BE"])),
        ("XDiary".into(), project("unused", &[], &["@FE"])),
        ("Empty".into(), project("unused", &[], &["@BE"])),
    ]);
    let app = build_app(store.clone(), options, KEY).unwrap();
    store
        .publish(
            &input(
                "Chat",
                'a',
                vec![
                    card("BE-001", "Одна", "ToDo", None),
                    card("BE-002", "Две", "ToDo", None),
                ],
            ),
            None,
            None,
        )
        .await
        .unwrap();
    store
        .publish(
            &input("XDiary", 'd', vec![card("BE-001", "Diary", "ToDo", None)]),
            None,
            None,
        )
        .await
        .unwrap();
    let chat_token = token("Chat", "@BE");
    let (_, first) = get(&app, "/api/boards/Chat/cards?limit=1", Some(&chat_token)).await;
    assert_eq!(first["total"], 2);
    assert_eq!(first["items"][0]["cardId"], "BE-001");
    let cursor = first["nextCursor"].as_str().unwrap();
    let (_, second) = get(
        &app,
        &format!("/api/boards/Chat/cards?limit=1&cursor={cursor}"),
        Some(&chat_token),
    )
    .await;
    assert_eq!(second["items"][0]["cardId"], "BE-002");
    assert_eq!(second["total"], 2);
    assert_eq!(
        get(
            &app,
            &format!("/api/boards/Chat/my-actions?cursor={cursor}"),
            Some(&chat_token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(
            &app,
            &format!("/api/boards/Chat/cards?cursor={cursor}x"),
            Some(&chat_token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let diary_token = token("XDiary", "@FE");
    assert_eq!(
        get(
            &app,
            &format!("/api/boards/XDiary/cards?cursor={cursor}"),
            Some(&diary_token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/boards/Chat/cards?limit=0", Some(&chat_token))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/boards/Chat/cards?limit=101", Some(&chat_token))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app, "/api/boards/Chat/cards?status=bad", Some(&chat_token))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (missing, _, headers) = request(
        &app,
        "GET",
        "/api/boards/Chat/cards/missing",
        Some(&chat_token),
    )
    .await;
    assert_eq!(missing, StatusCode::NOT_FOUND);
    assert_eq!(headers[header::CONTENT_TYPE], "application/problem+json");
    assert_eq!(
        get(
            &app,
            "/api/boards/Empty/cards/BE-001",
            Some(&token("Empty", "@BE"))
        )
        .await
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        store
            .publish(
                &input("Chat", 'b', vec![card("BE-001", "Новая", "ToDo", None)]),
                Some(1),
                None
            )
            .await
            .unwrap(),
        PublishOutcome::Published(2)
    );
    assert_eq!(
        get(
            &app,
            &format!("/api/boards/Chat/cards?cursor={cursor}"),
            Some(&chat_token)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn jwt_boundaries_and_known_roles_are_not_an_auth_allowlist() {
    let store = store().await;
    let options = options([("Chat".into(), project("unused", &[], &["@BE"]))]);
    let app = build_app(store.clone(), options, KEY).unwrap();
    store
        .publish(
            &input("Chat", 'a', vec![card("BE-001", "Одна", "ToDo", None)]),
            None,
            None,
        )
        .await
        .unwrap();
    let bad_issuer = custom_token(
        "bad",
        "chat",
        KEY,
        600,
        Some("Chat"),
        Some("@BE"),
        Some("agent"),
    );
    let bad_audience = custom_token(
        "chat",
        "bad",
        KEY,
        600,
        Some("Chat"),
        Some("@BE"),
        Some("agent"),
    );
    let bad_key = custom_token(
        "chat",
        "chat",
        "wrong-fixture-key-with-at-least-32-bytes",
        600,
        Some("Chat"),
        Some("@BE"),
        Some("agent"),
    );
    let expired = custom_token(
        "chat",
        "chat",
        KEY,
        -120,
        Some("Chat"),
        Some("@BE"),
        Some("agent"),
    );
    for token in [bad_issuer, bad_audience, bad_key, expired] {
        assert_eq!(
            get(&app, "/api/boards/Chat/cards", Some(&token)).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        get(
            &app,
            "/api/boards/Chat/cards",
            Some(&token("XDiary", "@BE"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(
            &app,
            "/api/boards/Missing/cards",
            Some(&token("Missing", "@BE"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let no_product = custom_token("chat", "chat", KEY, 600, None, Some("@BE"), Some("agent"));
    let no_role = custom_token("chat", "chat", KEY, 600, Some("Chat"), None, Some("agent"));
    let blank_role = custom_token(
        "chat",
        "chat",
        KEY,
        600,
        Some("Chat"),
        Some(" "),
        Some("agent"),
    );
    for token in [no_product, no_role, blank_role] {
        assert_eq!(
            get(&app, "/api/boards/Chat/cards", Some(&token)).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        get(
            &app,
            "/api/boards/Chat/cards",
            Some(&token("Chat", "@OUTSIDE"))
        )
        .await
        .0,
        StatusCode::OK
    );
    let no_kind = custom_token("chat", "chat", KEY, 600, Some("Chat"), Some("@BE"), None);
    assert_eq!(
        get(&app, "/api/boards/Chat/cards", Some(&no_kind)).await.0,
        StatusCode::OK
    );
}

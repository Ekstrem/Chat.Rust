//! Deep health: readiness of the infrastructure dependencies behind `GET /health/deep`.
//!
//! The report names each dependency and gives its status and latency only. Connection strings,
//! repository paths and error texts never reach the response: a health endpoint must not become
//! a disclosure channel. Every probe runs concurrently under one bounded timeout, so a dead
//! dependency degrades the answer instead of stalling the prober.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::{json, Map, Value};

use board_indexer::GitSnapshotReader;

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone)]
enum Dependency {
    Postgres {
        name: &'static str,
        pool: sqlx::PgPool,
    },
    Git {
        name: String,
        repository: String,
        branch: String,
    },
}

/// Dependency set probed by `GET /health/deep`; the default has nothing to probe and is always ready.
#[derive(Clone, Default)]
pub struct DeepHealth {
    dependencies: Arc<Vec<Dependency>>,
}

impl DeepHealth {
    pub fn postgres(mut self, name: &'static str, pool: sqlx::PgPool) -> Self {
        Arc::make_mut(&mut self.dependencies).push(Dependency::Postgres { name, pool });
        self
    }

    /// The configured Board source: the branch head must be readable, exactly as the poller reads it.
    pub fn git(
        mut self,
        name: impl Into<String>,
        repository: impl Into<String>,
        branch: impl Into<String>,
    ) -> Self {
        Arc::make_mut(&mut self.dependencies).push(Dependency::Git {
            name: name.into(),
            repository: repository.into(),
            branch: branch.into(),
        });
        self
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/health/deep", get(probe))
            .with_state(self.clone())
    }

    /// Runs every probe concurrently under one bounded timeout and builds the report.
    pub async fn probe(&self) -> Response {
        let mut probes = tokio::task::JoinSet::new();
        for dependency in self.dependencies.iter() {
            match dependency.clone() {
                Dependency::Postgres { name, pool } => {
                    probes.spawn(async move {
                        let started = Instant::now();
                        let outcome = tokio::time::timeout(
                            PROBE_TIMEOUT,
                            sqlx::query("SELECT 1").execute(&pool),
                        )
                        .await;
                        report(
                            name,
                            started,
                            outcome.as_ref().is_ok_and(|result| result.is_ok()),
                            outcome.is_err(),
                        )
                    });
                }
                Dependency::Git {
                    name,
                    repository,
                    branch,
                } => {
                    probes.spawn(async move {
                        let started = Instant::now();
                        let outcome = tokio::time::timeout(
                            PROBE_TIMEOUT,
                            GitSnapshotReader.read_head(&repository, &branch),
                        )
                        .await;
                        let ok = outcome.as_ref().is_ok_and(|result| result.is_ok());
                        report(&name, started, ok, outcome.is_err())
                    });
                }
            }
        }
        let mut checks = Map::new();
        let mut ready = true;
        while let Some(joined) = probes.join_next().await {
            let (name, check) = joined.unwrap_or_else(|error| {
                tracing::warn!(%error, "deep health probe panicked");
                ("probe".to_owned(), json!({ "status": "fail" }))
            });
            ready &= check.get("status").and_then(Value::as_str) == Some("ok");
            checks.insert(name, check);
        }
        let status = if ready { "ok" } else { "degraded" };
        let code = if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        (
            code,
            Json(json!({ "status": status, "checks": Value::Object(checks) })),
        )
            .into_response()
    }
}

fn report(name: &str, started: Instant, ok: bool, timed_out: bool) -> (String, Value) {
    let latency_ms = started.elapsed().as_millis() as u64;
    let status = if ok {
        "ok"
    } else if timed_out {
        "timeout"
    } else {
        "fail"
    };
    (
        name.to_owned(),
        json!({ "status": status, "latency_ms": latency_ms }),
    )
}

async fn probe(State(state): State<DeepHealth>) -> Response {
    state.probe().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::Request};
    use tower::ServiceExt;

    async fn get(router: Router) -> (StatusCode, Value) {
        let response = router
            .oneshot(
                Request::builder()
                    .uri("/health/deep")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn without_dependencies_is_ready() {
        let (status, body) = get(DeepHealth::default().router()).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["status"], "ok");
        assert_eq!(body["checks"], json!({}));
    }

    #[tokio::test]
    async fn unreachable_postgres_is_degraded_without_disclosing_the_dsn() {
        // connect_lazy never dials here: the first probe discovers the unreachable address.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy(
                "postgres://health_probe_user:health_probe_password@127.0.0.1:1/health_probe_db",
            )
            .unwrap();
        let (status, body) = get(DeepHealth::default()
            .postgres("postgres_command", pool)
            .router())
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["status"], "degraded");
        // Refused connections may surface as "fail" or, when the dial outlives the probe budget, "timeout".
        let dependency_status = body["checks"]["postgres_command"]["status"]
            .as_str()
            .unwrap();
        assert!(
            dependency_status == "fail" || dependency_status == "timeout",
            "{dependency_status}"
        );
        let text = body.to_string();
        for secret in [
            "health_probe_user",
            "health_probe_password",
            "health_probe_db",
            "127.0.0.1",
        ] {
            assert!(!text.contains(secret), "deep health leaked {secret}");
        }
    }

    #[tokio::test]
    async fn readable_git_branch_is_ok_and_missing_repository_is_degraded() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("board-deep-health-{unique}"));
        std::fs::create_dir_all(&root).unwrap();
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .output()
                .expect("git")
        };
        let init = git(&["init", "-b", "main"]);
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        std::fs::write(root.join("cards"), "placeholder").unwrap();
        assert!(git(&["add", "-A"]).status.success());
        assert!(git(&[
            "-c",
            "user.name=Board Test",
            "-c",
            "user.email=board@example.test",
            "commit",
            "-m",
            "init"
        ])
        .status
        .success());
        let root_text = root.to_string_lossy().to_string();

        let (status, body) = get(DeepHealth::default()
            .git("git_Chat", root_text.clone(), "main")
            .router())
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["checks"]["git_Chat"]["status"], "ok");
        assert!(
            !body.to_string().contains(&root_text),
            "deep health leaked the repository path"
        );

        let missing = root.join("missing").to_string_lossy().to_string();
        let (status, body) = get(DeepHealth::default()
            .git("git_Chat", missing, "main")
            .router())
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["checks"]["git_Chat"]["status"], "fail");

        let _ = std::fs::remove_dir_all(&root);
    }
}

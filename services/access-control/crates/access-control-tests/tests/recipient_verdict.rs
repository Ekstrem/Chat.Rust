use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use access_control_api::{
    build_verdict_app, AccessAuth, RECIPIENT_CONSISTENCY_HEADER, RECIPIENT_CONSISTENCY_VALUE,
};
use access_control_application::{
    AccessControlQueries, AccessQueryRepository, AgentAccessProjectionConsistency,
    RecipientCanWriteQuery,
};
use access_control_internal_contracts::{
    agent_access_id, AccessTargetReadModel, AgentAccessReadModel,
};
use async_trait::async_trait;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use dtf_seedworks::RepositoryError;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::{json, Value};
use tower::ServiceExt;

const KEY: &str = "access-recipient-fixture-key-32-bytes-long";

#[tokio::test]
async fn default_verdict_neither_waits_nor_emits_recipient_marker() {
    let repository = Arc::new(FakeRepository::new(access_model(1, None)));
    let consistency = Arc::new(FakeConsistency::new(9, None));
    let app = app(repository, consistency.clone());
    let (status, headers, body) = get(
        app,
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat",
        Some(&jwt("XDiary", "@BE")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["allowed"], true);
    assert!(!headers.contains_key(RECIPIENT_CONSISTENCY_HEADER));
    assert_eq!(consistency.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn scoped_verdict_emits_marker_for_allow_and_well_formed_deny() {
    for (row, watermark, expected) in [
        (access_model(1, None), 1, true),
        (access_model(2, Some(123)), 2, false),
    ] {
        let repository = Arc::new(FakeRepository::new(row));
        let consistency = Arc::new(FakeConsistency::new(watermark, Some(watermark)));
        let app = app(repository, consistency);
        let (status, headers, body) = get(
            app,
            "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=recipient-preflight",
            Some(&jwt("XDiary", "@BE")),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["allowed"], expected);
        assert_eq!(
            headers[RECIPIENT_CONSISTENCY_HEADER].to_str().unwrap(),
            RECIPIENT_CONSISTENCY_VALUE
        );
    }
}

#[tokio::test]
async fn scoped_verdict_rejects_unknown_modes_and_caller_evaluation_inputs() {
    let repository = Arc::new(FakeRepository::new(access_model(1, None)));
    let consistency = Arc::new(FakeConsistency::new(1, Some(1)));
    let app = app(repository, consistency.clone());
    for uri in [
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=eventual",
        "/access/can-read?product=XDiary&role=%40BE&target=Chat&consistency=recipient-preflight",
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=recipient-preflight&now=0",
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=recipient-preflight&currentHourCount=0",
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=recipient-preflight&topicId=A",
    ] {
        let (status, headers, _) = get(app.clone(), uri, Some(&jwt("XDiary", "@BE"))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
        assert!(!headers.contains_key(RECIPIENT_CONSISTENCY_HEADER));
    }
    assert_eq!(consistency.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn scoped_verdict_preserves_auth_and_maps_guard_errors_to_503() {
    let repository = Arc::new(FakeRepository::new(access_model(1, None)));
    let consistency = Arc::new(FakeConsistency::new(1, Some(1)));
    let router = app(repository, consistency);
    let uri = "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=recipient-preflight";
    assert_eq!(
        get(router.clone(), uri, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(router.clone(), uri, Some(&jwt("XDiary", "@TE")))
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    let repository = Arc::new(FakeRepository::new(access_model(1, None)));
    let consistency = Arc::new(FakeConsistency::new(1, Some(1)));
    consistency.fail.store(true, Ordering::SeqCst);
    let (status, headers, body) = get(
        app(repository, consistency),
        uri,
        Some(&jwt("XDiary", "@BE")),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!headers.contains_key(RECIPIENT_CONSISTENCY_HEADER));
    assert_eq!(body["title"], "Service Unavailable");
    assert_eq!(body["status"], 503);
    assert!(body.get("reason").is_none());
    assert!(!body.to_string().contains("watermark failed"));
}

#[tokio::test]
async fn empty_consistency_retains_default_verdict_behavior() {
    let repository = Arc::new(FakeRepository::new(access_model(1, None)));
    let consistency = Arc::new(FakeConsistency::new(9, None));
    let app = app(repository, consistency.clone());
    let (status, headers, body) = get(
        app,
        "/access/can-write?product=XDiary&role=%40BE&target=%40LM%40Chat&consistency=",
        Some(&jwt("XDiary", "@BE")),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["allowed"], true);
    assert!(!headers.contains_key(RECIPIENT_CONSISTENCY_HEADER));
    assert_eq!(consistency.calls.load(Ordering::SeqCst), 0);
}

fn app(repository: Arc<FakeRepository>, consistency: Arc<FakeConsistency>) -> Router {
    let queries = AccessControlQueries::new(repository.clone());
    let recipient = RecipientCanWriteQuery::new(repository, consistency);
    build_verdict_app(queries, recipient, AccessAuth::required(KEY).unwrap())
}

async fn get(
    app: Router,
    uri: &str,
    token: Option<&str>,
) -> (StatusCode, header::HeaderMap, Value) {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, headers, body)
}

fn jwt(product: &str, role: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({
            "iss":"chat", "aud":"chat", "exp":now+600,
            "product":product, "role":role, "kind":"agent",
        }),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn access_model(version: i64, revoked_at: Option<i64>) -> AgentAccessReadModel {
    AgentAccessReadModel {
        id: agent_access_id("XDiary", "@BE"),
        product: "XDiary".into(),
        role: "@BE".into(),
        write_targets: vec![AccessTargetReadModel {
            target: "@LM@Chat".into(),
            granted_at: 1,
            expires_at: i64::MAX,
            revoked_at,
            throttle: None,
        }],
        read_targets: vec![],
        delegations: vec![],
        managers: vec![],
        version,
    }
}

struct FakeRepository {
    row: AgentAccessReadModel,
}

impl FakeRepository {
    fn new(row: AgentAccessReadModel) -> Self {
        Self { row }
    }
}

#[async_trait]
impl AccessQueryRepository for FakeRepository {
    async fn by_subject(
        &self,
        _product: &str,
        _role: &str,
    ) -> Result<Option<AgentAccessReadModel>, RepositoryError> {
        Ok(Some(self.row.clone()))
    }

    async fn list(&self) -> Result<Vec<AgentAccessReadModel>, RepositoryError> {
        Ok(vec![])
    }
}

struct FakeConsistency {
    watermark: i64,
    version: Option<i64>,
    calls: AtomicUsize,
    fail: AtomicBool,
}

impl FakeConsistency {
    fn new(watermark: i64, version: Option<i64>) -> Self {
        Self {
            watermark,
            version,
            calls: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
        }
    }
}

#[async_trait]
impl AgentAccessProjectionConsistency for FakeConsistency {
    async fn subject_watermark(&self, _product: &str, _role: &str) -> Result<i64, RepositoryError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(RepositoryError::Failure("watermark failed".into()));
        }
        Ok(self.watermark)
    }

    async fn projected_version(
        &self,
        _product: &str,
        _role: &str,
    ) -> Result<Option<i64>, RepositoryError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fail.load(Ordering::SeqCst) {
            return Err(RepositoryError::Failure("projection failed".into()));
        }
        Ok(self.version)
    }
}

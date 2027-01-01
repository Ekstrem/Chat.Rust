use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use access_control_api::{build_postgres_app, AccessAuth};
use access_control_domain::{AgentAccessAggregate, AgentAccessAnemicModel, Aggregate};
use access_control_domain_services::access_control_value_object_serializer;
use access_control_internal_contracts::agent_access_id;
use access_control_storage::PostgresAccessControlStore;
use axum::{
    body::Body,
    http::{header, Request, StatusCode},
    Router,
};
use dtf_commandrepo_postgres::DomainEventEntry;
use dtf_seedworks::CommandToAggregate;
use http_body_util::BodyExt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use messages_api::{build_budget_cqrs_host, BudgetCqrsHost, BudgetCqrsOptions, BudgetCqrsSecurity};
use messages_storage::HttpAccessVerdictClient;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use tower::ServiceExt;
use uuid::Uuid;

const KEY: &str = "access-legacy-parity-fixture-key-32-bytes";

struct CrossHost {
    access: Router,
    messages: Router,
    _messages_host: BudgetCqrsHost,
    server: JoinHandle<()>,
}

impl CrossHost {
    async fn new() -> Self {
        Self::from_url(&database_url("access_legacy").await).await
    }

    async fn from_url(url: &str) -> Self {
        let command = PgPool::connect(url).await.unwrap();
        let read = PgPool::connect(url).await.unwrap();
        let access = build_postgres_app(
            command.clone(),
            read.clone(),
            AccessAuth::required(KEY).unwrap(),
        )
        .await
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let server_app = access.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, server_app).await.unwrap();
        });
        // This is a real signed service JWT accepted by AccessControl. Messages
        // uses its production HTTP adapter and never forwards the caller token.
        let machine = jwt("Chat", "@Messages", "service");
        let verdicts = HttpAccessVerdictClient::new(&base, &machine).unwrap();
        let security = BudgetCqrsSecurity::required(KEY, Arc::new(verdicts)).unwrap();
        let messages_host =
            build_budget_cqrs_host(command, read, BudgetCqrsOptions::default(), security)
                .await
                .unwrap();
        let messages = messages_host.router();
        Self {
            access,
            messages,
            _messages_host: messages_host,
            server,
        }
    }
}

impl Drop for CrossHost {
    fn drop(&mut self) {
        self.server.abort();
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn write_read_grants_revoke_throttle_and_same_target_http_contract() {
    let host = CrossHost::new().await;
    let lm = jwt("Chat", "@LM", "agent");
    let be = jwt("Chat", "@BE", "agent");
    let expires = now_ms() + 3_600_000;

    grant(
        &host,
        &lm,
        "write/grant",
        "@BE",
        "@AR@XDiary",
        expires,
        None,
    )
    .await;
    wait_right(&host, &be, "@BE", "@AR@XDiary", true, true).await;
    assert_eq!(send(&host, &be, "@AR@XDiary").await.0, StatusCode::OK);
    revoke(&host, &lm, "write/revoke", "@BE", "@AR@XDiary").await;
    wait_right(&host, &be, "@BE", "@AR@XDiary", true, false).await;
    // The exact same verified JWT must observe revocation on the next request.
    assert_eq!(
        send(&host, &be, "@AR@XDiary").await.0,
        StatusCode::FORBIDDEN
    );

    grant(&host, &lm, "write/grant", "@BE", "XDiary", expires, None).await;
    wait_right(&host, &be, "@BE", "XDiary", true, true).await;
    grant(&host, &lm, "read/grant", "@BE", "XDiary", expires, None).await;
    let rights = wait_right(&host, &be, "@BE", "XDiary", false, true).await;
    assert_eq!(rights["writeTargets"].as_array().unwrap().len(), 1);
    assert_eq!(rights["writeTargets"][0]["target"], "XDiary");
    assert_eq!(rights["readTargets"].as_array().unwrap().len(), 1);
    assert_eq!(rights["readTargets"][0]["target"], "XDiary");
    assert_eq!(recent(&host, &be).await.0, StatusCode::OK);
    let not_lm = post(
        &host.access,
        "/access/write/grant",
        Some(&be),
        grant_body("@AR", "XDiary", expires, None),
    )
    .await;
    assert_eq!(not_lm.0, StatusCode::FORBIDDEN);

    revoke(&host, &lm, "read/revoke", "@BE", "XDiary").await;
    wait_right(&host, &be, "@BE", "XDiary", false, false).await;
    assert_eq!(recent(&host, &be).await.0, StatusCode::FORBIDDEN);

    let throttle = json!({
        "maxPerHour":1,"maxPerWindow":1,"windowMs":1000,"escalationRole":"@LM"
    });
    grant(
        &host,
        &lm,
        "write/grant",
        "@BE",
        "@TE@XDiary",
        expires,
        Some(throttle),
    )
    .await;
    wait_right(&host, &be, "@BE", "@TE@XDiary", true, true).await;
    let verdict = get(
        &host.access,
        "/access/can-write?product=Chat&role=%40BE&target=%40TE%40XDiary&currentHourCount=1",
        Some(&be),
    )
    .await;
    assert_eq!(verdict.0, StatusCode::OK);
    assert_eq!(verdict.1["allowed"], false);
    assert_eq!(verdict.1["escalationRole"], "@LM");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn grant_deadlines_existing_aggregate_and_expiry_reasons_match_legacy() {
    let host = CrossHost::new().await;
    let lm = jwt("Chat", "@LM", "agent");
    let be = jwt("Chat", "@BE", "agent");
    let mut missing = grant_body("@BE", "@AR@XDiary", now_ms(), None);
    missing.as_object_mut().unwrap().remove("expiresAt");
    assert_eq!(
        post(&host.access, "/access/write/grant", Some(&lm), missing)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(
            &host.access,
            "/access/write/grant",
            Some(&lm),
            grant_body("@BE", "@AR@XDiary", now_ms() - 1, None),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let expires = now_ms() + 3_600_000;
    grant(
        &host,
        &lm,
        "write/grant",
        "@BE",
        "@AR@XDiary",
        expires,
        None,
    )
    .await;
    let rights = wait_right(&host, &be, "@BE", "@AR@XDiary", true, true).await;
    let target = rights["writeTargets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|target| target["target"] == "@AR@XDiary")
        .unwrap();
    assert!(target["expiresAt"].as_i64().unwrap() > target["grantedAt"].as_i64().unwrap());

    // The aggregate already exists and has an empty custom manager list. LM of
    // the same product can still issue a second independent grant.
    grant(
        &host,
        &lm,
        "write/grant",
        "@BE",
        "@DO@XDiary",
        expires,
        None,
    )
    .await;
    wait_right(&host, &be, "@BE", "@DO@XDiary", true, true).await;
    let expired = get(
        &host.access,
        &format!(
            "/access/can-write?product=Chat&role=%40BE&target=%40AR%40XDiary&now={}",
            now_ms() + 7_200_000
        ),
        Some(&be),
    )
    .await;
    assert_eq!(expired.0, StatusCode::OK);
    assert_eq!(expired.1["allowed"], false);
    assert!(expired.1["reason"].as_str().unwrap().contains("истек"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn delegation_active_expired_revoked_and_missing_expiry_match_legacy() {
    let host = CrossHost::new().await;
    let lm = jwt("Chat", "@LM", "agent");
    let be = jwt("Chat", "@BE", "agent");
    let ar = jwt("XDiary", "@AR", "agent");
    grant(
        &host,
        &lm,
        "write/grant",
        "@BE",
        "XDiary",
        now_ms() + 3_600_000,
        None,
    )
    .await;
    wait_right(&host, &be, "@BE", "XDiary", true, true).await;
    let expires = now_ms() + 60_000;
    let delegated = post(
        &host.access,
        "/access/delegations",
        Some(&be),
        json!({
            "correlationToken":Uuid::new_v4(),"delegate":"@AR@XDiary","topicKind":1,
            "topicId":"card-1","topicProduct":"XDiary","expiresAt":expires
        }),
    )
    .await;
    assert_eq!(delegated.0, StatusCode::OK, "{}", delegated.2);
    let active = wait_delegation(&host, &ar, expires, 0, true).await;
    assert_eq!(active["allowed"], true);
    let expired = wait_delegation(&host, &ar, expires, expires + 1, false).await;
    assert!(expired["reason"].as_str().unwrap().contains("истекла"));

    assert_eq!(
        post(
            &host.access,
            "/access/delegations/revoke",
            Some(&be),
            json!({
                "correlationToken":Uuid::new_v4(),"delegate":"@AR@XDiary","topicKind":1,
                "topicId":"card-1","topicProduct":"XDiary"
            }),
        )
        .await
        .0,
        StatusCode::OK
    );
    _ = wait_delegation(&host, &ar, expires, 0, false).await;
    assert_eq!(
        post(
            &host.access,
            "/access/delegations",
            Some(&be),
            json!({
                "correlationToken":Uuid::new_v4(),"delegate":"@AR@XDiary","topicKind":1,
                "topicId":"card-2","topicProduct":"XDiary","expiresAt":0
            }),
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn legacy_write_without_expiry_rehydrates_and_allows_read_and_reissue() {
    let url = database_url("access_legacy_seed").await;
    seed_legacy_write_without_expiry(&url).await;
    let host = CrossHost::from_url(&url).await;
    let lm = jwt("Chat", "@LM", "agent");
    let be = jwt("Chat", "@BE", "agent");
    let expires = now_ms() + 3_600_000;

    let granted = post(
        &host.access,
        "/access/read/grant",
        Some(&lm),
        grant_body("@BE", "XDiary", expires, None),
    )
    .await;
    assert_eq!(granted.0, StatusCode::OK, "{}", granted.2);
    wait_right(&host, &be, "@BE", "XDiary", false, true).await;
    assert_eq!(recent(&host, &be).await.0, StatusCode::OK);

    let reissued = post(
        &host.access,
        "/access/write/grant",
        Some(&lm),
        grant_body("@BE", "XDiary", expires, None),
    )
    .await;
    assert_eq!(reissued.0, StatusCode::OK, "{}", reissued.2);
    let rights = wait_right(&host, &be, "@BE", "XDiary", true, true).await;
    assert_eq!(rights["writeTargets"].as_array().unwrap().len(), 1);
    assert_eq!(rights["writeTargets"][0]["target"], "XDiary");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn foreign_product_lm_is_denied_but_owner_manager_and_same_product_lm_succeed() {
    let host = CrossHost::new().await;
    let foreign = jwt("XDiary", "@LM", "agent");
    let own = jwt("Chat", "@LM", "agent");
    let be = jwt("Chat", "@BE", "agent");
    let expires = now_ms() + 3_600_000;
    for operation in ["write/grant", "read/grant"] {
        assert_eq!(
            post(
                &host.access,
                &format!("/access/{operation}"),
                Some(&foreign),
                grant_body("@BE", "XDiary", expires, None),
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        get(
            &host.access,
            "/access/rights?product=Chat&role=%40BE",
            Some(&foreign),
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    grant(&host, &own, "read/grant", "@BE", "XDiary", expires, None).await;
    wait_right(&host, &be, "@BE", "XDiary", false, true).await;
    let owner = jwt("Chat", "@EX", "agent");
    assert_eq!(
        post(
            &host.access,
            "/access/managers",
            Some(&owner),
            json!({
                "correlationToken":Uuid::new_v4(),"subjectProduct":"Chat","subjectRole":"@BE",
                "managers":["@PO"]
            }),
        )
        .await
        .0,
        StatusCode::OK
    );
    wait_manager(&host, &own, "@BE", "@PO").await;
    let po = jwt("Chat", "@PO", "agent");
    assert_eq!(
        post(
            &host.access,
            "/access/write/grant",
            Some(&po),
            grant_body("@BE", "XDiary", expires, None),
        )
        .await
        .0,
        StatusCode::OK
    );
}

async fn seed_legacy_write_without_expiry(url: &str) {
    let pool = PgPool::connect(url).await.unwrap();
    let store = PostgresAccessControlStore::new(pool.clone(), pool.clone());
    store.migrate().await.unwrap();
    let id = agent_access_id("Chat", "@BE");
    let version = now_ms();
    let result = Aggregate::create_instance(AgentAccessAnemicModel::default_empty(id)).grant_write(
        &CommandToAggregate::commit(Uuid::new_v4(), "GrantWriteAccess", "@LM@Chat", version),
        "Chat",
        "@BE",
        "XDiary",
        version + 3_600_000,
        None,
    );
    let event = result.try_event().unwrap();
    let mut entry =
        DomainEventEntry::from_event(&event, &access_control_value_object_serializer()).unwrap();
    let mut changed: Value = serde_json::from_str(&entry.changed_value_objects_json).unwrap();
    let write = changed
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["key"] == "WriteAccess")
        .unwrap();
    for target in write["payload"]["targets"].as_array_mut().unwrap() {
        target.as_object_mut().unwrap().remove("expiresAt");
    }
    entry.changed_value_objects_json = changed.to_string();
    sqlx::query(
        r#"INSERT INTO "Commands"."DomainEvents" (
            "Id","Version","CorrelationToken","BoundedContext","CommandName",
            "SubjectName","ChangedValueObjectsJson","Result","CreatedAt"
        ) VALUES ($1,$2,$3,$4,$5,$6,$7::jsonb,$8,$9)"#,
    )
    .bind(entry.id)
    .bind(entry.version)
    .bind(entry.correlation_token)
    .bind(&entry.bounded_context)
    .bind(&entry.command_name)
    .bind(&entry.subject_name)
    .bind(&entry.changed_value_objects_json)
    .bind(&entry.result)
    .bind(entry.created_at)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        r#"INSERT INTO "ReadModel"."agent_access"
        ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
        VALUES ($1,'Chat','@BE',$2::jsonb,'[]'::jsonb,'[]'::jsonb,'["@EX","@LM"]'::jsonb,$3)"#,
    )
    .bind(id)
    .bind(
        json!([{"target":"XDiary","grantedAt":version,"expiresAt":0,"revokedAt":null,"throttle":null}])
            .to_string(),
    )
    .bind(version)
    .execute(&pool)
    .await
    .unwrap();
}

async fn grant(
    host: &CrossHost,
    token: &str,
    operation: &str,
    role: &str,
    target: &str,
    expires: i64,
    throttle: Option<Value>,
) {
    let response = post(
        &host.access,
        &format!("/access/{operation}"),
        Some(token),
        grant_body(role, target, expires, throttle),
    )
    .await;
    assert_eq!(response.0, StatusCode::OK, "{}", response.2);
}

async fn revoke(host: &CrossHost, token: &str, operation: &str, role: &str, target: &str) {
    let response = post(
        &host.access,
        &format!("/access/{operation}"),
        Some(token),
        grant_body(role, target, 0, None),
    )
    .await;
    assert_eq!(response.0, StatusCode::OK, "{}", response.2);
}

fn grant_body(role: &str, target: &str, expires: i64, throttle: Option<Value>) -> Value {
    json!({
        "correlationToken":Uuid::new_v4(),"subjectProduct":"Chat","subjectRole":role,
        "target":target,"expiresAt":expires,"throttle":throttle
    })
}

async fn wait_right(
    host: &CrossHost,
    token: &str,
    role: &str,
    target: &str,
    write: bool,
    present: bool,
) -> Value {
    let field = if write { "writeTargets" } else { "readTargets" };
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, body, _) = get(
                &host.access,
                &format!(
                    "/access/rights?product=Chat&role={}",
                    role.replace('@', "%40")
                ),
                Some(token),
            )
            .await;
            if status == StatusCode::OK {
                let found = body[field]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["target"] == target);
                if found == present {
                    return body;
                }
            } else {
                assert_eq!(status, StatusCode::NOT_FOUND);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_manager(host: &CrossHost, token: &str, role: &str, manager: &str) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, body, _) = get(
                &host.access,
                &format!(
                    "/access/rights?product=Chat&role={}",
                    role.replace('@', "%40")
                ),
                Some(token),
            )
            .await;
            if status == StatusCode::OK
                && body["managers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item == manager)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn wait_delegation(
    host: &CrossHost,
    token: &str,
    _expires: i64,
    now: i64,
    expected: bool,
) -> Value {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let path = format!("/access/can-write?product=XDiary&role=%40AR&target=%40BE%40Chat&topicKind=1&topicId=card-1&topicProduct=XDiary&now={now}");
            let (status, body, text) = get(&host.access, &path, Some(token)).await;
            assert_eq!(status, StatusCode::OK, "{text}");
            if body["allowed"] == expected {
                return body;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap()
}

async fn send(host: &CrossHost, token: &str, target: &str) -> (StatusCode, Value, String) {
    post(
        &host.messages,
        "/messages/send",
        Some(token),
        json!({
            "correlationToken":Uuid::new_v4(),"product":"Chat","role":"@BE","to":target,
            "text":"grant-check","attachments":[],"replyTo":null,"extendedFields":{}
        }),
    )
    .await
}

async fn recent(host: &CrossHost, token: &str) -> (StatusCode, Value, String) {
    get(
        &host.messages,
        "/messages/recent?product=XDiary",
        Some(token),
    )
    .await
}

async fn database_url(prefix: &str) -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("{prefix}_{}", Uuid::new_v4().simple());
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
    format!("{base}/{database}?{query}")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn jwt(product: &str, role: &str, kind: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    encode(
        &Header::new(Algorithm::HS256),
        &json!({"iss":"chat","aud":"chat","exp":now+3600,"product":product,"role":role,"kind":kind}),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap()
}

fn get_request(uri: &str, token: Option<&str>) -> Request<Body> {
    let mut request = Request::get(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::empty()).unwrap()
}

fn post_request(uri: &str, token: Option<&str>, body: Value) -> Request<Body> {
    let mut request = Request::post(uri).header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    request.body(Body::from(body.to_string())).unwrap()
}

async fn get(app: &Router, uri: &str, token: Option<&str>) -> (StatusCode, Value, String) {
    call(app, get_request(uri, token)).await
}

async fn post(
    app: &Router,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value, String) {
    call(app, post_request(uri, token, body)).await
}

async fn call(app: &Router, request: Request<Body>) -> (StatusCode, Value, String) {
    let response = tokio::time::timeout(Duration::from_secs(15), app.clone().oneshot(request))
        .await
        .expect("HTTP request timed out")
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let body = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or_else(|_| Value::String(text.clone()))
    };
    (status, body, text)
}

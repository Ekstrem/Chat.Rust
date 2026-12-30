use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use http_body_util::BodyExt;
use messages_api::build_postgres_app;
use serde_json::{json, Value};
use sqlx::{types::Json, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture() -> (Router, PgPool) {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("scan_secrets_{}", Uuid::new_v4().simple());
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
    let pool = PgPool::connect(&format!("{base}/{name}?{query}"))
        .await
        .unwrap();
    let app = build_postgres_app(pool.clone(), pool.clone(), true)
        .await
        .unwrap();
    (app, pool)
}

async fn insert(pool: &PgPool, product: &str, text: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(r#"INSERT INTO "ReadModel"."messages"
        ("Id","Product","Role","Timestamp","To","Text","Attachments","ReplyTo","ExtendedFields","ReadReceipts","Version","CreatedAt","UpdatedAt")
        VALUES ($1,$2,'@BE',1000,$3,$4,$5,NULL,$6,$7,1000,'','')"#)
        .bind(id).bind(product)
        .bind(Json(json!([{"product":"Chat","role":"@DO"}])))
        .bind(text)
        .bind(Json(json!([])))
        .bind(Json(json!({})))
        .bind(Json(json!([])))
        .execute(pool).await.unwrap();
    id
}

async fn scan(app: &Router, product: &str, limit: Option<i32>) -> Value {
    let path = limit.map_or_else(
        || format!("/messages/scan-secrets?product={product}"),
        |limit| format!("/messages/scan-secrets?product={product}&limit={limit}"),
    );
    let response = app
        .clone()
        .oneshot(Request::get(&path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
}
fn findings<'a>(report: &'a Value, pattern: &str) -> Vec<&'a Value> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["patternId"] == pattern)
        .collect()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn report_counts_severity_and_individual_masking_match_dotnet() {
    let (app, pool) = fixture().await;
    let id = insert(
        &pool,
        "Chat-basic",
        "мой токен ghp_abc123def456ghi789jkl012mno345pqr678stu",
    )
    .await;
    let report = scan(&app, "Chat-basic", None).await;
    assert_eq!(report["scannedCount"], 1);
    assert_eq!(report["incomplete"], false);
    assert!(report["scannedAt"].as_i64().unwrap() > 0);
    assert_eq!(report["range"]["product"], "Chat-basic");
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    let finding = findings(&report, "format.ghp")[0];
    assert_eq!(finding["messageId"], json!(id.to_string()));
    assert_eq!(finding["severity"], "high");
    assert!(finding["excerpt"].as_str().unwrap().contains("••••"));
    assert!(!finding["excerpt"].as_str().unwrap().contains("ghp_abc123"));

    insert(
        &pool,
        "Chat-keyword",
        "используй password=mySecret123 для входа",
    )
    .await;
    let report = scan(&app, "Chat-keyword", None).await;
    let keyword = findings(&report, "keyword.secret");
    assert_eq!(keyword.len(), 1);
    assert_eq!(keyword[0]["severity"], "medium");
    assert!(!keyword[0]["excerpt"]
        .as_str()
        .unwrap()
        .contains("mySecret123"));

    insert(&pool, "Chat-clean", "обычное сообщение без секретов").await;
    let report = scan(&app, "Chat-clean", None).await;
    assert!(report["findings"].as_array().unwrap().is_empty());
    assert_eq!(report["scannedCount"], 1);

    for index in 0..5 {
        insert(&pool, "Chat-limit", &format!("msg-{index}")).await;
    }
    let report = scan(&app, "Chat-limit", Some(3)).await;
    assert_eq!(report["incomplete"], true);
    assert_eq!(report["scannedCount"], 3);

    insert(
        &pool,
        "Chat-spaces",
        "password=correct horse battery staple",
    )
    .await;
    let report = scan(&app, "Chat-spaces", None).await;
    assert_eq!(findings(&report, "keyword.secret").len(), 1);
    let excerpt = findings(&report, "keyword.secret")[0]["excerpt"]
        .as_str()
        .unwrap();
    for word in ["correct", "horse", "battery", "staple"] {
        assert!(!excerpt.contains(word));
    }
    assert!(excerpt.contains("••••"));

    insert(&pool, "Chat-quoted", "api_key=\"AbC123 XyZ789 QqR456\"").await;
    let report = scan(&app, "Chat-quoted", None).await;
    assert_eq!(findings(&report, "keyword.secret").len(), 1);
    let excerpt = findings(&report, "keyword.secret")[0]["excerpt"]
        .as_str()
        .unwrap();
    for word in ["AbC123", "XyZ789", "QqR456"] {
        assert!(!excerpt.contains(word));
    }
    assert!(excerpt.contains("••••"));

    insert(&pool, "Chat-colon", "password: mySecret123").await;
    assert_eq!(
        findings(&scan(&app, "Chat-colon", None).await, "keyword.secret").len(),
        1
    );
    insert(&pool, "Chat-json", "{\"password\":\"mySecret123\"}").await;
    assert_eq!(
        findings(&scan(&app, "Chat-json", None).await, "keyword.secret").len(),
        1
    );
    insert(
        &pool,
        "Chat-jwt",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc",
    )
    .await;
    assert_eq!(
        findings(&scan(&app, "Chat-jwt", None).await, "format.jwt").len(),
        1
    );

    insert(
        &pool,
        "Chat-context",
        "password=Short1 then the deploy finished at 5pm",
    )
    .await;
    let report = scan(&app, "Chat-context", None).await;
    assert_eq!(findings(&report, "keyword.secret").len(), 1);
    let excerpt = findings(&report, "keyword.secret")[0]["excerpt"]
        .as_str()
        .unwrap();
    assert!(!excerpt.contains("Short1"));
    assert!(excerpt.contains("deploy"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn cross_pattern_masks_and_pem_body_match_dotnet() {
    let (app, pool) = fixture().await;
    insert(&pool, "Chat-two", "password=First1 and token=Second2").await;
    let report = scan(&app, "Chat-two", None).await;
    let found = findings(&report, "keyword.secret");
    assert_eq!(found.len(), 2);
    assert!(found
        .iter()
        .any(|finding| finding["excerpt"].as_str().unwrap().contains("password")));
    assert!(found
        .iter()
        .any(|finding| finding["excerpt"].as_str().unwrap().contains("token")));
    for finding in found {
        assert!(!finding["excerpt"].as_str().unwrap().contains("First1"));
        assert!(!finding["excerpt"].as_str().unwrap().contains("Second2"));
    }

    insert(&pool, "Chat-three", "password=A1;user=b;token=C3").await;
    let report = scan(&app, "Chat-three", None).await;
    let found = findings(&report, "keyword.secret");
    assert_eq!(found.len(), 2);
    for finding in found {
        assert!(!finding["excerpt"].as_str().unwrap().contains("A1"));
        assert!(!finding["excerpt"].as_str().unwrap().contains("C3"));
    }

    insert(
        &pool,
        "Chat-cross",
        "password=KwSecret1 and ghp_abc123def456ghi789jkl012mno345pqr678stu",
    )
    .await;
    let report = scan(&app, "Chat-cross", None).await;
    for finding in report["findings"].as_array().unwrap() {
        assert!(!finding["excerpt"].as_str().unwrap().contains("KwSecret1"));
        assert!(!finding["excerpt"].as_str().unwrap().contains("ghp_abc123"));
    }

    insert(
        &pool,
        "Chat-bearer",
        "Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc password=PwSecret3",
    )
    .await;
    let report = scan(&app, "Chat-bearer", None).await;
    for finding in report["findings"].as_array().unwrap() {
        assert!(!finding["excerpt"].as_str().unwrap().contains("PwSecret3"));
    }

    insert(&pool, "Chat-pem", "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAABFwAAAAdzc2gtcn\n-----END OPENSSH PRIVATE KEY-----").await;
    let report = scan(&app, "Chat-pem", None).await;
    let found = findings(&report, "format.ssh_key");
    assert_eq!(found.len(), 1);
    assert!(!found[0]["excerpt"]
        .as_str()
        .unwrap()
        .contains("b3BlbnNzaC1rZXktdjE"));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn base64_blocks_boundaries_and_hex_exclusion_match_dotnet() {
    let (app, pool) = fixture().await;
    insert(&pool, "Chat-base64", "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAABFwAAAAdzc2gtcnNhAAAADwAAAAZ3NzaC1yc2E=").await;
    assert_eq!(
        findings(&scan(&app, "Chat-base64", None).await, "format.base64").len(),
        1
    );
    insert(
        &pool,
        "Chat-sha",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    )
    .await;
    assert!(findings(&scan(&app, "Chat-sha", None).await, "format.base64").is_empty());
    let variants = [
        "Q+".repeat(32),
        "a/".repeat(32),
        format!("xyz{}==", "D".repeat(61)),
        format!("{}+/", "A".repeat(62)),
    ];
    for (index, text) in variants.iter().enumerate() {
        let product = format!("Chat-v{index}");
        insert(&pool, &product, text).await;
        let report = scan(&app, &product, None).await;
        let found = findings(&report, "format.base64");
        assert_eq!(found.len(), 1);
        assert!(!found[0]["excerpt"].as_str().unwrap().contains(text));
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn letter_prefix_before_password_is_not_a_keyword_finding() {
    let (app, pool) = fixture().await;
    insert(
        &pool,
        "Chat-prefix",
        &format!("{}password=mySecret123", "X".repeat(60)),
    )
    .await;
    let report = scan(&app, "Chat-prefix", None).await;
    assert!(findings(&report, "keyword.secret").is_empty());
}

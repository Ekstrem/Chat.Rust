use access_control_api::{build_app, build_services, AccessAuth};
use access_control_domain::{
    AgentAccessAggregate, AgentAccessAnemicModel, AgentAccessPolicy, Aggregate, Throttle,
};
use access_control_internal_contracts::agent_access_id;
use access_control_storage::{
    legacy_grants::{preserve, Mode, INVENTORY},
    PostgresAccessControlStore,
};
use axum::{body::Body, http::Request, Router};
use dtf_seedworks::{AnemicModelRepository, CommandToAggregate, RebuildService};
use http_body_util::BodyExt;
use jsonwebtoken::{encode, EncodingKey, Header};
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const GRANTED: i64 = 1_796_700_000_000;
const END: i64 = 1_801_429_200_000;
const KEY: &str = "test-access-rehearsal-service-only-key";

async fn database(template: Option<&str>) -> (String, PgPool) {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let name = format!("access_expiry_{}", Uuid::new_v4().simple());
    let from = template.map_or_else(String::new, |db| format!(" TEMPLATE \"{db}\""));
    sqlx::query(&format!("CREATE DATABASE \"{name}\"{from}"))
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
    (name, pool)
}

fn store(pool: &PgPool) -> PostgresAccessControlStore {
    PostgresAccessControlStore::new(pool.clone(), pool.clone())
}

// Synthetic pre-0002 snapshot. Neither product membership nor the LM exception
// can authorize these cross-product verdicts. The last event changes no grant.
async fn seed(pool: &PgPool, count: usize) -> String {
    store(pool).migrate().await.unwrap();
    for i in 0..5 {
        let role = format!("@S{i}");
        let id = agent_access_id("Source", &role);
        let mut write = json!([
            {"target":"@W@Remote","grantedAt":GRANTED,"revokedAt":null,
             "throttle":{"maxPerHour":7,"maxPerWindow":2,"windowMs":5000,"escalationRole":"@LM"}},
            {"target":"@Gone@Remote","grantedAt":GRANTED,"revokedAt":GRANTED+10},
            {"target":"@Own@Remote","grantedAt":GRANTED,"expiresAt":1_796_774_399_000_i64},
            {"target":"@Zero@Remote","grantedAt":GRANTED,"expiresAt":0},
            {"target":"@Other@Remote","grantedAt":GRANTED,"expiresAt":9_000_000_000_000_i64}
        ]);
        let mut read = json!([
            {"target":"@Gone@Remote","grantedAt":GRANTED,"revokedAt":GRANTED+10,"expiresAt":END},
            {"target":"@Own@Remote","grantedAt":GRANTED,"expiresAt":GRANTED+1}
        ]);
        if i + 5 < count {
            read.as_array_mut()
                .unwrap()
                .push(json!({"target":"@R@Remote","grantedAt":GRANTED}));
        }
        let changes = json!([
            {"key":"Root","type":"AgentAccessRoot","payload":{"product":"Source","role":role}},
            {"key":"WriteAccess","type":"WriteAccess","payload":{"targets":write}},
            {"key":"ReadAccess","type":"ReadAccess","payload":{"targets":read}}
        ]);
        let managers = json!([{"key":"Managers","type":"AccessManagerList","payload":{"items":[
            {"managerRole":"@EX","since":GRANTED},{"managerRole":"@LM","since":GRANTED}]}}]);
        for (version, command, values) in [
            (GRANTED + 10, "GrantWriteAccess", changes),
            (GRANTED + 20, "SetManagers", managers),
        ] {
            sqlx::query(
                r#"INSERT INTO "Commands"."DomainEvents"
                ("Id","Version","CorrelationToken","BoundedContext","CommandName","SubjectName",
                "ChangedValueObjectsJson","Result","CreatedAt")
                VALUES ($1,$2,$3,'IAccessControl',$4,'@EX@Source',$5,'Success',now())"#,
            )
            .bind(id)
            .bind(version)
            .bind(Uuid::new_v4())
            .bind(command)
            .bind(values)
            .execute(pool)
            .await
            .unwrap();
        }
        if i == 0 {
            write[0] = json!({"Target":"@W@Remote","GrantedAt":GRANTED,"RevokedAt":null,
                "Throttle":{"MaxPerHour":7,"MaxPerWindow":2,"WindowMs":5000,"EscalationRole":"@LM"}});
        }
        sqlx::query(
            r#"INSERT INTO "ReadModel"."agent_access"
            ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
            VALUES ($1,'Source',$2,$3,$4,'[]','["@EX","@LM"]',$5)"#,
        )
        .bind(id)
        .bind(role)
        .bind(write)
        .bind(read)
        .bind(GRANTED + 20)
        .execute(pool)
        .await
        .unwrap();
    }
    sqlx::query_as::<_, (i64, String)>(INVENTORY)
        .fetch_one(pool)
        .await
        .unwrap()
        .1
}

async fn snapshot(pool: &PgPool) -> Value {
    sqlx::query_scalar(
        r#"SELECT jsonb_build_array(
        (SELECT jsonb_agg(a ORDER BY "Id") FROM "ReadModel"."agent_access" a),
        (SELECT jsonb_agg(e ORDER BY "Id","Version") FROM "Commands"."DomainEvents" e),
        (SELECT jsonb_agg(d ORDER BY "Id") FROM "ReadModel"."delegation_audit" d))"#,
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

// Imported .NET projections with their own deadlines, not the no-expiry fixture.
// In the partial history only the last subject has an event in this database.
async fn seed_pascal(pool: &PgPool, complete: bool) {
    let store = store(pool);
    store.migrate().await.unwrap();
    let command = |name: &str, version| {
        CommandToAggregate::commit(Uuid::new_v4(), name, "@LM@Source", version)
    };
    for i in 0..5 {
        let role = format!("@S{i}");
        let id = agent_access_id("Source", &role);
        let expiry = 4_000_000_000_000_i64 + i;
        let mut stream = vec![
            Aggregate::create_instance(AgentAccessAnemicModel::default_empty(id)).grant_write(
                &command("GrantWriteAccess", GRANTED),
                "Source",
                &role,
                "@W@Remote",
                expiry,
                Some(Throttle::create_instance(7, 2, 5000, "@LM")),
            ),
        ];
        let read_expiry = if i == 3 { GRANTED + 100 } else { expiry + 10 };
        if i < 4 {
            let subject =
                Aggregate::create_instance(stream[0].business_operation_data().model().clone());
            stream.push(subject.grant_read(
                &command("GrantReadAccess", GRANTED + 1),
                "Source",
                &role,
                "@R@Remote",
                read_expiry,
                None,
            ));
            let subject =
                Aggregate::create_instance(stream[1].business_operation_data().model().clone());
            if i == 1 {
                stream.push(subject.revoke_write(
                    &command("RevokeWriteAccess", GRANTED + 2),
                    "Source",
                    &role,
                    "@W@Remote",
                ));
            } else if i == 2 {
                stream.push(subject.revoke_read(
                    &command("RevokeReadAccess", GRANTED + 2),
                    "Source",
                    &role,
                    "@R@Remote",
                ));
            }
        }
        if complete || i == 4 {
            for operation in &stream {
                store
                    .event_store()
                    .save(&operation.try_event().unwrap())
                    .await
                    .unwrap();
            }
        }
        let write = json!([{
            "Target":"@W@Remote", "GrantedAt":GRANTED, "ExpiresAt":expiry,
            "RevokedAt":(i == 1).then_some(GRANTED + 2),
            "Throttle":{"MaxPerHour":7,"MaxPerWindow":2,"WindowMs":5000,"EscalationRole":"@LM"}
        }]);
        let read = if i < 4 {
            json!([{"Target":"@R@Remote", "GrantedAt":GRANTED + 1, "ExpiresAt":read_expiry,
                    "RevokedAt":(i == 2).then_some(GRANTED + 2), "Throttle":null}])
        } else {
            json!([])
        };
        sqlx::query(
            r#"INSERT INTO "ReadModel"."agent_access"
            ("Id","Product","Role","WriteTargets","ReadTargets","Delegations","Managers","Version")
            VALUES ($1,'Source',$2,$3,$4,'[]','["@EX","@LM"]',$5)"#,
        )
        .bind(id)
        .bind(role)
        .bind(write)
        .bind(read)
        .bind(
            stream
                .last()
                .unwrap()
                .business_operation_data()
                .model()
                .version,
        )
        .execute(pool)
        .await
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn partial_pascal_history_stops_start_and_rebuild_before_cleanup() {
    let (_, pool) = database(None).await;
    seed_pascal(&pool, false).await;
    let before = snapshot(&pool).await;
    assert_eq!(before[1].as_array().unwrap().len(), 1);
    let rows = store(&pool).read_store().list().await.unwrap();
    assert_eq!(rows.len(), 5);
    let targets: Vec<_> = rows
        .iter()
        .flat_map(|r| r.write_targets.iter().chain(&r.read_targets))
        .collect();
    assert_eq!(targets.len(), 9);
    assert!(targets.iter().all(|t| t.expires_at > t.granted_at));
    assert_eq!(targets.iter().filter(|t| t.revoked_at.is_some()).count(), 2);

    // A sequence records even an attempted write rolled back by the caller.
    sqlx::raw_sql(
        r#"
        CREATE SEQUENCE write_calls;
        CREATE FUNCTION mark_write() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN PERFORM nextval('write_calls'); RETURN NULL; END; $$;
        CREATE TRIGGER access_write BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE
            ON "ReadModel"."agent_access" FOR EACH STATEMENT EXECUTE FUNCTION mark_write();
        CREATE TRIGGER audit_write BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE
            ON "ReadModel"."delegation_audit" FOR EACH STATEMENT EXECUTE FUNCTION mark_write();
        CREATE TRIGGER history_write BEFORE INSERT OR UPDATE OR DELETE OR TRUNCATE
            ON "Commands"."DomainEvents" FOR EACH STATEMENT EXECUTE FUNCTION mark_write();
    "#,
    )
    .execute(&pool)
    .await
    .unwrap();
    assert!(build_services(pool.clone(), pool.clone()).await.is_err());
    assert_eq!(snapshot(&pool).await, before);
    assert!(store(&pool).rebuild().await.is_err());
    assert_eq!(snapshot(&pool).await, before);
    assert!(store(&pool).rebuild_service().rebuild_all().await.is_err());
    assert_eq!(snapshot(&pool).await, before);
    let attempted: bool = sqlx::query_scalar("SELECT is_called FROM write_calls")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(
        !attempted,
        "write attempted before proving complete history"
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn same_version_drift_and_duplicate_json_keys_are_not_rebuild_authority() {
    let (_, pool) = database(None).await;
    seed_pascal(&pool, true).await;
    let original: Value = sqlx::query_scalar(
        r#"SELECT "WriteTargets" FROM "ReadModel"."agent_access" WHERE "Role"='@S0'"#,
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut drift = original.clone();
    drift[0]["ExpiresAt"] = json!(GRANTED + 1);
    let mut duplicate = original.clone();
    duplicate[0]["expiresAt"] = original[0]["ExpiresAt"].clone();
    let mut limits = original;
    limits[0]["Throttle"]["maxPerHour"] = json!(7);
    for changed in [drift, duplicate, limits] {
        sqlx::query(
            r#"UPDATE "ReadModel"."agent_access" SET "WriteTargets"=$1 WHERE "Role"='@S0'"#,
        )
        .bind(changed)
        .execute(&pool)
        .await
        .unwrap();
        let before = snapshot(&pool).await;
        assert!(build_services(pool.clone(), pool.clone()).await.is_err());
        assert!(store(&pool).rebuild().await.is_err());
        assert_eq!(snapshot(&pool).await, before);
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn complete_pascal_history_keeps_limits_expiry_and_revocations() {
    let (_, pool) = database(None).await;
    seed_pascal(&pool, true).await;
    let before = snapshot(&pool).await;
    let store = store(&pool);
    let rows = store.read_store().list().await.unwrap();
    for rebuilt in [false, true] {
        if rebuilt {
            assert_eq!(store.rebuild().await.unwrap(), 11);
            assert_eq!(store.read_store().list().await.unwrap(), rows);
        }
        let services = build_services(pool.clone(), pool.clone()).await.unwrap();
        let app = build_app(services, AccessAuth::required(KEY).unwrap()).unwrap();
        assert!(
            verdict(
                &app,
                "@S0",
                "write",
                "W",
                "&currentHourCount=6&currentWindowCount=1"
            )
            .await
        );
        assert!(!verdict(&app, "@S0", "write", "W", "&currentHourCount=7").await);
        assert!(!verdict(&app, "@S0", "write", "W", "&currentWindowCount=2").await);
        assert!(!verdict(&app, "@S0", "write", "W", "&now=4000000000000").await);
        assert!(verdict(&app, "@S0", "read", "R", "").await);
        assert!(!verdict(&app, "@S1", "write", "W", "").await);
        assert!(!verdict(&app, "@S2", "read", "R", "").await);
        assert!(!verdict(&app, "@S3", "read", "R", "").await);
        assert_eq!(snapshot(&pool).await, before);
    }
}

async fn verdict(app: &Router, role: &str, action: &str, target: &str, extra: &str) -> bool {
    let token = encode(
        &Header::default(),
        &json!({"iss":"chat","aud":"chat","kind":"service",
        "product":"Source","role":"@Caller","exp":chrono::Utc::now().timestamp()+300}),
        &EncodingKey::from_secret(KEY.as_bytes()),
    )
    .unwrap();
    let response =
        app.clone()
            .oneshot(
                Request::get(format!(
        "/access/can-{action}?product=Source&role={role}&target=@{target}@Remote{extra}"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(response.status(), 200);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice::<Value>(&bytes).unwrap()["allowed"]
        .as_bool()
        .unwrap()
}

async fn assert_start(pool: &PgPool, phase: &str) {
    let services = build_services(pool.clone(), pool.clone()).await.unwrap();
    let app = build_app(services, AccessAuth::required(KEY).unwrap()).unwrap();
    let active = chrono::Utc::now().timestamp_millis() < END;
    let mut before_boundary = 0;
    for i in 0..5 {
        let role = format!("@S{i}");
        let id = agent_access_id("Source", &role);
        let model = store(pool)
            .repository()
            .get_by_id(id)
            .await
            .unwrap()
            .pop()
            .unwrap();
        let grants = AgentAccessPolicy::active_write_targets(&model, END - 1);
        assert_eq!(grants.len(), 2);
        assert_eq!(grants[0].target, "@W@Remote");
        assert_eq!(grants[0].expires_at, END);
        assert_eq!(grants[1].target, "@Other@Remote");
        assert_eq!(
            AgentAccessPolicy::active_write_targets(&model, END).len(),
            1
        );
        let reads = AgentAccessPolicy::active_read_targets(&model, END - 1);
        assert_eq!(reads.len(), usize::from(i < 4));
        assert!(AgentAccessPolicy::active_read_targets(&model, END).is_empty());
        before_boundary += 1 + reads.len();
        assert_eq!(verdict(&app, &role, "write", "W", "").await, active);
        assert_eq!(verdict(&app, &role, "read", "R", "").await, active && i < 4);
        assert!(!verdict(&app, &role, "read", "W", "").await);
        assert!(!verdict(&app, &role, "write", "R", "").await);
        assert!(!verdict(&app, &role, "write", "Zero", "").await);
        assert!(verdict(&app, &role, "write", "Other", "").await);
        assert!(!verdict(&app, &role, "write", "W", "&currentWindowCount=2").await);
        for action in ["read", "write"] {
            for denied in ["Gone", "Own", "Unknown"] {
                assert!(!verdict(&app, &role, action, denied, "").await);
            }
            let target = if action == "read" { "R" } else { "W" };
            assert!(!verdict(&app, &role, action, target, &format!("&now={END}")).await);
        }
    }
    assert_eq!(before_boundary, 9);
    println!("{phase}: before cutoff=9/9 (5 write, 4 read); active now={active}; exact cutoff=0; unrelated, revoked, own expiry, throttle OK");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn preserve_exact_grants_restart_rebuild_revoke_and_restore() {
    let (backup, original) = database(None).await;
    let digest = seed(&original, 9).await;
    let before = snapshot(&original).await;
    original.close().await;
    let (_, pool) = database(Some(&backup)).await;
    assert!(build_services(pool.clone(), pool.clone()).await.is_err());
    assert!(preserve(&pool, &"0".repeat(64), Mode::Apply).await.is_err());
    assert_eq!(preserve(&pool, &digest, Mode::Check).await.unwrap(), (5, 4));
    assert_eq!(snapshot(&pool).await, before);
    println!("unapproved startup blocked; check rolled back; complete snapshot unchanged");
    assert_eq!(preserve(&pool, &digest, Mode::Apply).await.unwrap(), (5, 4));
    let after = snapshot(&pool).await;
    assert_eq!(after[1].as_array().unwrap().len(), 15);
    for entry in before[1].as_array().unwrap() {
        assert!(after[1].as_array().unwrap().contains(entry));
    }
    for (old, new) in before[0]
        .as_array()
        .unwrap()
        .iter()
        .zip(after[0].as_array().unwrap())
    {
        let mut expected = old.clone();
        expected["Version"] = new["Version"].clone();
        if old["Role"] == "@S0" {
            expected["WriteTargets"][0] = json!({"target":"@W@Remote","grantedAt":GRANTED,"revokedAt":null,
                "throttle":{"maxPerHour":7,"maxPerWindow":2,"windowMs":5000,"escalationRole":"@LM"}});
        }
        expected["WriteTargets"][0]["expiresAt"] = json!(END);
        if old["Role"] != "@S4" {
            expected["ReadTargets"][2]["expiresAt"] = json!(END);
        }
        assert_eq!(&expected, new);
    }
    assert_start(&pool, "first startup").await;
    assert_start(&pool, "restart").await;
    assert!(preserve(&pool, &digest, Mode::Apply).await.is_err());
    assert_eq!(snapshot(&pool).await, after);
    let store = store(&pool);
    let incremental = store.read_store().list().await.unwrap();
    assert_eq!(store.rebuild().await.unwrap(), 15);
    assert_eq!(store.read_store().list().await.unwrap(), incremental);
    assert_start(&pool, "clean rebuild").await;

    let id = agent_access_id("Source", "@S0");
    let model = store
        .repository()
        .get_by_id(id)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let revoke = Aggregate::create_instance(model)
        .revoke_write(
            &CommandToAggregate::commit(Uuid::new_v4(), "RevokeWriteAccess", "@EX@Source", 0),
            "Source",
            "@S0",
            "@W@Remote",
        )
        .try_event()
        .unwrap();
    store.event_store().save(&revoke).await.unwrap();
    // Simulate process loss after durable append but before async projection.
    assert!(build_services(pool.clone(), pool.clone()).await.is_err());
    assert_eq!(store.rebuild().await.unwrap(), 16);
    store.migrate().await.unwrap();
    assert!(preserve(&pool, &digest, Mode::Apply).await.is_err());
    let row = store.read_store().agent_access(id).await.unwrap().unwrap();
    assert!(row.write_targets[0].revoked_at.is_some());
    assert_eq!(row.read_targets[2].expires_at, END);
    let (_, restored) = database(Some(&backup)).await;
    assert_eq!(snapshot(&restored).await, before);
    assert_eq!(
        preserve(&restored, &digest, Mode::Check).await.unwrap(),
        (5, 4)
    );
    println!("subsequent revoke survived; pre-cutover backup restored to separate DB, events and projections identical");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn drift_wrong_counts_and_explicit_zero_in_history_abort_atomically() {
    for count in [8, 10] {
        let (_, pool) = database(None).await;
        let digest = seed(&pool, count).await;
        let before = snapshot(&pool).await;
        let error = preserve(&pool, &digest, Mode::Apply).await.unwrap_err();
        assert!(error.to_string().contains("exactly nine"), "{error}");
        assert_eq!(snapshot(&pool).await, before);
    }
    let (_, pool) = database(None).await;
    let digest = seed(&pool, 9).await;
    sqlx::query(r#"UPDATE "Commands"."DomainEvents" SET "ChangedValueObjectsJson" =
        jsonb_set("ChangedValueObjectsJson",'{1,payload,targets,0,expiresAt}','0')
        WHERE "CommandName"='GrantWriteAccess' AND "Id"=(SELECT "Id" FROM "ReadModel"."agent_access" ORDER BY "Id" DESC LIMIT 1)"#)
        .execute(&pool).await.unwrap();
    let before = snapshot(&pool).await;
    let error = preserve(&pool, &digest, Mode::Apply).await.unwrap_err();
    assert!(error.to_string().contains("original grant"), "{error}");
    assert_eq!(snapshot(&pool).await, before);
    sqlx::query(
        r#"UPDATE "ReadModel"."agent_access" SET "WriteTargets"=
        jsonb_set("WriteTargets",'{0,target}','"@OtherRole@Remote"') WHERE "Role"='@S1'"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    let error = preserve(&pool, &digest, Mode::Apply).await.unwrap_err();
    assert!(error.to_string().contains("snapshot"));
    println!("8/10 candidates, changed target at constant count, explicit zero in final stream: all rejected");
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn historical_revocation_own_expiry_and_old_backfill_are_not_authority() {
    let (_, pool) = database(None).await;
    let digest = seed(&pool, 9).await;
    let id = agent_access_id("Source", "@S1");
    for (field, value) in [("revokedAt", GRANTED + 1), ("expiresAt", GRANTED + 1)] {
        // The latest VO still matches the MV; an older copy of the same grant
        // proves it is not eligible. The read-store fingerprint alone cannot.
        sqlx::query(r#"INSERT INTO "Commands"."DomainEvents"
            SELECT "Id",$2,$3,"BoundedContext","CommandName","SubjectName",
            jsonb_set("ChangedValueObjectsJson",ARRAY['1','payload','targets','0',$4],to_jsonb($5::bigint)),
            "Result","CreatedAt" FROM "Commands"."DomainEvents"
            WHERE "Id"=$1 AND "CommandName"='GrantWriteAccess'"#)
            .bind(id).bind(GRANTED+1).bind(Uuid::new_v4()).bind(field).bind(value)
            .execute(&pool).await.unwrap();
        let before = snapshot(&pool).await;
        let err = preserve(&pool, &digest, Mode::Apply).await.unwrap_err();
        assert!(err.to_string().contains("original grant"), "{err}");
        assert_eq!(snapshot(&pool).await, before);
        sqlx::query(r#"DELETE FROM "Commands"."DomainEvents" WHERE "Id"=$1 AND "Version"=$2"#)
            .bind(id)
            .bind(GRANTED + 1)
            .execute(&pool)
            .await
            .unwrap();
    }
    for column in ["WriteTargets", "ReadTargets"] {
        sqlx::query(&format!(
            r#"UPDATE "ReadModel"."agent_access" SET "{column}"=(
            SELECT jsonb_agg(CASE WHEN item ? 'expiresAt' THEN item
            ELSE item || '{{"expiresAt":1796774399000}}'::jsonb END)
            FROM jsonb_array_elements("{column}") item)"#
        ))
        .execute(&pool)
        .await
        .unwrap();
    }
    let backfilled = snapshot(&pool).await;
    assert!(build_services(pool.clone(), pool.clone()).await.is_err());
    assert!(preserve(&pool, &digest, Mode::Apply).await.is_err());
    assert_eq!(snapshot(&pool).await, backfilled);
    println!("historical revoke, own expiry and superseded MV-only backfill all rejected");
}

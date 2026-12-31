use super::*;
use History::*;

const OWNER: &str = "@StartupOwner";
const A: &str = "private-session-a";
const B: &str = "private-session-b";
const DROP_PROJECTION: &str = r#"DELETE FROM "ReadModel"."agents" WHERE "Role" = $1"#;

#[derive(Clone, Copy)]
enum History {
    Initial,
    Rebound,
    Released,
    AnonymousRelease,
}

type Snapshot = (Value, (i64, bool));

async fn snapshot(pool: &PgPool) -> Snapshot {
    // Even an aborted attempt to append a notification can consume an identity.
    let sequence = sqlx::query_as(
        r#"SELECT last_value, is_called FROM "ReadModel"."registry_events_Sequence_seq""#,
    )
    .fetch_one(pool)
    .await
    .unwrap();
    (committed_rows(pool).await, sequence)
}

async fn history(end: History) -> (PgPool, Snapshot) {
    let (_, pool, app) = fixture().await;
    let service = jwt("@service", "service");
    let actor = jwt(OWNER, "agent");
    let steps: &[Option<&str>] = match end {
        Initial => &[Some(A)],
        Rebound => &[Some(A), Some(B)],
        Released | AnonymousRelease => &[Some(A), Some(B), None],
    };
    for &session in steps {
        let token = Uuid::new_v4();
        let (path, body) = match session {
            Some(id) => ("/agents/register", register_body(token, OWNER, id)),
            None => (
                "/agents/deregister",
                json!({"correlationToken":token,"product":"Chat","role":OWNER}),
            ),
        };
        let anonymous = session.is_none() && matches!(end, AnonymousRelease);
        let auth = (!anonymous).then_some(actor.as_str());
        assert_eq!(post(&app, path, auth, body).await.0, StatusCode::OK);
        wait_session(&app, &service, OWNER, session).await;
    }
    drop(app);
    let saved = snapshot(&pool).await;
    let rows = &saved.0;
    assert_eq!(rows[0].as_array().unwrap().len(), steps.len());
    assert_eq!(rows[1].as_array().unwrap().len(), steps.len());
    for (i, session) in steps.iter().enumerate() {
        let payload = &rows[1][i]["Payload"];
        assert_eq!(payload["CorrelationId"], rows[0][i]["CorrelationToken"]);
        assert_eq!(payload["SessionId"], json!(session));
    }
    assert_eq!(rows[3][0]["Role"], OWNER);
    if let Some(session) = steps.last().unwrap() {
        assert_eq!(rows[3][0]["State"], "Bound");
        assert_eq!(rows[3][0]["SessionId"], *session);
        assert_eq!(rows[2][0]["Role"], OWNER);
        assert_eq!(rows[2][0]["SessionId"], *session);
    } else {
        let subject = match end {
            AnonymousRelease => "",
            _ => OWNER,
        };
        assert_eq!(rows[0][2]["SubjectName"], subject);
        assert_eq!(rows[1][2]["Payload"]["Role"], subject);
        assert_eq!(rows[3][0]["State"], "Unbound");
        assert!(rows[3][0]["SessionId"].is_null() && rows[2].is_null());
    }
    (pool, saved)
}

async fn change_owner_row(pool: &PgPool, sql: &str) {
    let result = sqlx::query(sql).bind(OWNER).execute(pool).await.unwrap();
    assert_eq!(result.rows_affected(), 1);
}

async fn refused_twice(pool: &PgPool, original: &Value, code: &str) {
    let before = snapshot(pool).await;
    for _ in 0..2 {
        let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
        let error = store.prepare_for_serving().await.unwrap_err();
        assert!(matches!(error, dtf_seedworks::RepositoryError::Failure(_)));
        let message = error.to_string();
        assert!(message.contains(code), "expected startup code {code}");
        for secret in ["Chat", OWNER, "@OtherOwner", A, B] {
            assert!(!message.contains(secret));
        }
        for (i, event) in original[0].as_array().unwrap().iter().enumerate() {
            for id in [
                &event["Id"],
                &event["CorrelationToken"],
                &original[1][i]["Id"],
            ] {
                assert!(!message.contains(id.as_str().unwrap()));
            }
        }
        assert_eq!(snapshot(pool).await, before);
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn registry_gaps_are_distinguished_even_after_release() {
    for (end, index, code) in [
        (Initial, 0_usize, "registry_missing_initial"),
        (Released, 0, "registry_missing_initial"),
        (Rebound, 1, "registry_missing_rebind"),
        (Released, 1, "registry_missing_rebind"),
        (Released, 2, "registry_missing_deregister"),
        (AnonymousRelease, 2, "registry_missing_deregister"),
    ] {
        let (pool, (rows, _)) = history(end).await;
        let id = rows[1][index]["Id"].as_str().unwrap();
        let result = sqlx::query(r#"DELETE FROM "ReadModel"."registry_events" WHERE "Id" = $1"#)
            .bind(Uuid::parse_str(id).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(result.rows_affected(), 1);
        if matches!(end, Released) && index == 0 {
            change_owner_row(&pool, DROP_PROJECTION).await;
        }
        refused_twice(&pool, &rows, code).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn wrong_projection_root_or_reservation_owner_is_not_rewritten() {
    for (fault, code) in [
        (
            r#"UPDATE "ReadModel"."agents" SET "Role" = '@OtherOwner' WHERE "Role" = $1"#,
            "projection_root_mismatch",
        ),
        (
            r#"UPDATE "ReadModel"."agents" SET "Version" = "Version" + 1 WHERE "Role" = $1"#,
            "projection_not_prefix",
        ),
        (
            r#"UPDATE "ReadModel"."agent_session_reservations"
               SET "Role" = '@OtherOwner' WHERE "Role" = $1"#,
            "reservation_mismatch",
        ),
    ] {
        let (pool, (rows, _)) = history(Rebound).await;
        change_owner_row(&pool, fault).await;
        refused_twice(&pool, &rows, code).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn registry_malformed_or_wrong_payload_does_not_disclose_values() {
    for (field, code) in [
        ("Role", "registry_payload_mismatch"),
        ("Version", "registry_decode"),
    ] {
        let (pool, (rows, _)) = history(Initial).await;
        let changed = sqlx::query(
            r#"UPDATE "ReadModel"."registry_events"
               SET "Payload" = jsonb_set("Payload", ARRAY[$1::text], to_jsonb($2::text))"#,
        )
        .bind(field)
        .bind("@OtherOwner")
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        refused_twice(&pool, &rows, code).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn complete_registry_restores_only_the_missing_bound_or_unbound_projection() {
    for end in [Rebound, AnonymousRelease] {
        let (pool, expected) = history(end).await;
        change_owner_row(&pool, DROP_PROJECTION).await;
        assert!(committed_rows(&pool).await[3].is_null());
        for _ in 0..2 {
            let store = PostgresAgentsStore::new(pool.clone(), pool.clone());
            store.prepare_for_serving().await.unwrap();
            assert_eq!(snapshot(&pool).await, expected);
            let owners = store.read_store().session_bindings("Chat").await.unwrap();
            if matches!(end, Rebound) {
                assert_eq!(owners.len(), 1);
                assert_eq!(owners[0].role, OWNER);
                assert_eq!(owners[0].session_id.as_deref(), Some(B));
            } else {
                assert!(owners.is_empty());
            }
        }
    }
}

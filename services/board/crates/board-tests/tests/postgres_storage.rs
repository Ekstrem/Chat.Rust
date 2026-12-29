use board_contracts::{BoardCursorCodec, BoardSourceCard};
use board_storage::{BoardError, BoardStore, PublishInput, PublishOutcome};
use sqlx::PgPool;
use uuid::Uuid;

const KEY: &str = "board-fixture-only-signing-key-not-for-production-2026";

async fn database_url() -> String {
    let admin_url = std::env::var("DTF_TEST_POSTGRES").expect("set DTF_TEST_POSTGRES");
    let admin = PgPool::connect(&admin_url).await.unwrap();
    let database = format!("board_storage_{}", Uuid::new_v4().simple());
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

async fn store() -> BoardStore {
    let store = BoardStore::connect(&database_url().await).await.unwrap();
    store.migrate().await.unwrap();
    store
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

fn input(
    product: &str,
    sha: &str,
    rules: &str,
    epoch: i64,
    cards: Vec<BoardSourceCard>,
) -> PublishInput {
    PublishInput {
        product: product.into(),
        commit_sha: sha.into(),
        rules_version: rules.into(),
        rules_epoch: epoch,
        cards,
    }
}

fn sha(letter: char) -> String {
    std::iter::repeat_n(letter, 40).collect()
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn atomic_publication_unbuilt_empty_unchanged_and_keyset_reads() {
    let store = store().await;
    let codec = BoardCursorCodec::new(KEY).unwrap();
    assert!(matches!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                None,
                50,
                None,
                false,
                &codec,
                30
            )
            .await,
        Err(BoardError::NotBuilt)
    ));
    assert!(matches!(
        store.card("Chat", "BE-001", 30).await,
        Err(BoardError::NotBuilt)
    ));

    let first = input(
        "Chat",
        &sha('a'),
        "rules-1",
        1,
        vec![
            card("BE-001", "Работа", "В работе", Some("@BE")),
            card("BE-002", "Свободна", "ToDo", None),
        ],
    );
    let observed = store.observed_generation("Chat").await.unwrap();
    assert_eq!(observed, None);
    assert_eq!(
        store.publish(&first, observed, None).await.unwrap(),
        PublishOutcome::Published(1)
    );
    let sync = store.sync("Chat").await.unwrap().unwrap();
    assert_eq!(sync.active_generation, Some(1));
    assert_eq!(sync.max_published_epoch, Some(1));
    assert_eq!(sync.last_attempt_result, "ok");

    let page1 = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            1,
            None,
            false,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(page1.snapshot.freshness, "fresh");
    assert_eq!(page1.total, 2);
    assert_eq!(page1.items[0].card_id, "BE-001");
    let cursor = page1.next_cursor.clone().unwrap();
    let page2 = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            1,
            Some(&cursor),
            false,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(page2.total, 2);
    assert_eq!(page2.items[0].card_id, "BE-002");
    assert_eq!(page2.next_cursor, None);
    assert!(matches!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                None,
                1,
                Some(&cursor),
                true,
                &codec,
                30
            )
            .await,
        Err(BoardError::BadRequest(_))
    ));
    assert!(matches!(
        store
            .list(
                "Chat",
                "Chat|@AR|agent",
                "@AR",
                None,
                1,
                Some(&cursor),
                false,
                &codec,
                30
            )
            .await,
        Err(BoardError::BadRequest(_))
    ));
    let actions = store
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
    assert_eq!(actions.total, 1);
    assert_eq!(actions.items[0].card_id, "BE-001");
    assert_eq!(
        store
            .card("Chat", "BE-002", 30)
            .await
            .unwrap()
            .unwrap()
            .item
            .title,
        "Свободна"
    );
    assert!(store.card("Chat", "missing", 30).await.unwrap().is_none());

    assert_eq!(
        store.publish(&first, Some(1), None).await.unwrap(),
        PublishOutcome::Unchanged(1)
    );
    assert_eq!(store.generation_count("Chat").await.unwrap(), 1);
    let empty = input("Chat", &sha('a'), "rules-2", 2, Vec::new());
    assert_eq!(
        store.publish(&empty, Some(1), None).await.unwrap(),
        PublishOutcome::Published(2)
    );
    let empty_page = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            50,
            None,
            false,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(empty_page.total, 0);
    assert!(empty_page.items.is_empty());
    assert_eq!(empty_page.snapshot.generation, 2);
    assert_eq!(empty_page.snapshot.commit_sha, sha('a'));
    assert_eq!(empty_page.snapshot.rules_version, "rules-2");
    assert_ne!(
        empty_page.snapshot.rules_version,
        page1.snapshot.rules_version
    );
    assert_eq!(empty_page.snapshot.freshness, "fresh");
    assert_eq!(
        store.publish(&first, Some(2), None).await.unwrap(),
        PublishOutcome::EpochFenced
    );
    assert_eq!(store.generation_count("Chat").await.unwrap(), 2);

    let diary = input(
        "XDiary",
        &sha('d'),
        "rules-d",
        1,
        vec![card("BE-001", "Diary", "ToDo", None)],
    );
    assert_eq!(
        store.publish(&diary, None, None).await.unwrap(),
        PublishOutcome::Published(1)
    );
    assert!(matches!(
        store
            .list(
                "XDiary",
                "XDiary|@FE|agent",
                "@FE",
                None,
                1,
                Some(&cursor),
                false,
                &codec,
                30
            )
            .await,
        Err(BoardError::BadRequest(_))
    ));
    assert!(matches!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                None,
                0,
                None,
                false,
                &codec,
                30
            )
            .await,
        Err(BoardError::BadRequest(_))
    ));
    assert!(matches!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                Some("bad"),
                50,
                None,
                false,
                &codec,
                30
            )
            .await,
        Err(BoardError::BadRequest(_))
    ));
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn failure_is_stale_and_rules_epoch_fences_preserve_active_generation() {
    let store = store().await;
    let codec = BoardCursorCodec::new(KEY).unwrap();
    let first = input(
        "Chat",
        &sha('a'),
        "rules-1",
        1,
        vec![card("BE-001", "Старая", "ToDo", None)],
    );
    store.publish(&first, None, None).await.unwrap();
    store
        .mark_failure("Chat", 1, Some("rules-1"), Some(1))
        .await
        .unwrap();
    let stale = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            50,
            None,
            false,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(stale.snapshot.freshness, "stale");
    assert_eq!(stale.snapshot.generation, 1);

    let duplicate = input(
        "Chat",
        &sha('b'),
        "rules-1",
        1,
        vec![
            card("BE-001", "Один", "ToDo", None),
            card("BE-001", "Дубль", "ToDo", None),
        ],
    );
    assert!(store.publish(&duplicate, Some(1), None).await.is_err());
    assert_eq!(store.generation_count("Chat").await.unwrap(), 1);
    assert_eq!(store.card_count("Chat", 1).await.unwrap(), 1);
    let fixed = input(
        "Chat",
        &sha('b'),
        "rules-1",
        1,
        vec![card("BE-002", "Новая", "ToDo", None)],
    );
    assert_eq!(
        store.publish(&fixed, Some(1), None).await.unwrap(),
        PublishOutcome::Published(2)
    );
    assert_eq!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                None,
                50,
                None,
                false,
                &codec,
                30
            )
            .await
            .unwrap()
            .snapshot
            .freshness,
        "fresh"
    );

    let conflict = input(
        "Chat",
        &sha('c'),
        "different-rules",
        1,
        vec![card("BE-003", "Конфликт", "ToDo", None)],
    );
    assert!(matches!(
        store.publish(&conflict, Some(2), None).await,
        Err(BoardError::RulesConflict(_))
    ));
    assert_eq!(store.generation_count("Chat").await.unwrap(), 2);
    assert_eq!(
        store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .last_attempt_result,
        "ok"
    );
    let rollback = input(
        "Chat",
        &sha('a'),
        "rules-3",
        3,
        vec![card("BE-001", "Старая", "ToDo", None)],
    );
    assert_eq!(
        store.publish(&rollback, Some(2), None).await.unwrap(),
        PublishOutcome::Published(3)
    );
    assert_eq!(
        store
            .sync("Chat")
            .await
            .unwrap()
            .unwrap()
            .max_published_epoch,
        Some(3)
    );
    store
        .mark_failure("Chat", 2, Some("rules-1"), Some(2))
        .await
        .unwrap();
    assert_eq!(
        store
            .list(
                "Chat",
                "Chat|@BE|agent",
                "@BE",
                None,
                50,
                None,
                false,
                &codec,
                30
            )
            .await
            .unwrap()
            .snapshot
            .freshness,
        "fresh"
    );
}

#[tokio::test]
#[ignore = "requires dedicated disposable PostgreSQL in DTF_TEST_POSTGRES"]
async fn superseded_worker_cannot_overwrite_or_mark_new_snapshot_stale() {
    let store = store().await;
    let codec = BoardCursorCodec::new(KEY).unwrap();
    let old_observed = store.observed_generation("Chat").await.unwrap();
    let current = input(
        "Chat",
        &sha('b'),
        "rules-current",
        2,
        vec![card("BE-002", "Новая", "ToDo", None)],
    );
    store.publish(&current, old_observed, None).await.unwrap();
    let old = input(
        "Chat",
        &sha('a'),
        "rules-old",
        1,
        vec![card("BE-001", "Старая", "ToDo", None)],
    );
    assert_eq!(
        store.publish(&old, old_observed, None).await.unwrap(),
        PublishOutcome::EpochFenced
    );
    let stale_same_epoch = input(
        "Chat",
        &sha('a'),
        "rules-current",
        2,
        vec![card("BE-001", "Старая", "ToDo", None)],
    );
    assert_eq!(
        store
            .publish(&stale_same_epoch, old_observed, None)
            .await
            .unwrap(),
        PublishOutcome::Superseded
    );
    store
        .mark_failure("Chat", 2, Some("rules-current"), old_observed)
        .await
        .unwrap();
    let current_view = store
        .list(
            "Chat",
            "Chat|@BE|agent",
            "@BE",
            None,
            50,
            None,
            false,
            &codec,
            30,
        )
        .await
        .unwrap();
    assert_eq!(current_view.snapshot.generation, 1);
    assert_eq!(current_view.snapshot.freshness, "fresh");
    assert_eq!(current_view.items[0].title, "Новая");
    assert_eq!(store.generation_count("Chat").await.unwrap(), 1);
}

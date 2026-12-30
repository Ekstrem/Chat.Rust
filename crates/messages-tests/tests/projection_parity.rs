use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use dtf_seedworks::{
    AnemicModelRepository, AsyncDomainEventHandler, CommandToAggregate, DomainEventData,
};
use messages_application::{ChatQueries, ChatQueryRepository, SearchQuery};
use messages_domain::{
    Aggregate, Chat, ChatAggregate, ChatAnemicModel, ChatResult, DomainOperationResult,
};
use messages_internal_contracts::{InboxRowReadModel, MessageReadModel};
use messages_storage::{InMemoryChatStore, MessageEventHandler, PostgresChatStore};
use uuid::Uuid;

fn command(name: &str, role: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, role, version)
}

#[allow(clippy::too_many_arguments)]
fn send_with(
    id: Uuid,
    product: &str,
    role: &str,
    to: &str,
    text: &str,
    version: i64,
    attachments: Option<&[Uuid]>,
    reply_to: Option<Uuid>,
    extended_fields: Option<&BTreeMap<String, String>>,
) -> ChatResult {
    Aggregate::create_instance(ChatAnemicModel::default_empty(id)).send_message(
        &command("SendMessage", role, version),
        product,
        role,
        to,
        text,
        attachments,
        reply_to,
        extended_fields,
    )
}

fn send(id: Uuid, product: &str, role: &str, to: &str, text: &str, version: i64) -> ChatResult {
    send_with(id, product, role, to, text, version, None, None, None)
}

fn model(result: &ChatResult) -> ChatAnemicModel {
    result.business_operation_data().model().clone()
}

fn event(result: &ChatResult) -> Arc<DomainEventData<Chat>> {
    Arc::new(result.try_event().unwrap())
}

async fn project(projection: &dyn AsyncDomainEventHandler<Chat>, result: &ChatResult) {
    projection.handle(event(result)).await.unwrap();
}

async fn find_message(
    repository: &dyn ChatQueryRepository,
    id: Uuid,
    product: &str,
) -> Option<MessageReadModel> {
    repository
        .search_messages(&SearchQuery {
            product: Some(product.to_owned()),
            limit: 1000,
            ..SearchQuery::default()
        })
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.id == id)
}

async fn inbox_rows(
    repository: &dyn ChatQueryRepository,
    role: &str,
    product: &str,
) -> Vec<InboxRowReadModel> {
    let mut rows = repository
        .inbox_page(role, Some(product), None)
        .await
        .unwrap()
        .unread;
    rows.sort_by_key(|row| (row.role.clone(), row.message_id));
    rows
}

fn in_memory_fixture() -> (
    Arc<InMemoryChatStore>,
    MessageEventHandler,
    Arc<dyn ChatQueryRepository>,
) {
    let store = Arc::new(InMemoryChatStore::new());
    let projection = MessageEventHandler::new(store.clone());
    let repository: Arc<dyn ChatQueryRepository> = store.clone();
    (store, projection, repository)
}

async fn postgres_store() -> PostgresChatStore {
    let url = std::env::var("DTF_TEST_POSTGRES")
        .expect("set DTF_TEST_POSTGRES for the explicit projection parity run");
    let store = PostgresChatStore::connect(&url).await.unwrap();
    store.migrate().await.unwrap();
    store
}

fn postgres_repository(store: &PostgresChatStore) -> Arc<dyn ChatQueryRepository> {
    Arc::new(store.read_store().clone())
}

fn unique(prefix: &str) -> String {
    format!("{prefix}{}", Uuid::new_v4().simple())
}

#[tokio::test]
async fn cross_product_send_to_same_role_projects_product_into_each_inbox_row() {
    let (_store, projection, repository) = in_memory_fixture();
    let chat_id = Uuid::new_v4();
    let xdiary_id = Uuid::new_v4();
    let chat = send(chat_id, "Chat", "@BE", "@DO", "сообщение из Chat", 1000);
    let xdiary = send(
        xdiary_id,
        "XDiary",
        "@AR",
        "@DO",
        "сообщение из XDiary",
        1000,
    );
    project(&projection, &chat).await;
    project(&projection, &xdiary).await;

    let rows = repository
        .inbox_page("@DO", None, None)
        .await
        .unwrap()
        .unread
        .into_iter()
        .filter(|row| row.message_id == chat_id || row.message_id == xdiary_id)
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .any(|row| { row.product.as_deref() == Some("Chat") && row.message_id == chat_id }));
    assert!(rows
        .iter()
        .any(|row| { row.product.as_deref() == Some("XDiary") && row.message_id == xdiary_id }));
}

#[tokio::test]
async fn cross_product_inbox_filters_return_only_the_matching_product() {
    let (_store, projection, repository) = in_memory_fixture();
    let chat = send(Uuid::new_v4(), "Chat", "@BE", "@LM", "только Chat", 1000);
    let xdiary = send(
        Uuid::new_v4(),
        "XDiary",
        "@AR",
        "@LM",
        "только XDiary",
        1000,
    );
    project(&projection, &chat).await;
    project(&projection, &xdiary).await;

    let chat_only = inbox_rows(repository.as_ref(), "@LM", "Chat").await;
    assert_eq!(chat_only.len(), 1);
    assert_eq!(chat_only[0].text, "только Chat");
    let xdiary_only = inbox_rows(repository.as_ref(), "@LM", "XDiary").await;
    assert_eq!(xdiary_only.len(), 1);
    assert_eq!(xdiary_only[0].text, "только XDiary");
}

#[tokio::test]
async fn full_lifecycle_send_add_read_projects_all_fields_and_all_mvs() {
    let (_store, projection, repository) = in_memory_fixture();
    let message_id = Uuid::new_v4();
    let attachment_id = Uuid::new_v4();
    let extended = BTreeMap::from([("priority".to_owned(), "high".to_owned())]);
    let sent = send_with(
        message_id,
        "Chat",
        "@BE",
        "@DO + @TE",
        "жизненный цикл сообщения",
        1000,
        None,
        None,
        Some(&extended),
    );
    project(&projection, &sent).await;
    let added = Aggregate::create_instance(model(&sent))
        .add_attachment(&command("AddAttachment", "@BE", 2000), attachment_id);
    project(&projection, &added).await;
    let read = Aggregate::create_instance(model(&added))
        .read_message(&command("ReadMessage", "@DO", 3000), "@DO");
    project(&projection, &read).await;

    let message = find_message(repository.as_ref(), message_id, "Chat")
        .await
        .expect("projected lifecycle message");
    assert_eq!(message.product, "Chat");
    assert_eq!(message.role, "@BE");
    assert_eq!(
        message
            .to
            .iter()
            .map(|item| item.role.as_str())
            .collect::<Vec<_>>(),
        ["@DO", "@TE"]
    );
    assert_eq!(message.text, "жизненный цикл сообщения");
    assert!(message.attachments.contains(&attachment_id));
    assert_eq!(message.extended_fields["priority"], "high");
    assert_eq!(message.read_receipts.len(), 1);
    assert_eq!(message.read_receipts[0].role, "@DO");
    assert_eq!(message.read_receipts[0].moment, 3000);

    let do_rows = inbox_rows(repository.as_ref(), "@DO", "Chat").await;
    let te_rows = inbox_rows(repository.as_ref(), "@TE", "Chat").await;
    assert_eq!(do_rows.len() + te_rows.len(), 2);
    assert_eq!(do_rows[0].role, "@DO");
    assert_eq!(te_rows[0].role, "@TE");
    assert_eq!(do_rows[0].read_at, Some(3000));
    assert_eq!(te_rows[0].read_at, None);
    let queries = ChatQueries::new(repository);
    assert_eq!(
        queries
            .read_cursor("@DO", "Chat")
            .await
            .unwrap()
            .last_read_at,
        Some(3000)
    );
}

#[tokio::test]
async fn send_message_projects_message_and_initially_unread_inbox_row() {
    let (_store, projection, repository) = in_memory_fixture();
    let id = Uuid::new_v4();
    let sent = send(id, "Chat", "@BE", "@DO", "привет, мир", 1000);
    project(&projection, &sent).await;

    let message = find_message(repository.as_ref(), id, "Chat")
        .await
        .expect("projected message");
    assert_eq!(message.text, "привет, мир");
    assert_eq!(message.role, "@BE");
    assert_eq!(message.product, "Chat");
    assert_eq!(
        message
            .to
            .iter()
            .map(|item| item.role.as_str())
            .collect::<Vec<_>>(),
        ["@DO"]
    );
    let inbox = inbox_rows(repository.as_ref(), "@DO", "Chat").await;
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].role, "@DO");
    assert_eq!(inbox[0].text, "привет, мир");
    assert_eq!(inbox[0].read_at, None);
}

#[tokio::test]
async fn add_attachment_updates_message_without_touching_inbox_rows() {
    let (_store, projection, repository) = in_memory_fixture();
    let message_id = Uuid::new_v4();
    let attachment_id = Uuid::new_v4();
    let sent = send(
        message_id,
        "Chat",
        "@BE",
        "@DO",
        "сообщение с вложением",
        1000,
    );
    project(&projection, &sent).await;
    let inbox_before = inbox_rows(repository.as_ref(), "@DO", "Chat").await;

    let added = Aggregate::create_instance(model(&sent))
        .add_attachment(&command("AddAttachment", "@BE", 2000), attachment_id);
    project(&projection, &added).await;

    let message = find_message(repository.as_ref(), message_id, "Chat")
        .await
        .expect("message after attachment");
    assert!(message.attachments.contains(&attachment_id));
    let inbox_after = inbox_rows(repository.as_ref(), "@DO", "Chat").await;
    assert_eq!(inbox_after.len(), inbox_before.len());
    assert_eq!(inbox_after, inbox_before);
}

async fn newer_product_filtered_first_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    chat_product: &str,
    xdiary_product: &str,
    role: &str,
) {
    let chat_id = Uuid::new_v4();
    let xdiary_id = Uuid::new_v4();
    let chat = send(chat_id, chat_product, "@BE", role, "старое Chat", 100);
    let xdiary = send(xdiary_id, xdiary_product, "@BE", role, "новое XDiary", 200);
    project(projection, &chat).await;
    project(projection, &xdiary).await;
    let queries = ChatQueries::new(repository.clone());

    let filtered = queries
        .read_inbox(role, Some(xdiary_product))
        .await
        .unwrap();
    assert_eq!(filtered.messages.len(), 1);
    assert_eq!(filtered.messages[0].message_id, xdiary_id);
    assert_eq!(filtered.since, None);
    assert_eq!(filtered.read_up_to, 200);
    assert_eq!(
        queries
            .read_cursor(role, xdiary_product)
            .await
            .unwrap()
            .last_read_at,
        Some(200)
    );
    assert!(repository
        .cursor(role, chat_product)
        .await
        .unwrap()
        .is_none());

    let all = queries.read_inbox(role, None).await.unwrap();
    assert_eq!(
        all.messages
            .iter()
            .map(|row| row.message_id)
            .collect::<Vec<_>>(),
        [chat_id, xdiary_id]
    );
    assert_eq!(all.read_up_to, 200);
    assert_eq!(
        queries.read_cursor(role, "").await.unwrap().last_read_at,
        Some(200)
    );
}

async fn shared_role_cursors_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    chat_product: &str,
    xdiary_product: &str,
    role: &str,
) {
    let old_chat = Uuid::new_v4();
    let xdiary = Uuid::new_v4();
    let new_chat = Uuid::new_v4();
    for result in [
        send(old_chat, chat_product, "@BE", role, "старое Chat", 100),
        send(xdiary, xdiary_product, "@BE", role, "XDiary", 200),
        send(new_chat, chat_product, "@BE", role, "новое Chat", 300),
    ] {
        project(projection, &result).await;
    }
    let queries = ChatQueries::new(repository);

    let first_chat = queries.read_inbox(role, Some(chat_product)).await.unwrap();
    let first_xdiary = queries
        .read_inbox(role, Some(xdiary_product))
        .await
        .unwrap();
    let second_xdiary = queries
        .read_inbox(role, Some(xdiary_product))
        .await
        .unwrap();
    let second_chat = queries.read_inbox(role, Some(chat_product)).await.unwrap();

    assert_eq!(
        first_chat
            .messages
            .iter()
            .map(|row| row.message_id)
            .collect::<Vec<_>>(),
        [old_chat, new_chat]
    );
    assert_eq!(first_xdiary.messages.len(), 1);
    assert_eq!(first_xdiary.messages[0].message_id, xdiary);
    assert!(second_xdiary.messages.is_empty());
    assert!(second_chat.messages.is_empty());
    assert_eq!(second_chat.read_up_to, 300);
    assert_eq!(second_chat.store_version, 300);
    assert_eq!(second_xdiary.read_up_to, 200);
    assert_eq!(second_xdiary.store_version, 200);
    assert_eq!(
        queries
            .read_cursor(role, chat_product)
            .await
            .unwrap()
            .last_read_at,
        Some(300)
    );
    assert_eq!(
        queries
            .read_cursor(role, xdiary_product)
            .await
            .unwrap()
            .last_read_at,
        Some(200)
    );
}

async fn chat_message_does_not_appear_in_xdiary_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    chat_product: &str,
    xdiary_product: &str,
    role: &str,
) {
    let message_id = Uuid::new_v4();
    let sent = send(
        message_id,
        chat_product,
        "@BE",
        role,
        "Chat LM → XDiary LM",
        100,
    );
    project(projection, &sent).await;
    let queries = ChatQueries::new(repository);

    let unfiltered = queries.read_inbox(role, None).await.unwrap();
    let chat = queries.read_inbox(role, Some(chat_product)).await.unwrap();
    let xdiary = queries
        .read_inbox(role, Some(xdiary_product))
        .await
        .unwrap();
    assert_eq!(unfiltered.messages.len(), 1);
    assert_eq!(unfiltered.messages[0].message_id, message_id);
    assert_eq!(chat.messages.len(), 1);
    assert_eq!(chat.messages[0].message_id, message_id);
    assert!(xdiary.messages.is_empty());
}

async fn only_broadcast_reaches_both_roles_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    chat_product: &str,
    first_role: &str,
    second_role: &str,
) {
    let message_id = Uuid::new_v4();
    let broadcast = send(message_id, chat_product, "@BE", "ALL", "всем ролям", 300);
    project(projection, &broadcast).await;
    let queries = ChatQueries::new(repository);

    let first = queries
        .read_inbox(first_role, Some(chat_product))
        .await
        .unwrap();
    let second = queries
        .read_inbox(second_role, Some(chat_product))
        .await
        .unwrap();
    let cross_product = queries.read_inbox(first_role, None).await.unwrap();
    assert_eq!(first.messages.len(), 1);
    assert_eq!(first.messages[0].message_id, message_id);
    assert_eq!(second.messages.len(), 1);
    assert_eq!(second.messages[0].message_id, message_id);
    assert!(cross_product.messages.is_empty());
    assert_eq!(first.read_up_to, 300);
    assert_eq!(second.read_up_to, 300);
}

async fn all_targets_isolate_products_and_cross_mode_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    chat_product: &str,
    xdiary_product: &str,
    do_role: &str,
    te_role: &str,
) {
    let all_xd = Uuid::new_v4();
    let all_chat = Uuid::new_v4();
    let direct_xd = Uuid::new_v4();
    for result in [
        send(all_xd, xdiary_product, "@BE", "ALL", "всем XDiary", 300),
        send(all_chat, chat_product, "@BE", "ALL", "всем Chat", 400),
        send(
            direct_xd,
            xdiary_product,
            "@BE",
            do_role,
            "прямой DO XDiary",
            250,
        ),
    ] {
        project(projection, &result).await;
    }
    let queries = ChatQueries::new(repository);

    let xd_do = queries
        .read_inbox(do_role, Some(xdiary_product))
        .await
        .unwrap();
    let xd_te = queries
        .read_inbox(te_role, Some(xdiary_product))
        .await
        .unwrap();
    let chat_do = queries
        .read_inbox(do_role, Some(chat_product))
        .await
        .unwrap();
    let cross_do = queries.read_inbox(do_role, None).await.unwrap();
    assert_eq!(
        xd_do
            .messages
            .iter()
            .map(|row| row.message_id)
            .collect::<Vec<_>>(),
        [direct_xd, all_xd]
    );
    assert_eq!(xd_te.messages.len(), 1);
    assert_eq!(xd_te.messages[0].message_id, all_xd);
    assert_eq!(chat_do.messages.len(), 1);
    assert_eq!(chat_do.messages[0].message_id, all_chat);
    assert_eq!(cross_do.messages.len(), 1);
    assert_eq!(cross_do.messages[0].message_id, direct_xd);
}

#[tokio::test]
async fn read_inbox_newer_product_filtered_first_keeps_older_chat_unread() {
    let (_store, projection, repository) = in_memory_fixture();
    newer_product_filtered_first_scenario(&projection, repository, "Chat", "XDiary", "@DO").await;
}

#[tokio::test]
async fn read_inbox_products_sharing_role_advance_cursors_independently() {
    let (_store, projection, repository) = in_memory_fixture();
    shared_role_cursors_scenario(&projection, repository, "Chat", "XDiary", "@BE").await;
}

#[tokio::test]
async fn read_inbox_chat_message_does_not_appear_in_xdiary() {
    let (_store, projection, repository) = in_memory_fixture();
    chat_message_does_not_appear_in_xdiary_scenario(
        &projection,
        repository,
        "Chat",
        "XDiary",
        "@LM",
    )
    .await;
}

#[tokio::test]
async fn read_inbox_only_broadcast_returns_it_to_both_roles() {
    let (_store, projection, repository) = in_memory_fixture();
    only_broadcast_reaches_both_roles_scenario(&projection, repository, "Chat", "@DO", "@TE").await;
}

#[tokio::test]
async fn read_inbox_all_targets_isolate_products_and_cross_mode() {
    let (_store, projection, repository) = in_memory_fixture();
    all_targets_isolate_products_and_cross_mode_scenario(
        &projection,
        repository,
        "Chat",
        "XDiary",
        "@DO",
        "@TE",
    )
    .await;
}

async fn timestamp_exact_match_scenario(
    projection: &dyn AsyncDomainEventHandler<Chat>,
    repository: Arc<dyn ChatQueryRepository>,
    product: &str,
) {
    let expected_id = Uuid::new_v4();
    for result in [
        send(Uuid::new_v4(), product, "@BE", "@DO", "до", 199),
        send(expected_id, product, "@BE", "@DO", "точное совпадение", 200),
        send(Uuid::new_v4(), product, "@BE", "@DO", "после", 201),
    ] {
        project(projection, &result).await;
    }
    let queries = ChatQueries::new(repository);
    let result = queries
        .search(&SearchQuery {
            product: Some(product.to_owned()),
            timestamp: Some(200),
            limit: 100,
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].id, expected_id);
    assert_eq!(result[0].timestamp, 200);
}

#[tokio::test]
async fn search_timestamp_returns_only_the_exact_match() {
    let (_store, projection, repository) = in_memory_fixture();
    timestamp_exact_match_scenario(&projection, repository, "Chat").await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_read_inbox_newer_product_filtered_first_keeps_older_chat_unread() {
    let store = postgres_store().await;
    newer_product_filtered_first_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &unique("Chat"),
        &unique("XDiary"),
        &unique("@DO"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_read_inbox_products_sharing_role_advance_two_independent_cursors() {
    let store = postgres_store().await;
    let chat_product = unique("Chat");
    let xdiary_product = unique("XDiary");
    let role = unique("@BE");
    shared_role_cursors_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &chat_product,
        &xdiary_product,
        &role,
    )
    .await;
    let cursor_count: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM "ReadModel"."last_read"
           WHERE "Role" = $1 AND "Product" IN ($2, $3)"#,
    )
    .bind(role)
    .bind(chat_product)
    .bind(xdiary_product)
    .fetch_one(store.read_store().pool())
    .await
    .unwrap();
    assert_eq!(cursor_count, 2);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_read_inbox_chat_message_does_not_appear_in_xdiary() {
    let store = postgres_store().await;
    chat_message_does_not_appear_in_xdiary_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &unique("Chat"),
        &unique("XDiary"),
        &unique("@LM"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_read_inbox_only_broadcast_returns_it_to_both_roles() {
    let store = postgres_store().await;
    only_broadcast_reaches_both_roles_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &unique("Chat"),
        &unique("@DO"),
        &unique("@TE"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_read_inbox_all_targets_isolate_products_and_cross_mode() {
    let store = postgres_store().await;
    all_targets_isolate_products_and_cross_mode_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &unique("Chat"),
        &unique("XDiary"),
        &unique("@DO"),
        &unique("@TE"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_search_timestamp_returns_only_the_exact_match() {
    let store = postgres_store().await;
    timestamp_exact_match_scenario(
        &store.projection_handler(),
        postgres_repository(&store),
        &unique("Chat"),
    )
    .await;
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_same_role_in_two_products_projects_independent_cursors() {
    let store = postgres_store().await;
    let projection = store.projection_handler();
    let repository = postgres_repository(&store);
    let chat_product = unique("Chat");
    let xdiary_product = unique("XDiary");
    let role = unique("@DO");

    let chat = send(Uuid::new_v4(), &chat_product, "@BE", &role, "Chat", 1000);
    project(&projection, &chat).await;
    let chat_read = Aggregate::create_instance(model(&chat))
        .read_message(&command("ReadMessage", &role, 2000), &role);
    project(&projection, &chat_read).await;
    let xdiary = send(
        Uuid::new_v4(),
        &xdiary_product,
        "@BE",
        &role,
        "XDiary",
        1500,
    );
    project(&projection, &xdiary).await;
    let xdiary_read = Aggregate::create_instance(model(&xdiary))
        .read_message(&command("ReadMessage", &role, 2500), &role);
    project(&projection, &xdiary_read).await;

    let cursor_count: i64 = sqlx::query_scalar(
        r#"SELECT count(*) FROM "ReadModel"."last_read"
           WHERE "Role" = $1 AND "Product" IN ($2, $3)"#,
    )
    .bind(&role)
    .bind(&chat_product)
    .bind(&xdiary_product)
    .fetch_one(store.read_store().pool())
    .await
    .unwrap();
    assert_eq!(cursor_count, 2);
    assert_eq!(
        repository
            .cursor(&role, &chat_product)
            .await
            .unwrap()
            .unwrap()
            .last_read_at,
        Some(2000)
    );
    assert_eq!(
        repository
            .cursor(&role, &xdiary_product)
            .await
            .unwrap()
            .unwrap()
            .last_read_at,
        Some(2500)
    );
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_jsonb_search_by_second_of_multiple_addressees_finds_message() {
    let store = postgres_store().await;
    let product = unique("Chat");
    let message_id = Uuid::new_v4();
    let sent = send(
        message_id,
        &product,
        "@BE",
        "@DO + @TE",
        "два адресата",
        1000,
    );
    project(&store.projection_handler(), &sent).await;
    let queries = ChatQueries::new(postgres_repository(&store));
    let found = queries
        .search(&SearchQuery {
            product: Some(product),
            to: Some("@TE".to_owned()),
            limit: 100,
            ..SearchQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, message_id);
    assert!(found[0].to.iter().any(|item| item.role == "@TE"));
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_jsonb_inbox_row_contains_role_product_and_text() {
    let store = postgres_store().await;
    let product = unique("Chat");
    let message_id = Uuid::new_v4();
    let sent = send(
        message_id,
        &product,
        "@BE",
        "@DO",
        "проверка inbox jsonb",
        1000,
    );
    project(&store.projection_handler(), &sent).await;
    let repository = postgres_repository(&store);
    let rows = inbox_rows(repository.as_ref(), "@DO", &product).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].message_id, message_id);
    assert_eq!(rows[0].role, "@DO");
    assert_eq!(rows[0].product.as_deref(), Some(product.as_str()));
    assert_eq!(rows[0].text, "проверка inbox jsonb");
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_jsonb_attachments_and_extended_fields_survive_projection() {
    let store = postgres_store().await;
    let product = unique("Chat");
    let message_id = Uuid::new_v4();
    let attachment_id = Uuid::new_v4();
    let extended = BTreeMap::from([("key".to_owned(), "value".to_owned())]);
    let sent = send_with(
        message_id,
        &product,
        "@BE",
        "@DO",
        "вложения и поля",
        1000,
        Some(&[attachment_id]),
        None,
        Some(&extended),
    );
    project(&store.projection_handler(), &sent).await;
    let message = find_message(postgres_repository(&store).as_ref(), message_id, &product)
        .await
        .expect("JSONB message");
    assert!(message.attachments.contains(&attachment_id));
    assert_eq!(message.extended_fields["key"], "value");
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_recent_limit_returns_latest_n_in_chronological_order() {
    let store = postgres_store().await;
    let projection = store.projection_handler();
    let product = unique("Chat");
    let base_time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
        - 10_000;
    let mut ids = Vec::new();
    for index in 0..5_i64 {
        let id = Uuid::new_v4();
        ids.push(id);
        let sent = send(
            id,
            &product,
            "@BE",
            "@DO",
            &format!("msg-{index}"),
            base_time + index * 1000,
        );
        project(&projection, &sent).await;
    }
    let view = ChatQueries::new(postgres_repository(&store))
        .recent(0, 3, Some(&product))
        .await
        .unwrap();
    assert_eq!(view.messages.len(), 3);
    assert_eq!(view.messages[0].text, "msg-2");
    assert_eq!(view.messages[1].text, "msg-3");
    assert_eq!(view.messages[2].text, "msg-4");
    assert_eq!(view.messages[0].message_id, ids[2]);
    assert_eq!(view.messages[2].message_id, ids[4]);
    assert!(view.messages[0].timestamp < view.messages[1].timestamp);
    assert!(view.messages[1].timestamp < view.messages[2].timestamp);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_recent_insertions_and_clock_rollback_do_not_lose_messages() {
    let store = postgres_store().await;
    let projection = store.projection_handler();
    let repository = postgres_repository(&store);
    let queries = ChatQueries::new(repository.clone());
    let product = unique("Chat");
    let first = send(Uuid::new_v4(), &product, "@BE", "@LM", "first", 2000);
    let second_id = Uuid::new_v4();
    let second = send(second_id, &product, "@BE", "@LM", "second", 3000);
    project(&projection, &first).await;
    project(&projection, &second).await;

    let initial = queries.recent(1500, 100, Some(&product)).await.unwrap();
    assert_eq!(initial.messages.len(), 2);
    let after_cursor = queries.recent(2500, 100, Some(&product)).await.unwrap();
    assert_eq!(after_cursor.messages.len(), 1);
    assert_eq!(after_cursor.messages[0].text, "second");

    let third = send(Uuid::new_v4(), &product, "@BE", "@LM", "third", 4000);
    project(&projection, &third).await;
    let with_insert = queries.recent(2500, 100, Some(&product)).await.unwrap();
    assert_eq!(
        with_insert
            .messages
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        ["second", "third"]
    );

    // Split keeps the source scenario's successful operation; the legacy
    // warning channel for the same correction is covered by domain versioning.
    let rollback = Aggregate::create_instance(model(&second))
        .read_message(&command("ReadMessage", "@LM", 1000), "@LM");
    assert_eq!(rollback.result(), DomainOperationResult::Success);
    assert_eq!(event(&rollback).command.version, 3001);
    project(&projection, &rollback).await;

    let after_rollback = queries.recent(2500, 100, Some(&product)).await.unwrap();
    assert_eq!(
        after_rollback
            .messages
            .iter()
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>(),
        ["second", "third"]
    );
    let persisted = find_message(repository.as_ref(), second_id, &product)
        .await
        .expect("second message after rollback");
    assert_eq!(persisted.version, 3001);
    assert_eq!(persisted.read_receipts.len(), 1);
    assert_eq!(persisted.read_receipts[0].moment, 3001);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_event_store_folds_send_add_read_in_version_order() {
    let store = postgres_store().await;
    let durable = store.durable_handler();
    let product = unique("Chat");
    let id = Uuid::new_v4();
    let attachment_id = Uuid::new_v4();
    let sent = send(id, &product, "@BE", "@DO", "исходное", 1000);
    let added = Aggregate::create_instance(model(&sent))
        .add_attachment(&command("AddAttachment", "@BE", 2000), attachment_id);
    let read = Aggregate::create_instance(model(&added))
        .read_message(&command("ReadMessage", "@DO", 3000), "@DO");
    for result in [&sent, &added, &read] {
        durable.handle(event(result)).await.unwrap();
    }

    let snapshots = store.repository().get_by_id(id).await.unwrap();
    let restored = snapshots.last().expect("fully folded aggregate");
    assert_eq!(restored.text.value, "исходное");
    assert_eq!(restored.attachments.items, [attachment_id]);
    assert_eq!(restored.read_receipts.items.len(), 1);
    assert_eq!(restored.read_receipts.items[0].role, "@DO");
    assert_eq!(restored.read_receipts.items[0].moment, 3000);
    assert_eq!(restored.version, 3000);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES"]
async fn postgres_unknown_aggregate_rehydrates_to_an_empty_event_list() {
    let store = postgres_store().await;
    let id = Uuid::new_v4();
    let entries = store.repository().get_by_id(id).await.unwrap();
    assert!(entries.is_empty());
    assert_ne!(id, Uuid::nil());
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL database in DTF_TEST_POSTGRES and serial execution"]
async fn postgres_inbox_failure_rolls_back_message_and_retry_repairs_projection() {
    let store = postgres_store().await;
    let projection = store.projection_handler();
    let product = unique("Chat");
    let message_id = Uuid::new_v4();
    let sent = send(
        message_id,
        &product,
        "@BE",
        "@DO",
        "восстановление после сбоя",
        1000,
    );
    let suffix = Uuid::new_v4().simple().to_string();
    let sequence = format!("parity_sequence_{suffix}");
    let function = format!("parity_fail_inbox_{suffix}");
    let trigger = format!("parity_fail_inbox_{suffix}");
    sqlx::query(&format!("CREATE SEQUENCE public.{sequence}"))
        .execute(store.read_store().pool())
        .await
        .unwrap();
    sqlx::query(&format!(
        "CREATE FUNCTION public.{function}() RETURNS trigger LANGUAGE plpgsql AS $$ \
         BEGIN \
           IF nextval('public.{sequence}') = 1 THEN \
             RAISE EXCEPTION 'Fault injection: inbox write failed.'; \
           END IF; \
           RETURN NEW; \
         END; \
         $$"
    ))
    .execute(store.read_store().pool())
    .await
    .unwrap();
    sqlx::query(&format!(
        r#"CREATE TRIGGER {trigger} BEFORE INSERT ON "ReadModel"."inbox"
           FOR EACH ROW WHEN (NEW."MessageId" = '{message_id}'::uuid)
           EXECUTE FUNCTION public.{function}()"#
    ))
    .execute(store.read_store().pool())
    .await
    .unwrap();

    let first = projection.handle(event(&sent)).await;
    let first_messages = sqlx::query_scalar::<_, i64>(
        r#"SELECT count(*) FROM "ReadModel"."messages" WHERE "Id" = $1"#,
    )
    .bind(message_id)
    .fetch_one(store.read_store().pool())
    .await;
    let first_inbox = sqlx::query_scalar::<_, i64>(
        r#"SELECT count(*) FROM "ReadModel"."inbox" WHERE "MessageId" = $1"#,
    )
    .bind(message_id)
    .fetch_one(store.read_store().pool())
    .await;
    let retry = projection.handle(event(&sent)).await;
    let repaired_messages = sqlx::query_scalar::<_, i64>(
        r#"SELECT count(*) FROM "ReadModel"."messages" WHERE "Id" = $1"#,
    )
    .bind(message_id)
    .fetch_one(store.read_store().pool())
    .await;
    let repaired_inbox = sqlx::query_scalar::<_, i64>(
        r#"SELECT count(*) FROM "ReadModel"."inbox" WHERE "MessageId" = $1"#,
    )
    .bind(message_id)
    .fetch_one(store.read_store().pool())
    .await;

    for statement in [
        format!(r#"DROP TRIGGER {trigger} ON "ReadModel"."inbox""#),
        format!("DROP FUNCTION public.{function}()"),
        format!("DROP SEQUENCE public.{sequence}"),
    ] {
        sqlx::query(&statement)
            .execute(store.read_store().pool())
            .await
            .unwrap();
    }

    let error = first.expect_err("the first inbox write must fail");
    assert!(error.to_string().contains("inbox write failed"));
    assert_eq!(first_messages.unwrap(), 0);
    assert_eq!(first_inbox.unwrap(), 0);
    retry.expect("the exact same event must project on retry");
    assert_eq!(repaired_messages.unwrap(), 1);
    assert_eq!(repaired_inbox.unwrap(), 1);
}

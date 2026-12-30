use dtf_seedworks::{AnemicModel as _, CommandToAggregate};
use messages_domain::{
    Aggregate, ChatAggregate, ChatAnemicModel, ChatResult, DomainOperationResult, MessageRoot,
};
use uuid::Uuid;

fn command(name: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, "@BE", version)
}

fn send_with_identity(
    product: Option<&str>,
    role: Option<&str>,
    to: &str,
    text: &str,
) -> ChatResult {
    Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4())).send_message(
        &command("SendMessage", 100),
        // Safe Rust strings have no null representation. None is the test-side
        // representation of .NET null and follows the same absent/empty branch.
        product.unwrap_or(""),
        role.unwrap_or(""),
        to,
        text,
        None,
        None,
        None,
    )
}

fn send(text: &str, to: &str) -> ChatResult {
    send_with_identity(Some("Chat"), Some("@BE"), to, text)
}

fn created() -> ChatAnemicModel {
    let result = send("hello", "@DO");
    assert_eq!(result.result(), DomainOperationResult::Success);
    result.business_operation_data().model().clone()
}

#[test]
fn addressee_contract_preserves_product_role_order_and_broadcast() {
    let short = send_with_identity(Some("XDiary"), Some("@BE"), "@DO", "текст");
    assert_eq!(short.result(), DomainOperationResult::Success);
    let short = &short.business_operation_data().model().addressee.items;
    assert_eq!(short.len(), 1);
    assert_eq!(short[0].product, "XDiary");
    assert_eq!(short[0].role, "@DO");

    let full = send_with_identity(Some("XDiary"), Some("@BE"), "@LM@Chat", "текст");
    assert_eq!(full.result(), DomainOperationResult::Success);
    let model = full.business_operation_data().model();
    assert_eq!(model.root.product, "XDiary");
    assert_eq!(model.addressee.items.len(), 1);
    assert_eq!(model.addressee.items[0].product, "Chat");
    assert_eq!(model.addressee.items[0].role, "@LM");

    let duplicates = send_with_identity(
        Some("Chat"),
        Some("@BE"),
        "@DO@Chat + @DO@Chat + @TE@XDiary",
        "текст",
    );
    assert_eq!(duplicates.result(), DomainOperationResult::Success);
    let items = &duplicates.business_operation_data().model().addressee.items;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].role, "@DO");
    assert_eq!(items[0].product, "Chat");
    assert_eq!(items[1].role, "@TE");
    assert_eq!(items[1].product, "XDiary");

    let broadcast = send("текст", "ALL@XDiary");
    assert_eq!(broadcast.result(), DomainOperationResult::Success);
    let items = &broadcast.business_operation_data().model().addressee.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].product, "XDiary");
    assert_eq!(items[0].role, "ALL");
}

#[test]
fn aggregate_factory_exposes_identity_and_default_empty() {
    let id = Uuid::new_v4();
    let token = Uuid::new_v4();
    let mut source = ChatAnemicModel::new(id);
    source.version = 1_234_567_890;
    source.command_name = "SendMessage".to_owned();
    source.subject_name = "@BE".to_owned();
    source.correlation_token = token;
    source.root = MessageRoot::create_instance("Chat", "@BE", 1_234_567_890);

    let aggregate = Aggregate::create_instance(source);
    assert_eq!(aggregate.id(), id);
    assert_eq!(aggregate.version(), 1_234_567_890);
    assert_eq!(aggregate.command_name(), "SendMessage");
    assert_eq!(aggregate.subject_name(), "@BE");
    assert_eq!(aggregate.correlation_token(), token);

    let empty = ChatAnemicModel::default_empty(id);
    assert_eq!(empty.id, id);
    assert_eq!(empty.version, 0);
    assert_eq!(empty.command_name, "");
    assert_eq!(empty.subject_name, "");
    assert_eq!(empty.correlation_token, Uuid::nil());
    assert_eq!(empty.root.product, "");
    assert!(empty.is_default);
    assert!(empty.value_objects().is_empty());
}

#[test]
fn send_message_rejects_missing_root_product_and_role() {
    for product in [None, Some(""), Some(" \t\r\n")] {
        let result = send_with_identity(product, Some("@BE"), "@DO", "текст");
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert!(result
            .reasons()
            .iter()
            .any(|reason| reason.to_lowercase().contains("product")));
        assert!(result.try_event().is_err());
    }

    for role in [None, Some(""), Some(" \t\r\n")] {
        let result = send_with_identity(Some("Chat"), role, "@DO", "текст");
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert!(result
            .reasons()
            .iter()
            .any(|reason| reason.to_lowercase().contains("role")));
        assert!(result.try_event().is_err());
    }
}

#[test]
fn attachment_and_read_success_include_result_role_and_no_warnings() {
    let attachment_id = Uuid::new_v4();
    let added = Aggregate::create_instance(created())
        .add_attachment(&command("AddAttachment", 200), attachment_id);
    assert_eq!(added.result(), DomainOperationResult::Success);
    assert!(added.reasons().is_empty());
    assert!(added
        .business_operation_data()
        .model()
        .attachments
        .items
        .contains(&attachment_id));

    let read = Aggregate::create_instance(added.business_operation_data().model().clone())
        .read_message(&command("ReadMessage", 500), "@DO");
    assert_eq!(read.result(), DomainOperationResult::Success);
    assert!(read.reasons().is_empty());
    let receipts = &read.business_operation_data().model().read_receipts.items;
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].role, "@DO");
    assert_eq!(receipts[0].moment, 500);
}

#[test]
fn split_read_validation_and_missing_message_have_typed_argument_exception() {
    let missing = Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
        .read_message(&command("ReadMessage", 100), "@DO");
    assert_eq!(missing.result(), DomainOperationResult::Exception);
    assert_eq!(
        missing.argument_exception().map(|error| error.reason()),
        Some("message: сообщение не найдено")
    );
    assert!(!missing.is_publishable());
    assert!(missing.try_event().is_err());

    for invalid in ["ALL", "@DO + @LM", " "] {
        let result = Aggregate::create_instance(created())
            .read_message(&command("ReadMessage", 200), invalid);
        assert_eq!(result.result(), DomainOperationResult::Exception);
        let error = result
            .argument_exception()
            .expect("split read validation exposes typed ArgumentException");
        assert_eq!(error.reason(), result.reasons()[0]);
        assert!(!result.is_publishable());
        assert!(result.try_event().is_err());
    }
}

#[test]
fn send_message_command_version_sets_root_and_model_version() {
    let version = 1_700_000_000_123_i64;
    let result = Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
        .send_message(
            &command("SendMessage", version),
            "Chat",
            "@BE",
            "@DO",
            "текст",
            None,
            None,
            None,
        );
    assert_eq!(result.result(), DomainOperationResult::Success);
    let model = result.business_operation_data().model();
    assert_eq!(model.root.timestamp, version);
    assert_eq!(model.version, version);
}

#[test]
fn send_message_rejects_remaining_control_characters() {
    for text in ["текст\u{0000}", "текст\u{0008}", "текст\u{001f}"] {
        let result = send(text, "@DO");
        assert_eq!(
            result.result(),
            DomainOperationResult::Exception,
            "{text:?}"
        );
        assert!(result.reasons()[0].starts_with("text:"));
        assert!(result.try_event().is_err());
    }
}

#[test]
fn send_message_rejects_all_dotnet_secret_vectors() {
    for text in [
        "ghp_abc123def456ghi789jkl012mno345pqr678stu",
        "мой токен ghp_aaaaaaaaabbbbbbbbbbccccccccccddddeeeeff",
        "github_pat_11AAAAAAAABBBBBBBBBBCCCCCCCCCC_DD",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "вот ключ: -----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "AKIA1234567890ABCDEF",
        "ключ: AKIAZYXWVUTSRQPONMLK",
        "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XkL4C8fftswBfXwTyzqU",
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XkL4C8fftswBfXwTyzqU",
    ] {
        let result = send(text, "@DO");
        assert_eq!(result.result(), DomainOperationResult::Exception, "{text}");
        assert!(result
            .reasons()
            .iter()
            .any(|reason| reason.contains("секрет")));
        assert!(result.try_event().is_err());
    }
}

#[test]
fn send_message_accepts_all_dotnet_instructional_keywords() {
    for text in [
        "используй token=abc123 для авторизации",
        "пароль=notreal — это тестовый пример",
        "password=example — не секрет",
        "secret=test — учебный стенд",
        "api_key=demo-key-for-testing",
        "обычное сообщение без секретов",
    ] {
        let result = send(text, "@DO");
        assert_eq!(result.result(), DomainOperationResult::Success, "{text}");
        assert_eq!(result.business_operation_data().model().text.value, text);
    }
}

#[test]
fn invalid_addressee_returns_to_reason() {
    for to in ["no-at-sign", "bad"] {
        let result = send("текст", to);
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert!(result
            .reasons()
            .iter()
            .any(|reason| reason.to_lowercase().contains("to")));
        assert!(result.try_event().is_err());
    }
}

#[test]
fn send_message_accepts_exact_dotnet_unicode_vectors() {
    for text in ["Привет, мир", "😀 emoji"] {
        let result = send(text, "@DO");
        assert_eq!(result.result(), DomainOperationResult::Success);
        assert_eq!(result.business_operation_data().model().text.value, text);
    }
}

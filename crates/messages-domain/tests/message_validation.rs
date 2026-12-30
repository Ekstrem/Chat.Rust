use dtf_seedworks::CommandToAggregate;
use messages_domain::{
    Aggregate, ChatAggregate, ChatAnemicModel, DomainOperationResult, MessageAddressee, MessageText,
};
use uuid::Uuid;

fn command(version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), "SendMessage", "@BE", version)
}

fn send(text: &str, to: &str) -> messages_domain::ChatResult {
    Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4())).send_message(
        &command(100),
        "Chat",
        "@BE",
        to,
        text,
        None,
        None,
        None,
    )
}

#[test]
fn valid_send_creates_event_and_all_value_objects() {
    let result = send("hello", "@DO + @LM@XDiary");
    assert_eq!(result.result(), DomainOperationResult::Success);
    let event = result.event();
    assert_ne!(event.id, Uuid::nil());
    assert_eq!(event.command.command_name, "SendMessage");
    assert_eq!(event.command.version, 100);
    assert_eq!(event.changed_value_objects.len(), 7);
    let model = result.business_operation_data().model();
    assert_eq!(model.root.product, "Chat");
    assert_eq!(model.root.timestamp, 100);
    assert_eq!(model.addressee.items[0].product, "Chat");
    assert_eq!(model.addressee.items[1].product, "XDiary");
}

#[test]
fn text_rules_match_dotnet_contract() {
    for invalid in [
        "",
        " \t\n",
        "\u{feff}hello",
        "hello\u{fffd}",
        "hello\0world",
        "hello\u{0085}world",
        "hello\u{007f}world",
    ] {
        let result = send(invalid, "@DO");
        assert_eq!(
            result.result(),
            DomainOperationResult::Exception,
            "{invalid:?}"
        );
        assert!(result.reasons()[0].starts_with("text:"));
        assert!(result.try_event().is_err());
    }

    let valid = "Привет\tмир\r\n😀";
    let result = send(valid, "@DO");
    assert_eq!(result.result(), DomainOperationResult::Success);
    assert_eq!(result.business_operation_data().model().text.value, valid);

    assert_eq!(
        MessageText::try_create(Some(&"a".repeat(32_768)))
            .unwrap()
            .value
            .len(),
        32_768
    );
    assert!(MessageText::try_create(Some(&"a".repeat(32_769))).is_err());
    assert!(MessageText::try_create(Some(&"ё".repeat(16_384))).is_ok());
    assert!(MessageText::try_create(Some(&"ё".repeat(16_385))).is_err());
    assert!(MessageText::try_create(Some("hello\u{feff}world")).is_ok());
}

#[test]
fn addressee_grammar_dedup_and_broadcast_match_contract() {
    for valid in ["@DO", "@DO + @BE", "ALL", "ALL@XDiary", "all@Chat"] {
        assert_eq!(
            send("hello", valid).result(),
            DomainOperationResult::Success,
            "{valid}"
        );
    }
    for invalid in [
        "DO",
        "@",
        "",
        "@DO@@Chat",
        "ALL@@Chat",
        "@DO@",
        "ALL@",
        "ALL + @DO",
    ] {
        assert_eq!(
            send("hello", invalid).result(),
            DomainOperationResult::Exception,
            "{invalid}"
        );
    }

    let parsed = MessageAddressee::try_create(Some("@do + @DO@chat + @LM@XDiary"), "Chat").unwrap();
    assert_eq!(parsed.items.len(), 2);
    assert_eq!(parsed.items[0].role, "@do");
    assert_eq!(parsed.items[0].product, "Chat");
    assert!(MessageAddressee::try_create(Some("ALL@A + ALL@B"), "Chat").is_ok());
}

#[test]
fn high_confidence_secrets_are_rejected_but_keyword_examples_are_allowed() {
    let secrets = [
        format!("ghp_{}", "a".repeat(36)),
        format!("github_pat_{}", "a".repeat(22)),
        "-----BEGIN RSA PRIVATE KEY-----".to_owned(),
        "AKIAIOSFODNN7EXAMPLE".to_owned(),
        format!(
            "eyJ{}.{}.{}",
            "a".repeat(10),
            "b".repeat(20),
            "c".repeat(20)
        ),
    ];
    for secret in secrets {
        let result = send(&secret, "@DO");
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert!(result
            .reasons()
            .iter()
            .any(|reason| reason.contains("секрет")));
    }
    for allowed in [
        "token=learning",
        "password=example",
        "secret=sample",
        "api_key=none",
    ] {
        assert_eq!(
            send(allowed, "@DO").result(),
            DomainOperationResult::Success
        );
    }
}

#[test]
fn cannot_send_over_an_existing_message() {
    let first = send("first", "@DO");
    let existing = first.business_operation_data().model().clone();
    let second = Aggregate::create_instance(existing).send_message(
        &command(200),
        "Chat",
        "@BE",
        "@DO",
        "second",
        None,
        None,
        None,
    );
    assert_eq!(second.result(), DomainOperationResult::Exception);
    assert!(second
        .reasons()
        .contains(&"message: сообщение уже создано".to_owned()));
}

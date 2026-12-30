use dtf_seedworks::CommandToAggregate;
use messages_domain::{Aggregate, ChatAggregate, ChatAnemicModel, DomainOperationResult};
use uuid::Uuid;

fn command(name: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, "@BE", version)
}

fn created() -> ChatAnemicModel {
    let result = Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
        .send_message(
            &command("SendMessage", 100),
            "Chat",
            "@BE",
            "@DO",
            "hello",
            None,
            None,
            None,
        );
    result.business_operation_data().model().clone()
}

#[test]
fn attachment_and_receipt_lifecycle_is_stateful() {
    let model = created();
    let first_id = Uuid::new_v4();
    let second_id = Uuid::new_v4();
    let first =
        Aggregate::create_instance(model).add_attachment(&command("AddAttachment", 200), first_id);
    let after_first = first.business_operation_data().model().clone();
    assert_eq!(after_first.attachments.items, vec![first_id]);
    assert_eq!(after_first.root.timestamp, 100);

    // Reproduce the real duplicate branch using the state returned by the first call.
    let duplicate = Aggregate::create_instance(after_first)
        .add_attachment(&command("AddAttachment", 300), first_id);
    let after_duplicate = duplicate.business_operation_data().model().clone();
    assert_eq!(after_duplicate.attachments.items, vec![first_id]);
    assert_eq!(after_duplicate.version, 300);

    let second = Aggregate::create_instance(after_duplicate)
        .add_attachment(&command("AddAttachment", 400), second_id);
    let with_both = second.business_operation_data().model().clone();
    assert_eq!(with_both.attachments.items, vec![first_id, second_id]);

    let read =
        Aggregate::create_instance(with_both).read_message(&command("ReadMessage", 500), "@DO");
    let read_once = read.business_operation_data().model().clone();
    assert_eq!(read_once.read_receipts.items.len(), 1);
    assert_eq!(read_once.read_receipts.items[0].moment, 500);

    let reread = Aggregate::create_instance(read_once)
        .read_message(&command("ReadMessage", 600), "@do@chat");
    let read_twice = reread.business_operation_data().model().clone();
    assert_eq!(read_twice.read_receipts.items.len(), 1);
    assert_eq!(read_twice.read_receipts.items[0].role, "@do");
    assert_eq!(read_twice.read_receipts.items[0].moment, 600);
    assert_eq!(read_twice.root.timestamp, 100);
}

#[test]
fn operations_on_missing_message_and_invalid_ids_fail() {
    let empty = Aggregate::create_legacy_instance(ChatAnemicModel::default_empty(Uuid::new_v4()));
    for result in [
        empty.add_attachment(&command("AddAttachment", 100), Uuid::new_v4()),
        empty.read_message(&command("ReadMessage", 100), "@DO"),
    ] {
        assert_eq!(result.result(), DomainOperationResult::Exception);
        assert_eq!(result.reasons(), &["message: сообщение не найдено"]);
        assert!(result.argument_exception().is_none());
    }

    let result = Aggregate::create_legacy_instance(created())
        .add_attachment(&command("AddAttachment", 200), Uuid::nil());
    assert_eq!(
        result.reasons(),
        &["attachmentId: идентификатор вложения обязателен"]
    );
}

#[test]
fn read_requires_one_concrete_addressee_but_not_membership_in_to() {
    for invalid in ["ALL", "@DO + @LM", " "] {
        let result = Aggregate::create_legacy_instance(created())
            .read_message(&command("ReadMessage", 200), invalid);
        assert_eq!(
            result.result(),
            DomainOperationResult::Exception,
            "{invalid}"
        );
        assert!(result.argument_exception().is_none());
    }
    let result = Aggregate::create_legacy_instance(created())
        .read_message(&command("ReadMessage", 200), "@AR@AnotherProduct");
    assert_eq!(result.result(), DomainOperationResult::Success);
}

use dtf_seedworks::CommandToAggregate;
use messages_domain::{Aggregate, ChatAggregate, ChatAnemicModel, DomainOperationResult};
use uuid::Uuid;

fn command(name: &str, version: i64) -> CommandToAggregate {
    CommandToAggregate::commit(Uuid::new_v4(), name, "@BE", version)
}

fn created() -> ChatAnemicModel {
    Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
        .send_message(
            &command("SendMessage", 100),
            "Chat",
            "@BE",
            "@DO",
            "hello",
            None,
            None,
            None,
        )
        .business_operation_data()
        .model()
        .clone()
}

#[test]
fn equal_or_older_versions_are_corrected_with_warning() {
    let attachment = Aggregate::create_legacy_instance(created())
        .add_attachment(&command("AddAttachment", 100), Uuid::new_v4());
    assert_eq!(attachment.result(), DomainOperationResult::WithWarnings);
    let model = attachment.business_operation_data().model();
    assert_eq!(model.version, 101);
    assert!(attachment.reasons()[0].contains("previous+1"));

    let read = Aggregate::create_legacy_instance(model.clone())
        .read_message(&command("ReadMessage", 50), "@DO");
    assert_eq!(read.result(), DomainOperationResult::WithWarnings);
    let model = read.business_operation_data().model();
    assert_eq!(model.version, 102);
    assert_eq!(model.read_receipts.items[0].moment, 102);

    let normal = Aggregate::create_legacy_instance(model.clone())
        .read_message(&command("ReadMessage", 103), "@DO");
    assert_eq!(normal.result(), DomainOperationResult::Success);
    assert!(normal.reasons().is_empty());
}

#[test]
fn split_equal_or_older_versions_are_corrected_with_success() {
    let attachment = Aggregate::create_instance(created())
        .add_attachment(&command("AddAttachment", 100), Uuid::new_v4());
    assert_eq!(attachment.result(), DomainOperationResult::Success);
    assert!(attachment.reasons().is_empty());
    let model = attachment.business_operation_data().model();
    assert_eq!(model.version, 101);

    let read =
        Aggregate::create_instance(model.clone()).read_message(&command("ReadMessage", 50), "@DO");
    assert_eq!(read.result(), DomainOperationResult::Success);
    assert!(read.reasons().is_empty());
    let model = read.business_operation_data().model();
    assert_eq!(model.version, 102);
    assert_eq!(model.read_receipts.items[0].moment, 102);
}

#[test]
fn automatic_version_uses_unix_milliseconds() {
    let result = Aggregate::create_instance(ChatAnemicModel::default_empty(Uuid::new_v4()))
        .send_message(
            &command("SendMessage", 0),
            "Chat",
            "@BE",
            "@DO",
            "hello",
            None,
            None,
            None,
        );
    assert!(result.business_operation_data().model().version > 1_000_000_000_000);
}

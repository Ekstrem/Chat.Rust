use messages_domain::{
    MessageAddressee, MessageAttachments, MessageExtendedFields, MessageReadReceipt,
    MessageReceipts, MessageReply, MessageRoot, MessageText,
};
use messages_domain_services::chat_value_object_serializer;

const DOTNET_GOLDEN: &str = include_str!("golden/chat-vo-envelope.json");

#[test]
fn reads_all_dotnet_chat_value_object_envelopes() {
    let serializer = chat_value_object_serializer();
    let values = serializer.deserialize(DOTNET_GOLDEN).unwrap();
    assert_eq!(values.len(), 7);
    assert_eq!(
        values["Root"]
            .downcast_ref::<MessageRoot>()
            .unwrap()
            .product,
        "Chat"
    );
    assert_eq!(
        values["Text"].downcast_ref::<MessageText>().unwrap().value,
        "Привет 😀"
    );
    assert_eq!(
        values["To"]
            .downcast_ref::<MessageAddressee>()
            .unwrap()
            .items[0]
            .role,
        "@LM"
    );
    assert_eq!(
        values["Attachments"]
            .downcast_ref::<MessageAttachments>()
            .unwrap()
            .items
            .len(),
        1
    );
    assert_eq!(
        values["Reply"].downcast_ref::<MessageReply>().unwrap().to,
        None
    );
    assert_eq!(
        values["ExtendedFields"]
            .downcast_ref::<MessageExtendedFields>()
            .unwrap()
            .items["channel"],
        "ops"
    );
    let receipts = values["ReadReceipts"]
        .downcast_ref::<MessageReceipts>()
        .unwrap();
    assert_eq!(
        receipts.items[0],
        MessageReadReceipt::create_instance("XDiary", "@LM", 1765000001000)
    );

    let encoded = serializer.serialize(&values).unwrap();
    let mut actual: Vec<serde_json::Value> = serde_json::from_str(&encoded).unwrap();
    let mut expected: Vec<serde_json::Value> = serde_json::from_str(DOTNET_GOLDEN).unwrap();
    actual.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    expected.sort_by_key(|entry| entry["key"].as_str().unwrap().to_owned());
    assert_eq!(actual, expected);
}

#[test]
fn unknown_aliases_are_rejected() {
    let error = chat_value_object_serializer()
        .deserialize(r#"[{"key":"Root","type":"Arbitrary.Type","payload":{}}]"#)
        .unwrap_err();
    assert!(error.to_string().contains("Arbitrary.Type"));
}

#[test]
fn raw_dotnet_dictionary_uses_explicit_key_registry() {
    let serializer = chat_value_object_serializer();
    let values = serializer.deserialize(DOTNET_GOLDEN).unwrap();
    let raw = serializer.serialize_dictionary(&values).unwrap();
    let restored = serializer.deserialize_compat(&raw).unwrap();
    assert_eq!(restored.len(), 7);
    assert_eq!(
        restored["Root"].downcast_ref::<MessageRoot>().unwrap().role,
        "@BE"
    );
    assert!(serializer
        .deserialize_compat(r#"{"Unregistered":{"value":"x"}}"#)
        .is_err());
}

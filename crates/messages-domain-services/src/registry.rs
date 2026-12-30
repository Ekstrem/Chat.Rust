use dtf_seedworks::{JsonEnvelopeValueObjectSerializer, ValueObjectTypeRegistry};
use messages_domain::{
    MessageAddressee, MessageAddresseeItem, MessageAttachments, MessageExtendedFields,
    MessageReadReceipt, MessageReceipts, MessageReply, MessageRoot, MessageText,
};

/// Stable aliases must match Chat.DomainServices.ChatValueObjectRegistry (.NET).
pub fn chat_value_object_registry() -> ValueObjectTypeRegistry {
    let mut registry = ValueObjectTypeRegistry::new();
    registry
        .register_at::<MessageRoot>("Root", "MessageRoot")
        .register_at::<MessageText>("Text", "MessageText")
        .register_at::<MessageAddressee>("To", "MessageAddressee")
        .register::<MessageAddresseeItem>("MessageAddresseeItem")
        .register_at::<MessageAttachments>("Attachments", "MessageAttachments")
        .register_at::<MessageReply>("Reply", "MessageReply")
        .register_at::<MessageExtendedFields>("ExtendedFields", "MessageExtendedFields")
        .register_at::<MessageReceipts>("ReadReceipts", "MessageReceipts")
        .register::<MessageReadReceipt>("MessageReadReceipt");
    registry
}

pub fn chat_value_object_serializer() -> JsonEnvelopeValueObjectSerializer {
    JsonEnvelopeValueObjectSerializer::new(chat_value_object_registry())
}

use dtf_seedworks::AnemicModel;
use uuid::Uuid;

use super::{
    MessageAddressee, MessageAttachments, MessageExtendedFields, MessageReadReceipt,
    MessageReceipts, MessageReply, MessageRoot, MessageText,
};

/// Complete immutable snapshot of a Message aggregate.
#[derive(Debug, Clone, AnemicModel)]
#[bounded_context = "crate::Chat"]
#[anemic_model(empty = "is_default")]
pub struct ChatAnemicModel {
    pub id: Uuid,
    pub version: i64,
    pub command_name: String,
    pub subject_name: String,
    pub correlation_token: Uuid,
    #[vo(key = "Root")]
    pub root: MessageRoot,
    #[vo(key = "Text")]
    pub text: MessageText,
    #[vo(key = "To")]
    pub addressee: MessageAddressee,
    #[vo(key = "Attachments")]
    pub attachments: MessageAttachments,
    #[vo(key = "Reply")]
    pub reply: MessageReply,
    #[vo(key = "ExtendedFields")]
    pub extended_fields: MessageExtendedFields,
    #[vo(key = "ReadReceipts")]
    pub read_receipts: MessageReceipts,
    /// Reproduces DefaultAnemicModel: no VO diff before the first command.
    pub is_default: bool,
}

impl ChatAnemicModel {
    /// Empty provider fallback with an empty value-object map.
    pub fn default_empty(id: Uuid) -> Self {
        Self::build(id, true)
    }

    /// Empty regular state used while constructing a candidate.
    pub fn new(id: Uuid) -> Self {
        Self::build(id, false)
    }

    fn build(id: Uuid, is_default: bool) -> Self {
        Self {
            id,
            version: 0,
            command_name: String::new(),
            subject_name: String::new(),
            correlation_token: Uuid::nil(),
            root: MessageRoot::empty(),
            text: MessageText::empty(),
            addressee: MessageAddressee::empty(),
            attachments: MessageAttachments::empty(),
            reply: MessageReply::new(None),
            extended_fields: MessageExtendedFields::empty(),
            read_receipts: MessageReceipts::empty(),
            is_default,
        }
    }

    pub fn reply_to(&self) -> Option<Uuid> {
        self.reply.to
    }

    pub fn receipt_items(&self) -> &[MessageReadReceipt] {
        &self.read_receipts.items
    }
}

impl Default for ChatAnemicModel {
    fn default() -> Self {
        Self::new(Uuid::new_v4())
    }
}

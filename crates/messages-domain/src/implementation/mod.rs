mod aggregate;
mod anemic_model;
mod attachments;
mod extended_fields;
mod message_root;
mod message_text;
mod read_receipts;
mod reply;

pub mod addressee;

pub use addressee::{MessageAddressee, MessageAddresseeItem};
pub use aggregate::{Aggregate, ArgumentException, ChatAggregate, ChatContractMode, ChatResult};
pub use anemic_model::ChatAnemicModel;
pub use attachments::MessageAttachments;
pub use extended_fields::MessageExtendedFields;
pub use message_root::MessageRoot;
pub use message_text::MessageText;
pub use read_receipts::{MessageReadReceipt, MessageReceipts};
pub use reply::MessageReply;

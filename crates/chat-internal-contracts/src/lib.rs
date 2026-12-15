//! Persistence and API-facing contracts shared by Chat layers.

use std::collections::BTreeMap;

use dtf_seedworks::ReadModel;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// .NET Guid(byte[]) compatibility, including little-endian first three fields.
pub fn deterministic_id(parts: &[&str]) -> Uuid {
    let digest = md5::compute(parts.join("|").as_bytes());
    Uuid::from_bytes_le(digest.into())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddresseeView {
    pub product: String,
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadReceiptView {
    pub product: String,
    pub role: String,
    pub moment: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "chat_domain::Chat"]
pub struct MessageReadModel {
    pub id: Uuid,
    pub product: String,
    pub role: String,
    pub timestamp: i64,
    pub to: Vec<AddresseeView>,
    pub text: String,
    pub attachments: Vec<Uuid>,
    pub reply_to: Option<Uuid>,
    pub extended_fields: BTreeMap<String, String>,
    pub read_receipts: Vec<ReadReceiptView>,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "chat_domain::Chat"]
pub struct InboxRowReadModel {
    pub id: Uuid,
    pub role: String,
    pub product: Option<String>,
    pub source_product: Option<String>,
    pub message_id: Uuid,
    pub from: String,
    pub text: String,
    pub timestamp: i64,
    pub version: i64,
    pub read_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "chat_domain::Chat"]
pub struct LastReadReadModel {
    pub id: Uuid,
    pub product: String,
    pub role: String,
    pub last_read_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxItemView {
    pub message_id: Uuid,
    pub product: String,
    pub from: String,
    pub timestamp: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    pub role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    pub since: Option<i64>,
    pub read_up_to: i64,
    pub store_version: i64,
    pub messages: Vec<InboxItemView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadCursorView {
    pub role: String,
    pub product: String,
    pub last_read_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectionCheckView {
    pub present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryItemView {
    pub message_id: Uuid,
    pub product: String,
    pub from: String,
    pub to: Vec<AddresseeView>,
    pub timestamp: i64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryView {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    pub since: i64,
    pub messages: Vec<SummaryItemView>,
}

/// Search response. Persistence metadata is internal to the Materialized View.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    pub id: Uuid,
    pub product: String,
    pub role: String,
    pub timestamp: i64,
    pub to: Vec<AddresseeView>,
    pub text: String,
    pub attachments: Vec<Uuid>,
    pub reply_to: Option<Uuid>,
    pub extended_fields: BTreeMap<String, String>,
    pub read_receipts: Vec<ReadReceiptView>,
}

impl From<MessageReadModel> for MessageView {
    fn from(row: MessageReadModel) -> Self {
        Self {
            id: row.id,
            product: row.product,
            role: row.role,
            timestamp: row.timestamp,
            to: row.to,
            text: row.text,
            attachments: row.attachments,
            reply_to: row.reply_to,
            extended_fields: row.extended_fields,
            read_receipts: row.read_receipts,
        }
    }
}

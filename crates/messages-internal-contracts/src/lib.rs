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
    #[serde(alias = "Product")] // .NET legacy read-model rows (PascalCase) — приём обоих регистров
    pub product: String,
    #[serde(alias = "Role")]
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadReceiptView {
    #[serde(alias = "Product")] // .NET legacy read-model rows (PascalCase)
    pub product: String,
    #[serde(alias = "Role")]
    pub role: String,
    #[serde(alias = "Moment")]
    pub moment: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "messages_domain::Chat"]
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
#[bounded_context = "messages_domain::Chat"]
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
#[bounded_context = "messages_domain::Chat"]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_dotnet_pascal_case_without_changing_camel_case_output() {
        let target: AddresseeView =
            serde_json::from_str(r#"{"Product":"Chat","Role":"@BE"}"#).unwrap();
        assert_eq!(target.product, "Chat");
        assert_eq!(target.role, "@BE");
        let camel: AddresseeView =
            serde_json::from_str(r#"{"product":"XDiary","role":"@LM"}"#).unwrap();
        assert_eq!(camel.product, "XDiary");
        let receipt: ReadReceiptView =
            serde_json::from_str(r#"{"Product":"Chat","Role":"@BE","Moment":1765000001000}"#)
                .unwrap();
        assert_eq!(receipt.moment, 1_765_000_001_000);
        let encoded = serde_json::to_string(&receipt).unwrap();
        assert!(encoded.contains("\"product\":\"Chat\""));
        assert!(encoded.contains("\"role\":\"@BE\""));
        assert!(encoded.contains("\"moment\":1765000001000"));
        assert!(!encoded.contains("\"Product\""));
        assert!(!encoded.contains("\"Role\""));
        assert!(!encoded.contains("\"Moment\""));
    }
}

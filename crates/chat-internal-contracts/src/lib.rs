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
    #[serde(alias = "Product")]
    pub product: String,
    #[serde(alias = "Role")]
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadReceiptView {
    #[serde(alias = "Product")]
    pub product: String,
    #[serde(alias = "Role")]
    pub role: String,
    #[serde(alias = "Moment")]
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
    use super::{AddresseeView, ReadReceiptView};

    #[test]
    fn addressee_view_deserializes_legacy_pascal_and_existing_camel_case() {
        let expected = AddresseeView {
            product: "Chat".into(),
            role: "@DO".into(),
        };

        let legacy: AddresseeView =
            serde_json::from_str(r#"{"Product":"Chat","Role":"@DO"}"#).unwrap();
        let camel: AddresseeView =
            serde_json::from_str(r#"{"product":"Chat","role":"@DO"}"#).unwrap();

        assert_eq!(legacy, expected);
        assert_eq!(camel, expected);
    }

    #[test]
    fn read_receipt_view_deserializes_legacy_pascal_and_existing_camel_case() {
        let expected = ReadReceiptView {
            product: "Chat".into(),
            role: "@DO".into(),
            moment: 123,
        };

        let legacy: ReadReceiptView =
            serde_json::from_str(r#"{"Product":"Chat","Role":"@DO","Moment":123}"#).unwrap();
        let camel: ReadReceiptView =
            serde_json::from_str(r#"{"product":"Chat","role":"@DO","moment":123}"#).unwrap();

        assert_eq!(legacy, expected);
        assert_eq!(camel, expected);
    }

    #[test]
    fn view_serialization_remains_camel_case() {
        let addressee = AddresseeView {
            product: "Chat".into(),
            role: "@DO".into(),
        };
        let receipt = ReadReceiptView {
            product: "Chat".into(),
            role: "@DO".into(),
            moment: 123,
        };

        assert_eq!(
            serde_json::to_string(&addressee).unwrap(),
            r#"{"product":"Chat","role":"@DO"}"#
        );
        assert_eq!(
            serde_json::to_string(&receipt).unwrap(),
            r#"{"product":"Chat","role":"@DO","moment":123}"#
        );
    }
}

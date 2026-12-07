use chrono::{DateTime, Utc};
use dtf_commandrepo_core::DomainEventEntry;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// BSON representation compatible with the .NET `DomainEventDocument`.
///
/// `ActedOnVersion` is an optional Rust extension used only as an atomic
/// optimistic-concurrency fence. Legacy .NET documents without it deserialize
/// normally. It is not part of [`DomainEventEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct DomainEventDocument {
    #[serde(rename = "_id", default, skip_serializing_if = "Option::is_none")]
    pub mongo_id: Option<bson::oid::ObjectId>,
    #[serde(with = "bson::serde_helpers::uuid_1_as_binary")]
    pub id: Uuid,
    pub version: i64,
    #[serde(with = "bson::serde_helpers::uuid_1_as_binary")]
    pub correlation_token: Uuid,
    pub bounded_context: String,
    pub command_name: String,
    pub subject_name: String,
    pub changed_value_objects_json: String,
    pub result: String,
    #[serde(with = "bson::serde_helpers::chrono_datetime_as_bson_datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acted_on_version: Option<i64>,
}

impl DomainEventDocument {
    /// Wraps a storage-neutral record for reads or legacy-compatible writes.
    /// The returned document has no concurrency extension; use the event store
    /// for optimistic-concurrency-safe appends.
    pub fn from_entry(entry: DomainEventEntry) -> Self {
        Self::from_entry_parts(entry, None)
    }

    pub(crate) fn for_append(entry: DomainEventEntry, acted_on_version: i64) -> Self {
        Self::from_entry_parts(entry, Some(acted_on_version))
    }

    fn from_entry_parts(entry: DomainEventEntry, acted_on_version: Option<i64>) -> Self {
        Self {
            mongo_id: None,
            id: entry.id,
            version: entry.version,
            correlation_token: entry.correlation_token,
            bounded_context: entry.bounded_context,
            command_name: entry.command_name,
            subject_name: entry.subject_name,
            changed_value_objects_json: entry.changed_value_objects_json,
            result: entry.result,
            created_at: entry.created_at,
            acted_on_version,
        }
    }

    pub fn to_entry(&self) -> DomainEventEntry {
        DomainEventEntry {
            id: self.id,
            version: self.version,
            correlation_token: self.correlation_token,
            bounded_context: self.bounded_context.clone(),
            command_name: self.command_name.clone(),
            subject_name: self.subject_name.clone(),
            changed_value_objects_json: self.changed_value_objects_json.clone(),
            result: self.result.clone(),
            created_at: self.created_at,
        }
    }

    pub fn into_entry(self) -> DomainEventEntry {
        DomainEventEntry {
            id: self.id,
            version: self.version,
            correlation_token: self.correlation_token,
            bounded_context: self.bounded_context,
            command_name: self.command_name,
            subject_name: self.subject_name,
            changed_value_objects_json: self.changed_value_objects_json,
            result: self.result,
            created_at: self.created_at,
        }
    }
}

#[cfg(test)]
mod tests {
    use bson::{Binary, Bson};
    use chrono::TimeZone;

    use super::*;

    fn entry() -> DomainEventEntry {
        DomainEventEntry {
            id: Uuid::parse_str("10000000-0000-0000-0000-000000000001").unwrap(),
            version: 42,
            correlation_token: Uuid::parse_str("20000000-0000-0000-0000-000000000002").unwrap(),
            bounded_context: "MappingTest".to_owned(),
            command_name: "Rename".to_owned(),
            subject_name: "@tester".to_owned(),
            changed_value_objects_json:
                r#"[{"key":"Name","type":"Name","payload":{"value":"Привет 😀"}}]"#.to_owned(),
            result: "WithWarnings".to_owned(),
            created_at: Utc.timestamp_millis_opt(1_700_000_000_123).unwrap(),
        }
    }

    #[test]
    fn bson_mapping_uses_dotnet_names_uuid_and_datetime() {
        let document = DomainEventDocument::for_append(entry(), 41);
        let bson = bson::to_document(&document).unwrap();

        assert!(!bson.contains_key("_id"));
        assert_eq!(bson.get_i64("Version"), Ok(42));
        assert_eq!(bson.get_i64("ActedOnVersion"), Ok(41));
        assert_eq!(bson.get_str("BoundedContext"), Ok("MappingTest"));
        assert_eq!(bson.get_str("Result"), Ok("WithWarnings"));
        assert!(matches!(bson.get("CreatedAt"), Some(Bson::DateTime(_))));
        for field in ["Id", "CorrelationToken"] {
            assert!(matches!(
                bson.get(field),
                Some(Bson::Binary(Binary {
                    subtype: bson::spec::BinarySubtype::Uuid,
                    ..
                }))
            ));
        }
        let query = bson::doc! {
            "Id": document.id,
            "CorrelationToken": document.correlation_token,
        };
        for field in ["Id", "CorrelationToken"] {
            assert!(matches!(
                query.get(field),
                Some(Bson::Binary(Binary {
                    subtype: bson::spec::BinarySubtype::Uuid,
                    ..
                }))
            ));
        }

        let decoded: DomainEventDocument = bson::from_document(bson).unwrap();
        assert_eq!(decoded.to_entry(), entry());
        assert_eq!(decoded.acted_on_version, Some(41));
    }

    #[test]
    fn legacy_document_without_internal_fields_roundtrips() {
        let document = DomainEventDocument::from_entry(entry());
        let bson = bson::to_document(&document).unwrap();
        assert!(!bson.contains_key("ActedOnVersion"));

        let decoded: DomainEventDocument = bson::from_document(bson).unwrap();
        assert_eq!(decoded.acted_on_version, None);
        assert_eq!(decoded.into_entry(), entry());
    }
}

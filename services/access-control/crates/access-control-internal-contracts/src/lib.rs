//! AccessControl persistence and API-facing contracts.

use access_control_domain::TopicKind;
use dtf_seedworks::ReadModel;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn deterministic_id(parts: &[&str]) -> Uuid {
    let digest = md5::compute(parts.join("|").as_bytes());
    Uuid::from_bytes_le(digest.into())
}

pub fn agent_access_id(product: &str, role: &str) -> Uuid {
    deterministic_id(&["agent_access", product, role])
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "access_control_domain::AccessControl"]
pub struct AgentAccessReadModel {
    pub id: Uuid,
    pub product: String,
    pub role: String,
    pub write_targets: Vec<AccessTargetReadModel>,
    pub read_targets: Vec<AccessTargetReadModel>,
    pub delegations: Vec<DelegationReadModel>,
    pub managers: Vec<String>,
    pub version: i64,
}

// Npgsql persisted PascalCase in the projection JSONB. Aliases apply only to
// these read models, not to the domain event envelope or the HTTP contracts.
// Serde rejects two spellings of the same field, even when one is null.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccessTargetReadModel {
    #[serde(alias = "Target")]
    pub target: String,
    #[serde(alias = "GrantedAt")]
    pub granted_at: i64,
    #[serde(default, alias = "ExpiresAt")]
    pub expires_at: i64,
    #[serde(alias = "RevokedAt")]
    pub revoked_at: Option<i64>,
    #[serde(alias = "Throttle")]
    pub throttle: Option<ThrottleReadModel>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrottleReadModel {
    #[serde(alias = "MaxPerHour")]
    pub max_per_hour: i32,
    #[serde(alias = "MaxPerWindow")]
    pub max_per_window: i32,
    #[serde(alias = "WindowMs")]
    pub window_ms: i64,
    #[serde(alias = "EscalationRole")]
    pub escalation_role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationReadModel {
    #[serde(alias = "Delegator")]
    pub delegator: String,
    #[serde(alias = "TopicKind")]
    pub topic_kind: TopicKind,
    #[serde(alias = "TopicId")]
    pub topic_id: String,
    #[serde(alias = "TopicProduct")]
    pub topic_product: String,
    #[serde(alias = "ExpiresAt")]
    pub expires_at: i64,
    #[serde(alias = "RevokedAt")]
    pub revoked_at: Option<i64>,
    #[serde(alias = "RevokedBy")]
    pub revoked_by: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "access_control_domain::AccessControl"]
pub struct DelegationAuditReadModel {
    pub id: Uuid,
    pub at: i64,
    pub actor: String,
    pub action: String,
    pub delegation: DelegationAuditEntry,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DelegationAuditEntry {
    #[serde(alias = "Delegator")]
    pub delegator: String,
    #[serde(alias = "Delegate")]
    pub delegate: String,
    #[serde(alias = "TopicKind")]
    pub topic_kind: TopicKind,
    #[serde(alias = "TopicId")]
    pub topic_id: String,
    #[serde(alias = "TopicProduct")]
    pub topic_product: String,
    #[serde(alias = "ExpiresAt")]
    pub expires_at: i64,
    #[serde(alias = "RevokedAt")]
    pub revoked_at: Option<i64>,
    #[serde(alias = "RevokedBy")]
    pub revoked_by: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerdictView {
    pub allowed: bool,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation_role: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RightsView {
    pub product: String,
    pub role: String,
    pub write_targets: Vec<AccessTargetView>,
    pub read_targets: Vec<AccessTargetView>,
    pub managers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessTargetView {
    pub target: String,
    pub granted_at: i64,
    pub expires_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub throttle: Option<ThrottleView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThrottleView {
    pub max_per_hour: i32,
    pub max_per_window: i32,
    pub window_ms: i64,
    pub escalation_role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationView {
    pub delegator: String,
    pub delegate: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
    pub expired: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dtf_seedworks::serde_json::{from_value, json, to_value, Value};

    #[test]
    fn dotnet_grant_retains_deadline_revocation_and_nested_limits() {
        let persisted = json!({
            "Target": "@Sink@Peer", "GrantedAt": 100, "ExpiresAt": 900, "RevokedAt": 200,
            "Throttle": {"MaxPerHour": 7, "MaxPerWindow": 3, "WindowMs": 60000, "EscalationRole": "@LM"}
        });
        let target = from_value::<AccessTargetReadModel>(persisted.clone()).unwrap();
        let camel = json!({
            "target": "@Sink@Peer", "grantedAt": 100, "expiresAt": 900, "revokedAt": 200,
            "throttle": {"maxPerHour": 7, "maxPerWindow": 3, "windowMs": 60000, "escalationRole": "@LM"}
        });
        assert_eq!(to_value(&target).unwrap(), camel);
        assert_eq!(from_value::<AccessTargetReadModel>(camel).unwrap(), target);

        for field in ["target", "grantedAt", "expiresAt", "revokedAt", "throttle"] {
            let mut ambiguous = persisted.clone();
            ambiguous[field] = match field {
                "target" => json!("Peer"),
                "grantedAt" | "expiresAt" => json!(9999),
                _ => Value::Null,
            };
            assert!(from_value::<AccessTargetReadModel>(ambiguous).is_err());
        }
        let mut ambiguous = persisted;
        ambiguous["Throttle"]["maxPerWindow"] = json!(999);
        assert!(from_value::<AccessTargetReadModel>(ambiguous).is_err());
    }

    #[test]
    fn missing_or_zero_expiry_stays_inactive_and_null_is_not_a_deadline() {
        let mut raw =
            json!({"Target": "Peer", "GrantedAt": 100, "RevokedAt": null, "Throttle": null});
        let missing = from_value::<AccessTargetReadModel>(raw.clone()).unwrap();
        assert_eq!(missing.expires_at, 0);
        raw["ExpiresAt"] = json!(0);
        assert_eq!(
            from_value::<AccessTargetReadModel>(raw.clone()).unwrap(),
            missing
        );
        raw["ExpiresAt"] = Value::Null;
        assert!(from_value::<AccessTargetReadModel>(raw).is_err());
    }

    #[test]
    fn dotnet_delegation_and_audit_keep_the_revocation() {
        let mut raw = json!({
            "Delegator": "@A@Chat", "TopicKind": 1, "TopicId": "t", "TopicProduct": "Chat",
            "ExpiresAt": 900, "RevokedAt": 200, "RevokedBy": "@LM@Chat"
        });
        let delegation = from_value::<DelegationReadModel>(raw.clone()).unwrap();
        assert_eq!(delegation.revoked_at, Some(200));
        assert_eq!(delegation.revoked_by.as_deref(), Some("@LM@Chat"));
        raw["Delegate"] = json!("@B@Chat");
        let audit = from_value::<DelegationAuditEntry>(raw.clone()).unwrap();
        let mut expected = to_value(delegation).unwrap();
        expected["delegate"] = json!("@B@Chat");
        assert_eq!(to_value(audit).unwrap(), expected);
        raw["revokedAt"] = Value::Null;
        assert!(from_value::<DelegationAuditEntry>(raw).is_err());
    }
}

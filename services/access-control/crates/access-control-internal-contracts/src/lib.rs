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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccessTargetReadModel {
    pub target: String,
    pub granted_at: i64,
    #[serde(default)]
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
    pub throttle: Option<ThrottleReadModel>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThrottleReadModel {
    pub max_per_hour: i32,
    pub max_per_window: i32,
    pub window_ms: i64,
    pub escalation_role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DelegationReadModel {
    pub delegator: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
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
#[serde(rename_all = "camelCase")]
pub struct DelegationAuditEntry {
    pub delegator: String,
    pub delegate: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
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

//! Agents persistence identity and HTTP-facing DTOs.

use dtf_seedworks::ReadModel;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn deterministic_id(parts: &[&str]) -> Uuid {
    let digest = md5::compute(parts.join("|").as_bytes());
    Uuid::from_bytes_le(digest.into())
}

pub fn agent_id(product: &str, role: &str) -> Uuid {
    deterministic_id(&["agent", product, role])
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ReadModel)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "agents_domain::Agents"]
pub struct AgentReadModel {
    pub id: Uuid,
    pub product: String,
    pub role: String,
    pub session_id: Option<String>,
    pub registered_at: Option<i64>,
    pub state: String,
    pub version: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentOperationResult {
    pub success: bool,
    pub agent_id: Uuid,
    pub reasons: Vec<String>,
}

/// Canonical durable registration data. Credentials are deliberately API-only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRegistrationReceipt {
    pub agent_id: Uuid,
    pub product: String,
    pub role: String,
    pub session_id: String,
    pub warnings: Vec<String>,
    pub committed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentView {
    pub product: String,
    pub role: String,
    pub registered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered_at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub product: String,
    pub role: String,
    pub session_id: String,
    pub registered_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRegistryEvent {
    pub event_id: Uuid,
    pub event_type: String,
    pub occurred_at: i64,
    pub version: i64,
    pub product: String,
    pub role: String,
    pub session_id: Option<String>,
    pub registered_at: Option<i64>,
    pub correlation_id: Option<Uuid>,
}

impl AgentRegistryEvent {
    pub const REGISTERED_TYPE: &'static str = "chat.agent-registered.v1";
    pub const DEREGISTERED_TYPE: &'static str = "chat.agent-deregistered.v1";
}

use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequest {
    #[serde(default)]
    pub correlation_token: Uuid,
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub session_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCommandRequest {
    #[serde(default)]
    pub correlation_token: Uuid,
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductRoleQuery {
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub role: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductQuery {
    pub product: Option<String>,
}

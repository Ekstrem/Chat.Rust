use agents_internal_contracts::{AgentOperationResult, AgentRegistrationReceipt};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::IssuedSessionAccess;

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
    #[serde(default)]
    pub session_name: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterResponse {
    success: bool,
    agent_id: Uuid,
    reasons: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    access_expires_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    registration_committed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'static str>,
}

impl RegisterResponse {
    fn empty(success: bool, agent_id: Uuid, reasons: Vec<String>) -> Self {
        Self {
            success,
            agent_id,
            reasons,
            session_id: None,
            access_token: None,
            access_expires_at: None,
            registration_committed: None,
            error_code: None,
        }
    }

    pub(crate) fn issued(receipt: AgentRegistrationReceipt, issued: IssuedSessionAccess) -> Self {
        Self {
            success: true,
            agent_id: receipt.agent_id,
            reasons: receipt.warnings,
            session_id: Some(receipt.session_id),
            access_token: Some(issued.token),
            access_expires_at: Some(issued.access_expires_at),
            registration_committed: None,
            error_code: None,
        }
    }

    pub(crate) fn issuer_unavailable(receipt: AgentRegistrationReceipt) -> Self {
        Self {
            success: true,
            agent_id: receipt.agent_id,
            reasons: vec!["регистрация сохранена; JWT временно недоступен".into()],
            session_id: Some(receipt.session_id),
            access_token: None,
            access_expires_at: None,
            registration_committed: Some(receipt.committed),
            error_code: Some("access-token-unavailable"),
        }
    }

    pub(crate) fn rejected(result: AgentOperationResult) -> Self {
        Self::empty(result.success, result.agent_id, result.reasons)
    }

    pub(crate) fn invalid_mapping() -> Self {
        let mut response = Self::empty(false, Uuid::nil(), vec!["invalid session mapping".into()]);
        response.error_code = Some("invalid-session-mapping");
        response
    }

    pub(crate) fn session_access_unavailable() -> Self {
        let mut response = Self::empty(
            false,
            Uuid::nil(),
            vec!["session access issuer is unavailable".into()],
        );
        response.error_code = Some("session-access-unavailable");
        response
    }

    pub(crate) fn correlation_conflict(agent_id: Uuid) -> Self {
        let mut response = Self::empty(
            false,
            agent_id,
            vec!["correlation token уже принадлежит другой регистрации".into()],
        );
        response.error_code = Some("correlation-conflict");
        response
    }

    pub(crate) fn superseded(agent_id: Uuid) -> Self {
        let mut response = Self::empty(
            false,
            agent_id,
            vec!["registration was superseded by a later session change".into()],
        );
        response.error_code = Some("registration-superseded");
        response
    }
}

/// Client cutoff has no server clock-skew allowance.
pub fn client_access_is_usable(now_ms: u64, access_expires_at: u64) -> bool {
    now_ms < access_expires_at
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn legacy_request_and_response_keep_the_original_token_free_shape() {
        let request: RegisterRequest = serde_json::from_value(json!({
            "correlationToken": Uuid::new_v4(),
            "product": "Chat",
            "role": "@MRD",
            "sessionId": "runtime-1"
        }))
        .unwrap();
        assert_eq!(request.session_name, None);
        let response = serde_json::to_value(AgentOperationResult {
            success: true,
            agent_id: Uuid::new_v4(),
            reasons: Vec::new(),
        })
        .unwrap();
        let keys = response.as_object().unwrap().keys().collect::<Vec<_>>();
        assert_eq!(keys.len(), 3);
        for key in ["success", "agentId", "reasons"] {
            assert!(response.get(key).is_some());
        }
        assert!(response.get("accessToken").is_none());
        assert!(response.get("accessExpiresAt").is_none());
    }

    #[test]
    fn credential_errors_omit_instead_of_nulling_token_properties() {
        for response in [
            RegisterResponse::invalid_mapping(),
            RegisterResponse::session_access_unavailable(),
            RegisterResponse::correlation_conflict(Uuid::new_v4()),
            RegisterResponse::superseded(Uuid::new_v4()),
            RegisterResponse::issuer_unavailable(AgentRegistrationReceipt {
                agent_id: Uuid::new_v4(),
                product: "Chat".into(),
                role: "@MRD".into(),
                session_id: "runtime".into(),
                warnings: Vec::new(),
                committed: true,
            }),
        ] {
            let value = serde_json::to_value(response).unwrap();
            assert!(value.get("accessToken").is_none());
            assert!(value.get("accessExpiresAt").is_none());
        }
    }

    #[test]
    fn client_stops_at_access_expiry_without_clock_skew() {
        let expires_at = 1_700_000_000_000;
        assert!(client_access_is_usable(expires_at - 1, expires_at));
        assert!(!client_access_is_usable(expires_at, expires_at));
        assert!(!client_access_is_usable(expires_at + 1, expires_at));
    }
}

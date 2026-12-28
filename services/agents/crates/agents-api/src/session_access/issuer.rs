use std::time::{SystemTime, UNIX_EPOCH};

use agents_internal_contracts::AgentRegistrationReceipt;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde::Serialize;
use uuid::Uuid;

pub const DEFAULT_SESSION_ACCESS_TTL_SECONDS: u64 = 7_200;
pub const MAX_SESSION_ACCESS_TTL_SECONDS: u64 = 7_200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionAccessIssuerError;

impl std::fmt::Display for SessionAccessIssuerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("session access issuer is unavailable")
    }
}

impl std::error::Error for SessionAccessIssuerError {}

pub trait SessionCredentialIssuer: Send + Sync {
    fn issue(
        &self,
        receipt: &AgentRegistrationReceipt,
    ) -> Result<IssuedSessionAccess, SessionAccessIssuerError>;
}

pub struct SessionTokenIssuer {
    key: EncodingKey,
    ttl_seconds: u64,
}

impl SessionTokenIssuer {
    pub fn new(signing_key: &str, ttl_seconds: u64) -> Result<Self, SessionAccessIssuerError> {
        if signing_key.trim().is_empty()
            || signing_key.len() < 32
            || ttl_seconds == 0
            || ttl_seconds > MAX_SESSION_ACCESS_TTL_SECONDS
        {
            return Err(SessionAccessIssuerError);
        }
        Ok(Self {
            key: EncodingKey::from_secret(signing_key.as_bytes()),
            ttl_seconds,
        })
    }

    pub fn issue_at(
        &self,
        receipt: &AgentRegistrationReceipt,
        now_seconds: u64,
    ) -> Result<IssuedSessionAccess, SessionAccessIssuerError> {
        let exp = now_seconds
            .checked_add(self.ttl_seconds)
            .ok_or(SessionAccessIssuerError)?;
        let access_expires_at = exp.checked_mul(1_000).ok_or(SessionAccessIssuerError)?;
        let claims = SessionClaims {
            iss: "chat",
            aud: "chat",
            product: &receipt.product,
            role: &receipt.role,
            session_id: &receipt.session_id,
            kind: "agent",
            iat: now_seconds,
            exp,
            jti: Uuid::new_v4(),
        };
        let token = encode(&Header::new(Algorithm::HS256), &claims, &self.key)
            .map_err(|_| SessionAccessIssuerError)?;
        Ok(IssuedSessionAccess {
            token,
            access_expires_at,
        })
    }
}

impl SessionCredentialIssuer for SessionTokenIssuer {
    fn issue(
        &self,
        receipt: &AgentRegistrationReceipt,
    ) -> Result<IssuedSessionAccess, SessionAccessIssuerError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| SessionAccessIssuerError)?
            .as_secs();
        self.issue_at(receipt, now)
    }
}

pub struct IssuedSessionAccess {
    pub token: String,
    pub access_expires_at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionClaims<'a> {
    iss: &'a str,
    aud: &'a str,
    product: &'a str,
    role: &'a str,
    session_id: &'a str,
    kind: &'a str,
    iat: u64,
    exp: u64,
    jti: Uuid,
}

#[cfg(test)]
mod tests {
    use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
    use serde_json::Value;

    use super::*;

    const KEY: &str = "session-access-test-key-with-32-bytes";

    fn receipt() -> AgentRegistrationReceipt {
        AgentRegistrationReceipt {
            agent_id: Uuid::new_v4(),
            product: "Chat".into(),
            role: "@MRD".into(),
            session_id: "runtime-session".into(),
            warnings: Vec::new(),
            committed: true,
        }
    }

    #[test]
    fn issuer_emits_exact_claims_fresh_jti_and_unix_milliseconds() {
        let issuer = SessionTokenIssuer::new(KEY, 1_800).unwrap();
        let issued = issuer.issue_at(&receipt(), 1_700_000_000).unwrap();
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&["chat"]);
        validation.set_audience(&["chat"]);
        validation.validate_exp = false;
        let claims = decode::<Value>(
            &issued.token,
            &DecodingKey::from_secret(KEY.as_bytes()),
            &validation,
        )
        .unwrap()
        .claims;
        assert_eq!(claims["iss"], "chat");
        assert_eq!(claims["aud"], "chat");
        assert_eq!(claims["product"], "Chat");
        assert_eq!(claims["role"], "@MRD");
        assert_eq!(claims["sessionId"], "runtime-session");
        assert_eq!(claims["kind"], "agent");
        assert_eq!(claims["iat"], 1_700_000_000);
        assert_eq!(claims["exp"], 1_700_001_800);
        assert_eq!(issued.access_expires_at, 1_700_001_800_000);
        assert_ne!(issued.access_expires_at, 1_700_001_800);
        assert!(claims["jti"].as_str().is_some_and(|jti| !jti.is_empty()));

        let second = issuer.issue_at(&receipt(), 1_700_000_000).unwrap();
        let second_claims = decode::<Value>(
            &second.token,
            &DecodingKey::from_secret(KEY.as_bytes()),
            &validation,
        )
        .unwrap()
        .claims;
        assert_ne!(claims["jti"], second_claims["jti"]);
        assert_ne!(issued.token, second.token);
    }

    #[test]
    fn issuer_rejects_short_keys_and_out_of_range_ttl() {
        assert!(SessionTokenIssuer::new("short", 60).is_err());
        assert!(SessionTokenIssuer::new(KEY, 0).is_err());
        assert!(SessionTokenIssuer::new(KEY, 7_201).is_err());
        assert!(SessionTokenIssuer::new(KEY, 7_200).is_ok());
    }
}

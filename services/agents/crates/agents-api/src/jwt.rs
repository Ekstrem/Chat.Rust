use axum::http::{header::AUTHORIZATION, HeaderMap};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentsAuthError;

impl std::fmt::Display for AgentsAuthError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "Agents HS256 signing key must be nonblank and contain at least 32 UTF-8 bytes",
        )
    }
}
impl std::error::Error for AgentsAuthError {}

#[derive(Clone)]
pub enum AgentsAuth {
    Required(JwtVerifier),
    Optional(JwtVerifier),
    Bypass,
}

#[derive(Clone)]
pub struct JwtVerifier {
    key: DecodingKey,
    validation: Validation,
}

#[derive(Debug, Clone)]
pub struct AgentsIdentity {
    pub product: String,
    pub role: String,
    pub is_service: bool,
    pub bypass: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSender {
    pub product: String,
    pub role: String,
    pub bearer: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSenderError {
    Unauthorized,
    Forbidden,
}

impl AgentsIdentity {
    fn bypass() -> Self {
        Self {
            product: String::new(),
            role: String::new(),
            is_service: false,
            bypass: true,
        }
    }
    pub fn actor(&self) -> String {
        if self.bypass {
            "@LM@Chat".into()
        } else {
            format!("{}@{}", self.role, self.product)
        }
    }
    pub fn is_lm(&self) -> bool {
        self.role.eq_ignore_ascii_case("@LM")
    }
    pub fn is_owner(&self) -> bool {
        self.role.eq_ignore_ascii_case("@EX")
    }
}

impl AgentsAuth {
    pub fn required(signing_key: &str) -> Result<Self, AgentsAuthError> {
        Ok(Self::Required(JwtVerifier::new(signing_key)?))
    }
    pub fn optional(signing_key: &str) -> Result<Self, AgentsAuthError> {
        Ok(Self::Optional(JwtVerifier::new(signing_key)?))
    }
    pub fn identify(&self, headers: &HeaderMap) -> Option<AgentsIdentity> {
        match self {
            Self::Bypass => Some(AgentsIdentity::bypass()),
            Self::Required(verifier) | Self::Optional(verifier) => verifier.identify(headers),
        }
    }

    pub fn identify_sender(&self, headers: &HeaderMap) -> Result<AgentSender, AgentSenderError> {
        let identity = self
            .identify(headers)
            .filter(|identity| !identity.bypass)
            .ok_or(AgentSenderError::Unauthorized)?;
        if identity.is_service {
            return Err(AgentSenderError::Forbidden);
        }
        if identity.product.trim().is_empty() || identity.role.trim().is_empty() {
            return Err(AgentSenderError::Unauthorized);
        }
        let bearer = bearer(headers).ok_or(AgentSenderError::Unauthorized)?;
        Ok(AgentSender {
            product: identity.product,
            role: identity.role,
            bearer: bearer.to_owned(),
        })
    }
}

impl JwtVerifier {
    fn new(signing_key: &str) -> Result<Self, AgentsAuthError> {
        if signing_key.len() < 32 || signing_key.trim().is_empty() {
            return Err(AgentsAuthError);
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.set_issuer(&["chat"]);
        validation.set_audience(&["chat"]);
        validation.leeway = 30;
        validation.validate_exp = true;
        validation.validate_nbf = true;
        Ok(Self {
            key: DecodingKey::from_secret(signing_key.as_bytes()),
            validation,
        })
    }

    fn identify(&self, headers: &HeaderMap) -> Option<AgentsIdentity> {
        let claims = decode::<Claims>(bearer(headers)?, &self.key, &self.validation)
            .ok()?
            .claims;
        if claims.nbf.is_some_and(|nbf| nbf > claims.exp) {
            return None;
        }
        let is_service = claims
            .kind
            .and_then(ClaimString::first)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("service"));
        let product = claims
            .product
            .and_then(ClaimString::first)
            .unwrap_or_default();
        let role = claims
            .role
            .and_then(ClaimString::first)
            .or_else(|| claims.name_identifier.and_then(ClaimString::first))?;
        if role.trim().is_empty() || (!is_service && product.trim().is_empty()) {
            return None;
        }
        Some(AgentsIdentity {
            product,
            role,
            is_service,
            bypass: false,
        })
    }
}

#[derive(Deserialize)]
struct Claims {
    product: Option<ClaimString>,
    role: Option<ClaimString>,
    #[serde(rename = "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/nameidentifier")]
    name_identifier: Option<ClaimString>,
    kind: Option<ClaimString>,
    exp: u64,
    nbf: Option<u64>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ClaimString {
    One(String),
    Many(Vec<String>),
}
impl ClaimString {
    fn first(self) -> Option<String> {
        match self {
            Self::One(value) => Some(value),
            Self::Many(values) => values.into_iter().next(),
        }
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let mut supplied = headers.get_all(AUTHORIZATION).iter();
    let value = supplied.next()?.to_str().ok()?;
    if supplied.next().is_some() {
        return None;
    }
    let (scheme, token) = value.split_once(' ')?;
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case("Bearer")
        || token.is_empty()
        || token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte == b',')
    {
        return None;
    }
    Some(token)
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use axum::http::HeaderValue;
    use jsonwebtoken::{encode, EncodingKey, Header};
    use serde_json::json;

    use super::*;

    const KEY: &str = "agents-sender-fixture-key-32-bytes-long";
    const OTHER_KEY: &str = "agents-sender-other-key-32-bytes-long";

    #[test]
    fn sender_auth_accepts_agent_and_forwards_same_bearer() {
        let token = token(KEY, Some("XDiary"), Some("@BE"), Some("agent"), 600);
        let headers = bearer_headers(&token);
        let sender = AgentsAuth::required(KEY)
            .unwrap()
            .identify_sender(&headers)
            .unwrap();
        assert_eq!(sender.product, "XDiary");
        assert_eq!(sender.role, "@BE");
        assert_eq!(sender.bearer, token);
    }

    #[test]
    fn sender_auth_rejects_missing_invalid_expired_and_missing_claims() {
        let required = AgentsAuth::required(KEY).unwrap();
        assert_eq!(
            required.identify_sender(&HeaderMap::new()),
            Err(AgentSenderError::Unauthorized)
        );
        for token in [
            "invalid".to_owned(),
            token(OTHER_KEY, Some("Chat"), Some("@BE"), Some("agent"), 600),
            token(KEY, Some("Chat"), Some("@BE"), Some("agent"), -120),
            token(KEY, None, Some("@BE"), Some("agent"), 600),
            token(KEY, Some("Chat"), None, Some("agent"), 600),
            token(KEY, Some(" "), Some("@BE"), Some("agent"), 600),
            token(KEY, Some("Chat"), Some(" "), Some("agent"), 600),
        ] {
            assert_eq!(
                required.identify_sender(&bearer_headers(&token)),
                Err(AgentSenderError::Unauthorized)
            );
        }
        assert_eq!(
            AgentsAuth::optional(KEY)
                .unwrap()
                .identify_sender(&HeaderMap::new()),
            Err(AgentSenderError::Unauthorized)
        );
        assert_eq!(
            AgentsAuth::Bypass.identify_sender(&HeaderMap::new()),
            Err(AgentSenderError::Unauthorized)
        );
    }

    #[test]
    fn sender_auth_rejects_service_and_multiple_credentials() {
        let required = AgentsAuth::required(KEY).unwrap();
        let service = token(KEY, Some("Chat"), Some("@Messages"), Some("service"), 600);
        assert_eq!(
            required.identify_sender(&bearer_headers(&service)),
            Err(AgentSenderError::Forbidden)
        );
        let agent = token(KEY, Some("Chat"), Some("@BE"), Some("agent"), 600);
        let mut headers = bearer_headers(&agent);
        headers.append(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {agent}")).unwrap(),
        );
        assert_eq!(
            required.identify_sender(&headers),
            Err(AgentSenderError::Unauthorized)
        );
    }

    fn bearer_headers(token: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        headers
    }

    fn token(
        key: &str,
        product: Option<&str>,
        role: Option<&str>,
        kind: Option<&str>,
        expires_in: i64,
    ) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        // Negative offsets produce already-expired tokens; positive ones stay valid.
        let exp = now + expires_in;
        encode(
            &Header::new(Algorithm::HS256),
            &json!({
                "iss":"chat", "aud":"chat", "exp":exp,
                "product":product, "role":role, "kind":kind,
            }),
            &EncodingKey::from_secret(key.as_bytes()),
        )
        .unwrap()
    }
}

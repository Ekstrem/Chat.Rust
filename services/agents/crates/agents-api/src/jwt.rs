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
    use axum::http::HeaderValue;
    use jsonwebtoken::{encode, get_current_timestamp, EncodingKey, Header};
    use serde_json::json;

    use super::*;

    const KEY: &str = "agents-validator-test-key-with-32-bytes";

    fn identity_at(auth: &AgentsAuth, token: &str) -> Option<AgentsIdentity> {
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        auth.identify(&headers)
    }

    fn agent_token(exp: u64) -> String {
        encode(
            &Header::new(Algorithm::HS256),
            &json!({
                "iss":"chat", "aud":"chat", "iat":exp-60, "exp":exp,
                "product":"Chat", "role":"@MRD", "sessionId":"runtime", "kind":"agent"
            }),
            &EncodingKey::from_secret(KEY.as_bytes()),
        )
        .unwrap()
    }

    #[test]
    fn existing_server_validator_keeps_thirty_second_expiry_leeway() {
        let auth = AgentsAuth::required(KEY).unwrap();
        let now = get_current_timestamp();
        assert!(
            identity_at(&auth, &agent_token(now - 29)).is_some(),
            "server accepts at now=exp+29"
        );
        assert!(
            identity_at(&auth, &agent_token(now - 31)).is_none(),
            "server rejects at now=exp+31"
        );
    }
}

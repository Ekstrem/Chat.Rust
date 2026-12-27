use axum::http::{header::AUTHORIZATION, HeaderMap};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

const CHAT: &str = "chat";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessAuthError;

impl std::fmt::Display for AccessAuthError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "AccessControl HS256 signing key must be nonblank and contain at least 32 UTF-8 bytes",
        )
    }
}

impl std::error::Error for AccessAuthError {}

#[derive(Clone)]
pub enum AccessAuth {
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
pub struct AccessIdentity {
    pub product: String,
    pub role: String,
    pub is_service: bool,
    pub bypass: bool,
}

impl AccessIdentity {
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
            "@LM@Chat".to_owned()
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

    pub fn is_same_agent(&self, product: &str, role: &str) -> bool {
        self.bypass
            || (!self.is_service && self.product == product && self.role.eq_ignore_ascii_case(role))
    }
}

impl AccessAuth {
    pub fn required(signing_key: &str) -> Result<Self, AccessAuthError> {
        Ok(Self::Required(JwtVerifier::new(signing_key)?))
    }

    pub fn optional(signing_key: &str) -> Result<Self, AccessAuthError> {
        Ok(Self::Optional(JwtVerifier::new(signing_key)?))
    }

    pub fn identify(&self, headers: &HeaderMap) -> Option<AccessIdentity> {
        match self {
            Self::Bypass => Some(AccessIdentity::bypass()),
            Self::Required(verifier) | Self::Optional(verifier) => verifier.identify(headers),
        }
    }
}

impl JwtVerifier {
    fn new(signing_key: &str) -> Result<Self, AccessAuthError> {
        if signing_key.len() < 32 || signing_key.trim().is_empty() {
            return Err(AccessAuthError);
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.set_issuer(&[CHAT]);
        validation.set_audience(&[CHAT]);
        validation.leeway = 30;
        validation.validate_exp = true;
        validation.validate_nbf = true;
        Ok(Self {
            key: DecodingKey::from_secret(signing_key.as_bytes()),
            validation,
        })
    }

    fn identify(&self, headers: &HeaderMap) -> Option<AccessIdentity> {
        let claims = decode::<Claims>(bearer(headers)?, &self.key, &self.validation)
            .ok()?
            .claims;
        if claims.nbf.is_some_and(|nbf| nbf > claims.exp) {
            return None;
        }
        let product = claims.product.and_then(ClaimString::first)?;
        let role = claims
            .role
            .and_then(ClaimString::first)
            .or_else(|| claims.name_identifier.and_then(ClaimString::first))?;
        if product.trim().is_empty() || role.trim().is_empty() {
            return None;
        }
        let is_service = claims
            .kind
            .and_then(ClaimString::first)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("service"));
        Some(AccessIdentity {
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

    const KEY: &str = "access-control-fixture-key-32-bytes-long";
    const OTHER: &str = "access-control-other-key-32-bytes-long";

    fn token(key: &str, kind: &str) -> String {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        encode(
            &Header::new(Algorithm::HS256),
            &json!({
                "iss": "chat", "aud": "chat", "exp": now + 60,
                "product": "Chat", "role": "@BE", "kind": kind,
            }),
            &EncodingKey::from_secret(key.as_bytes()),
        )
        .unwrap()
    }

    #[test]
    fn accepts_service_claims_and_rejects_invalid_credentials() {
        let auth = AccessAuth::required(KEY).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", token(KEY, "service"))).unwrap(),
        );
        let identity = auth.identify(&headers).unwrap();
        assert!(identity.is_service);
        assert_eq!(identity.actor(), "@BE@Chat");
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {}", token(OTHER, "agent"))).unwrap(),
        );
        assert!(auth.identify(&headers).is_none());
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Basic value"));
        assert!(auth.identify(&headers).is_none());
    }

    #[test]
    fn bypass_is_explicit_and_optional_does_not_open_access_routes() {
        assert!(
            AccessAuth::Bypass
                .identify(&HeaderMap::new())
                .unwrap()
                .bypass
        );
        assert!(AccessAuth::optional(KEY)
            .unwrap()
            .identify(&HeaderMap::new())
            .is_none());
        assert!(AccessAuth::required("short").is_err());
    }
}

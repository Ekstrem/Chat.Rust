//! JWT validation for the Budget CQRS Messages host.

use axum::http::{header::AUTHORIZATION, HeaderMap};
use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

const CHAT: &str = "chat";
const MIN_HS256_KEY_BYTES: usize = 32;
const CLOCK_SKEW_SECONDS: u64 = 30;

pub(crate) struct JwtVerifier {
    key: DecodingKey,
    validation: Validation,
}

/// The configured key is blank or shorter than the minimum HS256 key size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetCqrsAuthError;

impl std::fmt::Display for BudgetCqrsAuthError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(
            "Messages HS256 signing key must be nonblank and contain at least 32 UTF-8 bytes",
        )
    }
}

impl std::error::Error for BudgetCqrsAuthError {}

#[derive(Deserialize)]
struct Claims {
    product: Option<ClaimString>,
    role: Option<ClaimString>,
    // MapInboundClaims=false: only the literal claim indexed by ClaimTypes.NameIdentifier
    // is a fallback. In particular, do not infer a role from a conventional `sub`.
    #[serde(rename = "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/nameidentifier")]
    name_identifier: Option<ClaimString>,
    kind: Option<ClaimString>,
    exp: u64,
    nbf: Option<u64>,
}

// JwtBearer materializes strings and array elements as claims; FindFirst
// selects the first such value if a claim has multiple string values.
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

pub(crate) struct VerifiedIdentity {
    pub(crate) product: String,
    pub(crate) role: String,
    pub(crate) is_service: bool,
}

impl JwtVerifier {
    pub(crate) fn new(signing_key: &str) -> Result<Self, BudgetCqrsAuthError> {
        if signing_key.len() < MIN_HS256_KEY_BYTES || signing_key.trim().is_empty() {
            return Err(BudgetCqrsAuthError);
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.set_issuer(&[CHAT]);
        validation.set_audience(&[CHAT]);
        validation.leeway = CLOCK_SKEW_SECONDS;
        validation.validate_exp = true;
        validation.validate_nbf = true;
        Ok(Self {
            // .NET uses Encoding.UTF8.GetBytes on the literal setting. Do not
            // normalize, trim or interpret it as hexadecimal/base64 material.
            key: DecodingKey::from_secret(signing_key.as_bytes()),
            validation,
        })
    }

    pub(crate) fn identify(&self, headers: &HeaderMap) -> Option<VerifiedIdentity> {
        // Do not surface decoder errors, claims or credentials in logs or responses.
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
        Some(VerifiedIdentity {
            product,
            role,
            is_service,
        })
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
    use serde_json::{json, Value};

    use super::*;

    const KEY: &str = " fixture-only UTF-8 signing key é ";
    const OTHER_KEY: &str = " a different fixture-only signing key ";
    const NAME_IDENTIFIER: &str =
        "http://schemas.xmlsoap.org/ws/2005/05/identity/claims/nameidentifier";

    fn now() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
    }

    fn fixture(now: u64) -> Value {
        json!({"product": "Chat", "role": "@BE", "iss": "chat", "aud": "chat", "exp": now + 600})
    }

    fn signed(claims: &Value, algorithm: Algorithm, key: &str) -> HeaderMap {
        let jwt = encode(
            &Header::new(algorithm),
            claims,
            &EncodingKey::from_secret(key.as_bytes()),
        )
        .unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("bEaReR {jwt}")).unwrap(),
        );
        headers
    }

    #[test]
    fn accepts_dotnet_claims_and_literal_utf8_key() {
        let auth = JwtVerifier::new(KEY).unwrap();
        let time = now();
        let mut claims = fixture(time);
        claims["aud"] = json!(["other", "chat"]);
        claims["role"] = json!(["@BE", "@TE"]);
        let identity = auth
            .identify(&signed(&claims, Algorithm::HS256, KEY))
            .unwrap();
        assert_eq!(identity.product, "Chat");
        assert_eq!(identity.role, "@BE");
        assert!(!identity.is_service);
        assert!(auth
            .identify(&signed(&claims, Algorithm::HS256, KEY.trim()))
            .is_none());

        claims.as_object_mut().unwrap().remove("role");
        claims["sub"] = json!("@WRONG");
        assert!(auth
            .identify(&signed(&claims, Algorithm::HS256, KEY))
            .is_none());
        claims[NAME_IDENTIFIER] = json!("@service");
        claims["kind"] = json!("sErViCe");
        let identity = auth
            .identify(&signed(&claims, Algorithm::HS256, KEY))
            .unwrap();
        assert_eq!(identity.role, "@service");
        assert!(identity.is_service);
    }

    #[test]
    fn requires_signature_algorithm_audience_issuer_expiry_and_identity() {
        let auth = JwtVerifier::new(KEY).unwrap();
        let valid = fixture(now());
        assert!(auth
            .identify(&signed(&valid, Algorithm::HS256, OTHER_KEY))
            .is_none());
        assert!(auth
            .identify(&signed(&valid, Algorithm::HS384, KEY))
            .is_none());
        for (claim, value) in [
            ("iss", json!("elsewhere")),
            ("aud", json!("elsewhere")),
            ("role", json!("  ")),
            ("product", json!("  ")),
        ] {
            let mut invalid = valid.clone();
            invalid[claim] = value;
            assert!(
                auth.identify(&signed(&invalid, Algorithm::HS256, KEY))
                    .is_none(),
                "{claim}"
            );
        }
        for claim in ["iss", "aud", "exp", "product", "role"] {
            let mut invalid = valid.clone();
            invalid.as_object_mut().unwrap().remove(claim);
            assert!(
                auth.identify(&signed(&invalid, Algorithm::HS256, KEY))
                    .is_none(),
                "{claim}"
            );
        }
    }

    #[test]
    fn checks_expiration_and_optional_not_before_with_clock_skew() {
        let auth = JwtVerifier::new(KEY).unwrap();
        let time = now();
        for (exp, nbf, expected) in [
            (time - 10, None, true),
            (time - 60, None, false),
            (time + 60, Some(time + 15), true),
            (time + 600, Some(time + 60), false),
            (time + 10, Some(time + 15), false),
        ] {
            let mut claims = fixture(time);
            claims["exp"] = json!(exp);
            if let Some(nbf) = nbf {
                claims["nbf"] = json!(nbf);
            }
            assert_eq!(
                auth.identify(&signed(&claims, Algorithm::HS256, KEY))
                    .is_some(),
                expected
            );
        }
        let mut invalid = fixture(time);
        invalid["nbf"] = json!("tomorrow");
        assert!(auth
            .identify(&signed(&invalid, Algorithm::HS256, KEY))
            .is_none());
    }

    #[test]
    fn refuses_ambiguous_authorization_and_short_or_blank_keys() {
        let auth = JwtVerifier::new(KEY).unwrap();
        assert!(JwtVerifier::new("short-fixture").is_err());
        assert!(JwtVerifier::new(&" ".repeat(32)).is_err());
        assert!(JwtVerifier::new(&"é".repeat(16)).is_ok());
        let mut headers = HeaderMap::new();
        assert!(auth.identify(&headers).is_none());
        for value in [
            "Bearer",
            "Bearer ",
            "Bearer not-a-jwt",
            "Basic abc",
            "Bearer abc def",
            "Bearer one,Bearer two",
        ] {
            headers.insert(AUTHORIZATION, HeaderValue::from_static(value));
            assert!(auth.identify(&headers).is_none(), "{value}");
        }
        let mut headers = signed(&fixture(now()), Algorithm::HS256, KEY);
        let first = headers[AUTHORIZATION].clone();
        headers.append(AUTHORIZATION, first);
        assert!(auth.identify(&headers).is_none());
    }
}

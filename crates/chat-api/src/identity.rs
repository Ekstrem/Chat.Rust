use std::sync::Arc;

use axum::http::HeaderMap;

use crate::{controllers::ApiError, jwt::JwtVerifier, AppState};

pub use crate::jwt::BudgetCqrsAuthError;

pub(crate) const PRODUCT_HEADER: &str = "x-chat-product";
pub(crate) const ROLE_HEADER: &str = "x-chat-role";

#[derive(Clone)]
pub(crate) enum AuthPolicy {
    LegacyHeaders { allow_anonymous: bool },
    Budget(BudgetCqrsAuth),
}

/// Authentication for Budget CQRS. Synthetic identity headers are never trusted
/// in this profile, including when anonymous benchmark bypass is explicit.
#[derive(Clone)]
pub struct BudgetCqrsAuth {
    verifier: Option<Arc<JwtVerifier>>,
}

impl BudgetCqrsAuth {
    pub fn bypass() -> Self {
        Self { verifier: None }
    }

    pub fn required(signing_key: &str) -> Result<Self, BudgetCqrsAuthError> {
        Ok(Self {
            verifier: Some(Arc::new(JwtVerifier::new(signing_key)?)),
        })
    }

    pub(crate) fn is_bypass(&self) -> bool {
        self.verifier.is_none()
    }

    fn identify(&self, headers: &HeaderMap) -> Result<ChatIdentity, ApiError> {
        let Some(verifier) = &self.verifier else {
            return Ok(ChatIdentity::bypass());
        };
        let verified = verifier
            .identify(headers)
            .ok_or_else(ApiError::bearer_unauthorized)?;
        Ok(ChatIdentity {
            lm: verified.role.eq_ignore_ascii_case("@LM"),
            product: verified.product,
            role: verified.role,
            service: verified.is_service,
            bypass: false,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ChatIdentity {
    product: String,
    role: String,
    bypass: bool,
    service: bool,
    lm: bool,
}

impl ChatIdentity {
    fn bypass() -> Self {
        Self {
            product: String::new(),
            role: String::new(),
            bypass: true,
            service: false,
            lm: false,
        }
    }

    fn from_headers(headers: &HeaderMap, allow_anonymous: bool) -> Result<Self, ApiError> {
        let product = header(headers, PRODUCT_HEADER)?;
        let role = header(headers, ROLE_HEADER)?;
        if let (Some(product), Some(role)) = (product, role) {
            if !product.trim().is_empty() && !role.trim().is_empty() {
                return Ok(Self {
                    product: product.to_owned(),
                    role: role.to_owned(),
                    bypass: false,
                    service: false,
                    lm: false,
                });
            }
        }
        if allow_anonymous {
            return Ok(Self::bypass());
        }
        Err(ApiError::unauthorized(
            "identity: передайте непустые x-chat-product и x-chat-role",
        ))
    }

    pub(crate) fn product(&self) -> &str {
        &self.product
    }

    pub(crate) fn role(&self) -> &str {
        &self.role
    }

    pub(crate) fn is_service(&self) -> bool {
        self.service
    }

    pub(crate) fn is_lm(&self) -> bool {
        self.lm
    }

    pub(crate) fn is_bypass(&self) -> bool {
        self.bypass
    }

    pub(crate) fn require_self(&self, product: &str, role: &str) -> Result<(), ApiError> {
        if self.is_bypass()
            || (!self.is_service()
                && (product.trim().is_empty() || self.product() == product)
                && self.role().eq_ignore_ascii_case(role))
        {
            Ok(())
        } else {
            Err(ApiError::forbidden("identity: claim не соответствует цели"))
        }
    }

    pub(crate) fn require_product(&self, product: Option<&str>) -> Result<(), ApiError> {
        if self.is_bypass()
            || self.is_service()
            || self.is_lm()
            || product.is_none_or(|value| value.trim().is_empty() || self.product() == value)
        {
            Ok(())
        } else {
            Err(ApiError::forbidden(
                "identity: claim не соответствует product",
            ))
        }
    }

    pub(crate) fn effective_product(&self, product: Option<String>) -> Option<String> {
        if self.is_bypass() || self.is_service() || self.is_lm() {
            product
        } else {
            product
                .filter(|value| !value.trim().is_empty())
                .or_else(|| Some(self.product().to_owned()))
        }
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<Option<&'a str>, ApiError> {
    headers
        .get(name)
        .map(|value| {
            value.to_str().map_err(|_| {
                ApiError::unauthorized(format!("identity: заголовок {name} должен быть UTF-8"))
            })
        })
        .transpose()
}

pub(crate) fn identity(state: &AppState, headers: &HeaderMap) -> Result<ChatIdentity, ApiError> {
    match &state.auth {
        AuthPolicy::LegacyHeaders { allow_anonymous } => {
            ChatIdentity::from_headers(headers, *allow_anonymous)
        }
        AuthPolicy::Budget(auth) => auth.identify(headers),
    }
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use axum::{
        http::{header::AUTHORIZATION, HeaderValue, StatusCode},
        response::IntoResponse,
    };
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
    use serde_json::json;

    use super::*;

    const KEY: &str = "local test fixture only, not a signing key for Chat";

    fn bearer_fixture(role: &str, kind: &str) -> HeaderMap {
        let exp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            + 600;
        let jwt = encode(
            &Header::new(Algorithm::HS256),
            &json!({"role": role, "product": "Chat", "kind": kind, "iss": "chat", "aud": "chat", "exp": exp}),
            &EncodingKey::from_secret(KEY.as_bytes()),
        ).unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {jwt}")).unwrap(),
        );
        headers
    }

    #[test]
    fn budget_ignores_synthetic_identity_headers_in_both_modes() {
        let mut headers = HeaderMap::new();
        headers.insert(PRODUCT_HEADER, HeaderValue::from_static("Forged"));
        headers.insert(ROLE_HEADER, HeaderValue::from_static("@LM"));
        let required = BudgetCqrsAuth::required(KEY).unwrap();
        assert!(!required.is_bypass());
        let error = required.identify(&headers).unwrap_err();
        assert_eq!(error.into_response().status(), StatusCode::UNAUTHORIZED);
        let bypass = BudgetCqrsAuth::bypass();
        assert!(bypass.is_bypass());
        let anonymous = bypass.identify(&headers).unwrap();
        assert!(anonymous.is_bypass());
        assert!(anonymous.role().is_empty());
        assert!(anonymous.product().is_empty());
        assert!(!anonymous.is_lm());
        assert!(ChatIdentity::from_headers(&headers, false)
            .unwrap()
            .require_product(Some("Other"))
            .is_err());
    }

    #[test]
    fn service_and_lm_may_subscribe_without_impersonating_agents() {
        let required = BudgetCqrsAuth::required(KEY).unwrap();
        let service = required
            .identify(&bearer_fixture("@service", "SERVICE"))
            .unwrap();
        assert!(service.is_service());
        assert!(service.require_product(Some("Other")).is_ok());
        assert_eq!(service.effective_product(None), None);
        let error = service.require_self("Chat", "@service").unwrap_err();
        assert_eq!(error.into_response().status(), StatusCode::FORBIDDEN);

        let lm = required.identify(&bearer_fixture("@lm", "agent")).unwrap();
        assert!(lm.is_lm());
        assert!(lm.require_self("Chat", "@LM").is_ok());
        assert!(lm.require_self("Other", "@LM").is_err());
        assert!(lm.require_product(Some("Other")).is_ok());
        assert_eq!(lm.effective_product(None), None);

        let agent = required.identify(&bearer_fixture("@BE", "agent")).unwrap();
        assert_eq!(agent.effective_product(None).as_deref(), Some("Chat"));
        assert!(agent.require_self("Chat", "@be").is_ok());
        assert!(agent.require_product(Some("Other")).is_err());
    }
}

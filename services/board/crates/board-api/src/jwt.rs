use jsonwebtoken::{decode, Algorithm, DecodingKey, Validation};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
struct Claims {
    product: Option<String>,
    role: Option<String>,
    kind: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub product: Option<String>,
    pub role: Option<String>,
    pub kind: Option<String>,
}

#[derive(Clone)]
pub(crate) struct JwtVerifier {
    key: DecodingKey,
    validation: Validation,
}

impl JwtVerifier {
    pub fn new(signing_key: &str) -> Result<Self, String> {
        if signing_key.len() < 32 || signing_key.trim().is_empty() {
            return Err("Jwt:SigningKey должен содержать не менее 32 байт".into());
        }
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&["chat"]);
        validation.set_audience(&["chat"]);
        validation.set_required_spec_claims(&["exp"]);
        validation.leeway = 30;
        validation.validate_nbf = true;
        Ok(Self {
            key: DecodingKey::from_secret(signing_key.as_bytes()),
            validation,
        })
    }

    pub fn identify(&self, authorization: Option<&str>) -> Result<Identity, ()> {
        let authorization = authorization.ok_or(())?;
        let (scheme, token) = authorization.split_once(' ').ok_or(())?;
        if !scheme.eq_ignore_ascii_case("Bearer") || token.is_empty() || token.contains(' ') {
            return Err(());
        }
        let claims = decode::<Claims>(token, &self.key, &self.validation)
            .map_err(|_| ())?
            .claims;
        Ok(Identity {
            product: claims.product,
            role: claims.role,
            kind: claims.kind,
        })
    }
}

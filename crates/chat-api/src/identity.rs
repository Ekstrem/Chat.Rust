use axum::http::HeaderMap;

use crate::{controllers::ApiError, AppState};

pub(crate) const PRODUCT_HEADER: &str = "x-chat-product";
pub(crate) const ROLE_HEADER: &str = "x-chat-role";

/// Minimal header identity. Anonymous mode is an explicit development bypass,
/// not an authorization grant or a substitute for an access-control service.
#[derive(Debug, Clone)]
pub(crate) struct ChatIdentity {
    product: String,
    role: String,
    bypass: bool,
}

impl ChatIdentity {
    pub(crate) fn from_headers(
        headers: &HeaderMap,
        allow_anonymous: bool,
    ) -> Result<Self, ApiError> {
        let product = header(headers, PRODUCT_HEADER)?;
        let role = header(headers, ROLE_HEADER)?;

        if let (Some(product), Some(role)) = (product, role) {
            if !product.trim().is_empty() && !role.trim().is_empty() {
                return Ok(Self {
                    product: product.to_owned(),
                    role: role.to_owned(),
                    bypass: false,
                });
            }
        }

        if allow_anonymous {
            return Ok(Self {
                product: String::new(),
                role: String::new(),
                bypass: true,
            });
        }

        Err(ApiError::unauthorized(
            "identity: передайте непустые x-chat-product и x-chat-role",
        ))
    }

    pub(crate) fn require_self(&self, product: &str, role: &str) -> Result<(), ApiError> {
        if self.bypass
            || ((product.trim().is_empty() || self.product == product)
                && self.role.eq_ignore_ascii_case(role))
        {
            Ok(())
        } else {
            Err(ApiError::forbidden("identity: claim не соответствует цели"))
        }
    }

    pub(crate) fn require_product(&self, product: Option<&str>) -> Result<(), ApiError> {
        if self.bypass
            || product.is_none_or(|value| value.trim().is_empty() || self.product == value)
        {
            Ok(())
        } else {
            Err(ApiError::forbidden(
                "identity: claim не соответствует product",
            ))
        }
    }

    pub(crate) fn effective_product(&self, product: Option<String>) -> Option<String> {
        if self.bypass {
            product
        } else {
            product
                .filter(|value| !value.trim().is_empty())
                .or_else(|| Some(self.product.clone()))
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
    ChatIdentity::from_headers(headers, state.allow_anonymous)
}

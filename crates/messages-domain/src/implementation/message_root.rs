use dtf_seedworks::{AggregateRoot, ValueObject};
use serde::{Deserialize, Serialize};

/// Aggregate identity in the channel: source product, author role and timestamp.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject, AggregateRoot)]
#[serde(rename_all = "camelCase")]
#[bounded_context = "crate::Chat"]
pub struct MessageRoot {
    pub product: String,
    pub role: String,
    pub timestamp: i64,
}

impl MessageRoot {
    pub fn create_instance(
        product: impl Into<String>,
        role: impl Into<String>,
        timestamp: i64,
    ) -> Self {
        Self {
            product: product.into(),
            role: role.into(),
            timestamp,
        }
    }

    pub fn empty() -> Self {
        Self::create_instance("", "", 0)
    }
}

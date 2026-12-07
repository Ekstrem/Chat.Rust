use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageReadReceipt {
    pub product: String,
    pub role: String,
    pub moment: i64,
    /// Legacy Event Store JSON field, retained for wire compatibility.
    #[serde(default)]
    pub addressee: String,
}

impl MessageReadReceipt {
    pub fn create_instance(
        product: impl Into<String>,
        role: impl Into<String>,
        moment: i64,
    ) -> Self {
        Self {
            product: product.into(),
            role: role.into(),
            moment,
            addressee: String::new(),
        }
    }

    pub fn identity(&self, fallback_product: &str) -> (String, String) {
        if self.product.trim().is_empty() && !self.addressee.trim().is_empty() {
            (fallback_product.to_owned(), self.addressee.clone())
        } else {
            (self.product.clone(), self.role.clone())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageReceipts {
    #[serde(default)]
    pub items: Vec<MessageReadReceipt>,
}

impl MessageReceipts {
    pub fn new(items: Vec<MessageReadReceipt>) -> Self {
        Self { items }
    }

    pub fn empty() -> Self {
        Self { items: Vec::new() }
    }
}

use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};

use crate::DomainError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageAddresseeItem {
    pub product: String,
    pub role: String,
}

impl MessageAddresseeItem {
    pub fn create_instance(product: impl Into<String>, role: impl Into<String>) -> Self {
        Self {
            product: product.into(),
            role: role.into(),
        }
    }
}

/// Parser for `@role[@product]`, `ALL[@product]` and `+`-separated lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageAddressee {
    #[serde(default)]
    pub items: Vec<MessageAddresseeItem>,
    /// Legacy Event Store representation, retained intentionally.
    #[serde(default)]
    pub to: Vec<String>,
}

impl MessageAddressee {
    pub fn try_create(to: Option<&str>, sender_product: &str) -> Result<Self, DomainError> {
        if to.is_none_or(|value| value.trim().is_empty()) || sender_product.trim().is_empty() {
            return Err(DomainError::new(
                "to: адресат и product отправителя обязательны",
            ));
        }
        let to = to.expect("checked above");
        let tokens = to
            .split('+')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .collect::<Vec<_>>();
        if tokens.is_empty() {
            return Err(DomainError::new("to: адресат обязателен"));
        }

        let mut items: Vec<MessageAddresseeItem> = Vec::new();
        for token in tokens {
            if token.chars().any(char::is_whitespace) {
                return Err(DomainError::new(format!(
                    "to: невалидный адресат '{token}' — пробелы внутри токена запрещены"
                )));
            }

            let is_broadcast = token.eq_ignore_ascii_case("ALL")
                || token
                    .get(..4)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("ALL@"));
            let (role, product) = if is_broadcast {
                let parts = token.split('@').collect::<Vec<_>>();
                if parts.len() > 2 || (parts.len() == 2 && parts[1].trim().is_empty()) {
                    return Err(DomainError::new(format!(
                        "to: невалидный адресат '{token}'"
                    )));
                }
                (
                    "ALL".to_owned(),
                    if parts.len() == 2 {
                        parts[1]
                    } else {
                        sender_product
                    },
                )
            } else {
                let parts = token.split('@').collect::<Vec<_>>();
                if !(2..=3).contains(&parts.len())
                    || !parts[0].is_empty()
                    || parts[1].trim().is_empty()
                    || (parts.len() == 3 && parts[2].trim().is_empty())
                {
                    return Err(DomainError::new(format!(
                        "to: невалидный адресат '{token}' — ожидается @роль[@product] или ALL[@product]"
                    )));
                }
                (
                    format!("@{}", parts[1]),
                    if parts.len() == 3 {
                        parts[2]
                    } else {
                        sender_product
                    },
                )
            };

            if product.trim().is_empty()
                || product.contains('@')
                || role.chars().skip(1).any(|character| character == '@')
            {
                return Err(DomainError::new(format!(
                    "to: невалидный адресат '{token}'"
                )));
            }

            if !items.iter().any(|item| {
                item.product.eq_ignore_ascii_case(product) && item.role.eq_ignore_ascii_case(&role)
            }) {
                items.push(MessageAddresseeItem::create_instance(product, role));
            }
        }

        let result = Self {
            items,
            to: Vec::new(),
        };
        result.is_valid()?;
        Ok(result)
    }

    pub fn is_valid(&self) -> Result<(), DomainError> {
        if self.items.is_empty() {
            return Err(DomainError::new("to: адресат обязателен"));
        }
        for item in &self.items {
            if item.product.trim().is_empty()
                || item.role.trim().is_empty()
                || item.product.chars().any(char::is_whitespace)
                || item.role.chars().any(char::is_whitespace)
                || item.product.contains('@')
                || item.role.chars().skip(1).any(|character| character == '@')
            {
                return Err(DomainError::new(
                    "to: product и role обязаны быть непустыми, без @ и пробелов внутри",
                ));
            }
        }

        let invalid_all = self.items.iter().any(|all| {
            all.role.eq_ignore_ascii_case("ALL")
                && self.items.iter().any(|item| {
                    item.product.eq_ignore_ascii_case(&all.product)
                        && !item.role.eq_ignore_ascii_case("ALL")
                })
        });
        if invalid_all {
            return Err(DomainError::new(
                "to: ALL нельзя совмещать с конкретной ролью того же product",
            ));
        }
        Ok(())
    }

    pub fn create_instance(to: &str, sender_product: &str) -> Self {
        Self::try_create(Some(to), sender_product).unwrap_or_else(|error| panic!("{error}"))
    }

    pub fn from_items(items: Vec<MessageAddresseeItem>) -> Self {
        Self {
            items,
            to: Vec::new(),
        }
    }

    pub fn empty() -> Self {
        Self {
            items: Vec::new(),
            to: Vec::new(),
        }
    }

    pub fn materialize(&self, fallback_product: &str) -> Vec<MessageAddresseeItem> {
        if !self.items.is_empty() {
            return self.items.clone();
        }
        if !self.to.is_empty() {
            if let Ok(parsed) = Self::try_create(Some(&self.to.join(" + ")), fallback_product) {
                return parsed.items;
            }
        }
        Vec::new()
    }

    pub fn is_broadcast(&self) -> bool {
        self.items
            .iter()
            .any(|item| item.role.eq_ignore_ascii_case("ALL"))
    }

    pub fn format(item: &MessageAddresseeItem) -> String {
        if item.role.eq_ignore_ascii_case("ALL") {
            format!("ALL@{}", item.product)
        } else {
            format!("{}@{}", item.role, item.product)
        }
    }
}

use dtf_seedworks::{
    serde::{Deserialize, Serialize},
    AggregateRoot, ValueObject,
};

#[derive(
    Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject, AggregateRoot,
)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
#[bounded_context = "crate::Agents"]
pub struct AgentRoot {
    pub product: String,
    pub role: String,
}

impl AgentRoot {
    pub fn create_instance(product: impl Into<String>, role: impl Into<String>) -> Self {
        Self {
            product: product.into(),
            role: role.into(),
        }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn has_identity(&self) -> bool {
        !self.product.trim().is_empty() || !self.role.trim().is_empty()
    }

    pub fn is_valid(&self) -> bool {
        !self.product.trim().is_empty() && valid_role(&self.role)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct SessionBinding {
    pub session_id: String,
    pub registered_at: i64,
}

impl SessionBinding {
    pub fn create_instance(session_id: impl Into<String>, registered_at: i64) -> Self {
        Self {
            session_id: session_id.into(),
            registered_at,
        }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.session_id.trim().is_empty()
    }
}

/// String-valued VO: JSON is {"value":"Bound"}, not a Rust enum tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct AgentState {
    pub value: String,
}

impl AgentState {
    pub fn unbound() -> Self {
        Self::new("Unbound")
    }
    pub fn bound() -> Self {
        Self::new("Bound")
    }
    pub fn removed() -> Self {
        Self::new("Removed")
    }
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
        }
    }
    pub fn is_unbound(&self) -> bool {
        self.value == "Unbound"
    }
    pub fn is_bound(&self) -> bool {
        self.value == "Bound"
    }
    pub fn is_removed(&self) -> bool {
        self.value == "Removed"
    }
    pub fn is_valid(&self) -> bool {
        self.is_unbound() || self.is_bound() || self.is_removed()
    }
}

impl Default for AgentState {
    fn default() -> Self {
        Self::unbound()
    }
}

fn valid_role(role: &str) -> bool {
    let mut chars = role.chars();
    if chars.next() != Some('@') {
        return false;
    }
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic() && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

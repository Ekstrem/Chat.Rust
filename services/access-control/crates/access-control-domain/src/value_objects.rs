use dtf_seedworks::{
    serde::{Deserialize, Deserializer, Serialize, Serializer},
    AggregateRoot, ValueObject,
};

use crate::identity::{is_agent_target, is_manager_role, is_product, is_role, same_agent};

/// Existing artifact kind; wire representation is the .NET numeric enum.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum TopicKind {
    #[default]
    Question = 0,
    Card = 1,
    Thread = 2,
}

impl Serialize for TopicKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(*self as i32)
    }
}

impl<'de> Deserialize<'de> for TopicKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match i32::deserialize(deserializer)? {
            0 => Ok(Self::Question),
            1 => Ok(Self::Card),
            2 => Ok(Self::Thread),
            value => Err(<D::Error as dtf_seedworks::serde::de::Error>::custom(
                format!("unknown TopicKind value {value}; expected 0, 1 or 2"),
            )),
        }
    }
}

#[derive(
    Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject, AggregateRoot,
)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
#[bounded_context = "crate::AccessControl"]
pub struct AgentAccessRoot {
    pub product: String,
    pub role: String,
}

impl AgentAccessRoot {
    pub fn create_instance(product: impl Into<String>, role: impl Into<String>) -> Self {
        Self {
            product: product.into(),
            role: role.into(),
        }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn is_valid(&self) -> bool {
        is_product(&self.product) && is_role(&self.role)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(
    crate = "dtf_seedworks::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct Throttle {
    pub max_per_hour: i32,
    pub max_per_window: i32,
    pub window_ms: i64,
    pub escalation_role: String,
}

impl Throttle {
    pub fn create_instance(
        max_per_hour: i32,
        max_per_window: i32,
        window_ms: i64,
        escalation_role: impl Into<String>,
    ) -> Self {
        Self {
            max_per_hour,
            max_per_window,
            window_ms,
            escalation_role: escalation_role.into(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.max_per_hour > 0
            && self.max_per_window > 0
            && self.window_ms > 0
            && is_manager_role(&self.escalation_role)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(
    crate = "dtf_seedworks::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct AccessTarget {
    pub target: String,
    pub granted_at: i64,
    #[serde(default)]
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
    pub throttle: Option<Throttle>,
}

impl AccessTarget {
    pub fn create_instance(
        target: impl Into<String>,
        granted_at: i64,
        expires_at: i64,
        revoked_at: Option<i64>,
        throttle: Option<Throttle>,
    ) -> Self {
        Self {
            target: target.into(),
            granted_at,
            expires_at,
            revoked_at,
            throttle,
        }
    }

    pub fn is_valid_target(target: &str) -> bool {
        !target.trim().is_empty()
            && !target.chars().any(char::is_whitespace)
            && if target.starts_with('@') {
                is_agent_target(target)
            } else {
                is_product(target)
            }
    }

    pub fn is_valid(&self) -> bool {
        Self::is_valid_target(&self.target)
            && self.granted_at > 0
            && self.expires_at > self.granted_at
            && self
                .revoked_at
                .is_none_or(|revoked| revoked >= self.granted_at)
            && self.throttle.as_ref().is_none_or(Throttle::is_valid)
    }
}

macro_rules! access_list {
    ($name:ident) => {
        #[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
        #[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
        pub struct $name {
            pub targets: Vec<AccessTarget>,
        }

        impl $name {
            pub fn create_instance(targets: Vec<AccessTarget>) -> Self {
                Self { targets }
            }

            pub fn empty() -> Self {
                Self::default()
            }
        }
    };
}

access_list!(WriteAccess);
access_list!(ReadAccess);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct TopicDelegation {
    pub delegator: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
    pub revoked_at: Option<i64>,
    pub revoked_by: Option<String>,
}

impl TopicDelegation {
    #[allow(clippy::too_many_arguments)]
    pub fn create_instance(
        delegator: impl Into<String>,
        topic_kind: TopicKind,
        topic_id: impl Into<String>,
        topic_product: impl Into<String>,
        expires_at: i64,
        revoked_at: Option<i64>,
        revoked_by: Option<String>,
    ) -> Self {
        Self {
            delegator: delegator.into(),
            topic_kind,
            topic_id: topic_id.into(),
            topic_product: topic_product.into(),
            expires_at,
            revoked_at,
            revoked_by,
        }
    }

    pub fn same_key(&self, other: &Self) -> bool {
        same_agent(&self.delegator, &other.delegator)
            && self.topic_kind == other.topic_kind
            && self.topic_id == other.topic_id
            && crate::identity::eq_ci(&self.topic_product, &other.topic_product)
    }

    pub fn is_valid(&self) -> bool {
        is_agent_target(&self.delegator)
            && !self.topic_id.trim().is_empty()
            && is_product(&self.topic_product)
            && self.expires_at > 0
            && match self.revoked_at {
                Some(revoked) => {
                    revoked > 0
                        && self
                            .revoked_by
                            .as_ref()
                            .is_some_and(|actor| !actor.trim().is_empty())
                }
                None => self.revoked_by.as_ref().is_none_or(String::is_empty),
            }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct TopicDelegationList {
    pub items: Vec<TopicDelegation>,
}

impl TopicDelegationList {
    pub fn create_instance(items: Vec<TopicDelegation>) -> Self {
        Self { items }
    }

    pub fn empty() -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct AccessManager {
    pub manager_role: String,
    pub since: i64,
}

impl AccessManager {
    pub fn create_instance(manager_role: impl Into<String>, since: i64) -> Self {
        Self {
            manager_role: manager_role.into(),
            since,
        }
    }

    pub fn is_valid(&self) -> bool {
        is_manager_role(&self.manager_role) && self.since > 0
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(crate = "dtf_seedworks::serde", rename_all = "camelCase")]
pub struct AccessManagerList {
    pub items: Vec<AccessManager>,
}

impl AccessManagerList {
    pub fn create_instance(items: Vec<AccessManager>) -> Self {
        Self { items }
    }

    pub fn empty() -> Self {
        Self::default()
    }
}

use std::collections::BTreeMap;

use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};

/// Opaque channel fields. Keys and values are copied without interpretation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageExtendedFields {
    pub items: BTreeMap<String, String>,
}

impl MessageExtendedFields {
    pub fn create_instance(items: Option<&BTreeMap<String, String>>) -> Self {
        Self {
            items: items.cloned().unwrap_or_default(),
        }
    }

    pub fn empty() -> Self {
        Self {
            items: BTreeMap::new(),
        }
    }
}

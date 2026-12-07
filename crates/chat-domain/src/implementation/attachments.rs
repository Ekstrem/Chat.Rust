use std::collections::HashSet;

use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageAttachments {
    pub items: Vec<Uuid>,
}

impl MessageAttachments {
    pub fn create_instance(items: Option<&[Uuid]>) -> Self {
        let mut seen = HashSet::new();
        let items = items
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(|id| seen.insert(*id))
            .collect();
        Self { items }
    }

    pub fn empty() -> Self {
        Self { items: Vec::new() }
    }
}

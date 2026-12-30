use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Uniform command response; warnings do not make the operation unsuccessful.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatOperationResult {
    pub success: bool,
    pub message_id: Uuid,
    pub reasons: Vec<String>,
    #[serde(skip)]
    pub is_not_found: bool,
}

impl ChatOperationResult {
    pub fn ok(message_id: Uuid, warnings: impl IntoIterator<Item = String>) -> Self {
        Self {
            success: true,
            message_id,
            reasons: warnings
                .into_iter()
                .filter(|reason| !reason.trim().is_empty())
                .collect(),
            is_not_found: false,
        }
    }

    pub fn not_found(reason: impl Into<String>) -> Self {
        Self {
            success: false,
            message_id: Uuid::nil(),
            reasons: vec![reason.into()],
            is_not_found: true,
        }
    }

    pub fn fail(reasons: impl IntoIterator<Item = String>) -> Self {
        Self {
            success: false,
            message_id: Uuid::nil(),
            reasons: reasons
                .into_iter()
                .filter(|reason| !reason.trim().is_empty())
                .collect(),
            is_not_found: false,
        }
    }
}

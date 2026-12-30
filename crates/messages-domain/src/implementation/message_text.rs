use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};

use crate::DomainError;

/// UTF-8 message text, limited to exactly 32 KiB as in the .NET aggregate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageText {
    pub value: String,
}

impl MessageText {
    pub const MAX_BYTES: usize = 32 * 1024;
    pub const DISALLOWED_CONTROL_REASON: &str =
        "text: управляющие символы запрещены (кроме \\n, \\r, \\t)";

    pub fn contains_disallowed_controls(text: &str) -> bool {
        text.chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    }

    pub fn try_create(text: Option<&str>) -> Result<Self, DomainError> {
        let Some(text) = text else {
            return Err(DomainError::new("text: пустой текст сообщения"));
        };
        if text.trim().is_empty() {
            return Err(DomainError::new("text: пустой текст сообщения"));
        }
        if text.starts_with('\u{feff}') {
            return Err(DomainError::new(
                "text: BOM в начале текста запрещён (UTF-8 без BOM)",
            ));
        }
        if text.contains('\u{fffd}') {
            return Err(DomainError::new(
                "text: обнаружены символы-заменители (нарушена кодировка UTF-8)",
            ));
        }
        if Self::contains_disallowed_controls(text) {
            return Err(DomainError::new(Self::DISALLOWED_CONTROL_REASON));
        }
        if text.len() > Self::MAX_BYTES {
            return Err(DomainError::new(format!(
                "text: превышен предел {} байт UTF-8",
                Self::MAX_BYTES
            )));
        }
        Ok(Self {
            value: text.to_owned(),
        })
    }

    pub fn create_instance(text: &str) -> Self {
        Self::try_create(Some(text)).unwrap_or_else(|error| panic!("{error}"))
    }

    /// Empty state is allowed only for a not-yet-created aggregate.
    pub fn empty() -> Self {
        Self {
            value: String::new(),
        }
    }
}

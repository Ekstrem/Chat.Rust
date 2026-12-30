use dtf_seedworks::ValueObject;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ValueObject)]
#[serde(rename_all = "camelCase")]
pub struct MessageReply {
    pub to: Option<Uuid>,
}

impl MessageReply {
    pub fn new(to: Option<Uuid>) -> Self {
        Self { to }
    }
}

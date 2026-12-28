use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirectRecipientStatus {
    pub target_product: String,
    pub target_role: String,
    pub registered: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastRecipientStatus {
    pub target_product: String,
    pub has_registered_excluding_sender: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum RecipientStatus {
    Direct(DirectRecipientStatus),
    Broadcast(BroadcastRecipientStatus),
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    #[test]
    fn direct_status_serializes_exact_minimal_contract() {
        for registered in [true, false] {
            let value = serde_json::to_value(RecipientStatus::Direct(DirectRecipientStatus {
                target_product: "Chat".into(),
                target_role: "@LM".into(),
                registered,
            }))
            .unwrap();
            assert_eq!(
                value,
                json!({"targetProduct":"Chat","targetRole":"@LM","registered":registered})
            );
            assert_exact_keys(&value, &["targetProduct", "targetRole", "registered"]);
        }
    }

    #[test]
    fn broadcast_status_serializes_exact_minimal_contract() {
        for registered in [true, false] {
            let value =
                serde_json::to_value(RecipientStatus::Broadcast(BroadcastRecipientStatus {
                    target_product: "Chat".into(),
                    has_registered_excluding_sender: registered,
                }))
                .unwrap();
            assert_eq!(
                value,
                json!({"targetProduct":"Chat","hasRegisteredExcludingSender":registered})
            );
            assert_exact_keys(&value, &["targetProduct", "hasRegisteredExcludingSender"]);
        }
    }

    fn assert_exact_keys(value: &Value, expected: &[&str]) {
        let object = value.as_object().unwrap();
        assert_eq!(object.len(), expected.len());
        for key in expected {
            assert!(object.contains_key(*key));
        }
        for forbidden in [
            "sessionId",
            "registeredAt",
            "agents",
            "rights",
            "version",
            "watermark",
            "reason",
        ] {
            assert!(!object.contains_key(forbidden));
        }
    }
}

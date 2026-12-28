use access_control_domain::TopicKind;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AccessGrantRequest {
    pub correlation_token: Uuid,
    pub subject_product: String,
    pub subject_role: String,
    pub target: String,
    pub expires_at: i64,
    pub throttle: Option<ThrottleRequest>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ThrottleRequest {
    pub max_per_hour: i32,
    pub max_per_window: i32,
    pub window_ms: i64,
    pub escalation_role: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DelegateRequest {
    pub correlation_token: Uuid,
    pub delegate: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
    pub expires_at: i64,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RevokeDelegationRequest {
    pub correlation_token: Uuid,
    pub delegate: String,
    pub topic_kind: TopicKind,
    pub topic_id: String,
    pub topic_product: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SetManagersRequest {
    pub correlation_token: Uuid,
    pub subject_product: String,
    pub subject_role: String,
    pub managers: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProductRoleQuery {
    pub product: String,
    pub role: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VerdictRequest {
    pub product: String,
    pub role: String,
    pub target: String,
    pub consistency: Option<String>,
    pub topic_kind: Option<TopicKind>,
    pub topic_id: Option<String>,
    pub topic_product: Option<String>,
    #[serde(default)]
    pub current_hour_count: Option<i32>,
    #[serde(default)]
    pub current_window_count: Option<i32>,
    #[serde(default)]
    pub now: Option<i64>,
}

impl VerdictRequest {
    pub fn has_recipient_preflight_extras(&self) -> bool {
        self.topic_kind.is_some()
            || self.topic_id.is_some()
            || self.topic_product.is_some()
            || self.current_hour_count.is_some()
            || self.current_window_count.is_some()
            || self.now.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_preflight_rejects_caller_timing_topics_and_counters() {
        let mut request = VerdictRequest::default();
        assert!(!request.has_recipient_preflight_extras());
        request.now = Some(0);
        assert!(request.has_recipient_preflight_extras());
        request.now = None;
        request.current_hour_count = Some(0);
        assert!(request.has_recipient_preflight_extras());
        request.current_hour_count = None;
        request.topic_id = Some(String::new());
        assert!(request.has_recipient_preflight_extras());
    }
}

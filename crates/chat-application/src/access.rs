use async_trait::async_trait;

/// Decision issued by AccessControl for the named subject and target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessVerdict {
    pub allowed: bool,
    pub reason: String,
    pub escalation_role: Option<String>,
}

/// Messages' outbound port. Implementations must deny if a decision cannot be obtained.
#[async_trait]
pub trait AccessVerdictClient: Send + Sync {
    async fn can_read(&self, product: &str, role: &str, target: &str) -> AccessVerdict;

    async fn can_write(&self, product: &str, role: &str, target: &str) -> AccessVerdict;
}

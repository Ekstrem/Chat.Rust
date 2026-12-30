use std::sync::LazyLock;

use dtf_seedworks::{
    BusinessOperationData, BusinessOperationSpecification, BusinessOperationValidator,
    DomainOperationResult,
};
use regex::Regex;

use crate::{Chat, ChatAnemicModel};

static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"\bghp_[A-Za-z0-9]{36,}\b|\bgithub_pat_[A-Za-z0-9_]{22,}\b",
        r"-----BEGIN (OPENSSH|RSA|DSA|EC|PGP) PRIVATE KEY-----",
        r"\bAKIA[0-9A-Z]{16}\b",
        r"\beyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}\b",
    ]
    .into_iter()
    .map(|pattern| Regex::new(pattern).expect("valid built-in secret regex"))
    .collect()
});

#[derive(Default)]
pub struct SecretFreeSpecification;

impl SecretFreeSpecification {
    pub fn is_secret_free(text: &str) -> bool {
        text.trim().is_empty() || !SECRET_PATTERNS.iter().any(|pattern| pattern.is_match(text))
    }
}

impl BusinessOperationSpecification<Chat, ChatAnemicModel> for SecretFreeSpecification {
    fn is_satisfied_by(&self, data: &BusinessOperationData<Chat, ChatAnemicModel>) -> bool {
        Self::is_secret_free(&data.model().text.value)
    }

    fn reason(&self) -> &str {
        "text: обнаружен секрет — секреты запрещены (ротация обязательна)"
    }

    fn domain_result(&self) -> DomainOperationResult {
        DomainOperationResult::Exception
    }
}

impl BusinessOperationValidator<Chat, ChatAnemicModel> for SecretFreeSpecification {}

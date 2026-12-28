use std::{sync::Arc, time::Duration};

use access_control_internal_contracts::{AgentAccessReadModel, VerdictView};
use async_trait::async_trait;
use dtf_seedworks::RepositoryError;

use crate::{evaluate_verdict, AccessQueryRepository, VerdictInput};

const DEFAULT_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(25);

#[derive(Debug, Clone, Copy)]
pub struct RecipientCanWriteInput<'a> {
    pub product: &'a str,
    pub role: &'a str,
    pub target: &'a str,
}

#[async_trait]
pub trait AgentAccessProjectionConsistency: Send + Sync {
    async fn subject_watermark(&self, product: &str, role: &str) -> Result<i64, RepositoryError>;

    async fn projected_version(
        &self,
        product: &str,
        role: &str,
    ) -> Result<Option<i64>, RepositoryError>;
}

#[derive(Clone)]
pub struct RecipientCanWriteQuery {
    repository: Arc<dyn AccessQueryRepository>,
    consistency: Arc<dyn AgentAccessProjectionConsistency>,
    wait_timeout: Duration,
    poll_interval: Duration,
}

impl RecipientCanWriteQuery {
    pub fn new(
        repository: Arc<dyn AccessQueryRepository>,
        consistency: Arc<dyn AgentAccessProjectionConsistency>,
    ) -> Self {
        Self {
            repository,
            consistency,
            wait_timeout: DEFAULT_WAIT_TIMEOUT,
            poll_interval: DEFAULT_POLL_INTERVAL,
        }
    }

    pub async fn can_write(
        &self,
        input: RecipientCanWriteInput<'_>,
    ) -> Result<VerdictView, RepositoryError> {
        let watermark = self
            .consistency
            .subject_watermark(input.product, input.role)
            .await?;
        if watermark < 0 {
            return Err(RepositoryError::Failure(
                "recipient-preflight watermark is negative".into(),
            ));
        }
        if watermark > 0 {
            self.wait_for_projection(input.product, input.role, watermark)
                .await?;
        }

        let access = self
            .repository
            .by_subject(input.product, input.role)
            .await?;
        if watermark > 0
            && access
                .as_ref()
                .is_none_or(|model| model.version < watermark)
        {
            return Err(RepositoryError::Failure(
                "recipient-preflight projected version was not confirmed".into(),
            ));
        }
        Ok(evaluate(access.as_ref(), input))
    }

    async fn wait_for_projection(
        &self,
        product: &str,
        role: &str,
        watermark: i64,
    ) -> Result<(), RepositoryError> {
        tokio::time::timeout(self.wait_timeout, async {
            loop {
                let version = self.consistency.projected_version(product, role).await?;
                if version.is_some_and(|version| version < 0) {
                    return Err(RepositoryError::Failure(
                        "recipient-preflight projected version is negative".into(),
                    ));
                }
                if version.is_some_and(|version| version >= watermark) {
                    return Ok(());
                }
                tokio::time::sleep(self.poll_interval).await;
            }
        })
        .await
        .map_err(|_| {
            RepositoryError::Failure("recipient-preflight projection wait timed out".into())
        })?
    }

    #[cfg(test)]
    fn with_timing(
        repository: Arc<dyn AccessQueryRepository>,
        consistency: Arc<dyn AgentAccessProjectionConsistency>,
        wait_timeout: Duration,
        poll_interval: Duration,
    ) -> Self {
        Self {
            repository,
            consistency,
            wait_timeout,
            poll_interval,
        }
    }
}

fn evaluate(
    access: Option<&AgentAccessReadModel>,
    input: RecipientCanWriteInput<'_>,
) -> VerdictView {
    evaluate_verdict(
        access,
        VerdictInput {
            write: true,
            product: input.product,
            role: input.role,
            target: input.target,
            topic_kind: None,
            topic_id: None,
            topic_product: None,
            current_hour_count: 0,
            current_window_count: 0,
            now: unix_ms(),
        },
    )
}

fn unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, sync::Mutex};

    use access_control_internal_contracts::{agent_access_id, AccessTargetReadModel};

    use super::*;

    #[tokio::test]
    async fn strong_guard_skips_projection_wait_for_zero_watermark() {
        let repository = Arc::new(FakeRepository::default());
        let consistency = Arc::new(FakeConsistency::new(0, []));
        let query = RecipientCanWriteQuery::with_timing(
            repository,
            consistency.clone(),
            Duration::from_millis(10),
            Duration::from_millis(1),
        );
        let verdict = query.can_write(input("@LM@Chat")).await.unwrap();
        assert!(!verdict.allowed);
        assert_eq!(consistency.version_calls(), 0);
    }

    #[tokio::test]
    async fn strong_guard_accepts_already_current_and_newer_versions() {
        for projected in [2, 3] {
            let repository = Arc::new(FakeRepository::new(Some(access_model(2, None))));
            let consistency = Arc::new(FakeConsistency::new(2, [Some(projected)]));
            let query = RecipientCanWriteQuery::with_timing(
                repository,
                consistency.clone(),
                Duration::from_millis(20),
                Duration::from_millis(1),
            );
            assert!(query.can_write(input("@LM@Chat")).await.unwrap().allowed);
            assert_eq!(consistency.version_calls(), 1);
        }
    }

    #[tokio::test]
    async fn strong_guard_waits_for_missing_and_lagging_projection() {
        let repository = Arc::new(FakeRepository::new(Some(access_model(2, None))));
        let consistency = Arc::new(FakeConsistency::new(2, vec![None, Some(1), Some(2)]));
        let query = RecipientCanWriteQuery::with_timing(
            repository.clone(),
            consistency.clone(),
            Duration::from_millis(100),
            Duration::from_millis(1),
        );
        assert!(query.can_write(input("@LM@Chat")).await.unwrap().allowed);
        assert_eq!(consistency.version_calls(), 3);
    }

    #[tokio::test]
    async fn strong_guard_uses_existing_evaluator_with_server_time() {
        let repository = Arc::new(FakeRepository::new(Some(access_model(1, Some(1)))));
        let consistency = Arc::new(FakeConsistency::new(1, [Some(1)]));
        let query = RecipientCanWriteQuery::with_timing(
            repository,
            consistency,
            Duration::from_millis(20),
            Duration::from_millis(1),
        );
        let verdict = query.can_write(input("@LM@Chat")).await.unwrap();
        assert!(!verdict.allowed);
        assert_eq!(verdict.reason, "право истекло");
    }

    #[tokio::test]
    async fn strong_guard_returns_denied_only_after_revoke_projection() {
        let revoked = AccessTargetReadModel {
            revoked_at: Some(unix_ms()),
            ..grant()
        };
        let repository = Arc::new(FakeRepository::new(Some(AgentAccessReadModel {
            version: 2,
            write_targets: vec![revoked],
            ..access_model(1, None)
        })));
        let consistency = Arc::new(FakeConsistency::new(2, [Some(1), Some(2)]));
        let query = RecipientCanWriteQuery::with_timing(
            repository,
            consistency,
            Duration::from_millis(100),
            Duration::from_millis(1),
        );
        let verdict = query.can_write(input("@LM@Chat")).await.unwrap();
        assert!(!verdict.allowed);
        assert_eq!(verdict.reason, "право записи отозвано");
    }

    #[tokio::test]
    async fn strong_guard_bounds_timeout_and_projection_reads() {
        let repository = Arc::new(FakeRepository::default());
        let consistency = Arc::new(FakeConsistency::new(1, []));
        let query = RecipientCanWriteQuery::with_timing(
            repository.clone(),
            consistency.clone(),
            Duration::from_millis(15),
            Duration::from_millis(3),
        );
        let error = query.can_write(input("@LM@Chat")).await.unwrap_err();
        assert!(error.to_string().contains("timed out"));
        let calls = consistency.version_calls();
        assert!((1..=7).contains(&calls), "unexpected poll count: {calls}");
        assert_eq!(repository.calls(), 0);
    }

    #[tokio::test]
    async fn strong_guard_propagates_watermark_projection_and_read_errors() {
        let consistency = Arc::new(FakeConsistency::new(1, []));
        consistency
            .fail_watermark
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let query = RecipientCanWriteQuery::with_timing(
            Arc::new(FakeRepository::default()),
            consistency,
            Duration::from_millis(20),
            Duration::from_millis(1),
        );
        assert!(query.can_write(input("@LM@Chat")).await.is_err());

        let consistency = Arc::new(FakeConsistency::new(1, []));
        consistency
            .fail_version
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let query = RecipientCanWriteQuery::with_timing(
            Arc::new(FakeRepository::default()),
            consistency,
            Duration::from_millis(20),
            Duration::from_millis(1),
        );
        assert!(query.can_write(input("@LM@Chat")).await.is_err());

        let repository = Arc::new(FakeRepository::default());
        repository
            .fail_read
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let consistency = Arc::new(FakeConsistency::new(0, []));
        let query = RecipientCanWriteQuery::with_timing(
            repository,
            consistency,
            Duration::from_millis(20),
            Duration::from_millis(1),
        );
        assert!(query.can_write(input("@LM@Chat")).await.is_err());
    }

    #[tokio::test]
    async fn strong_guard_rejects_unconfirmed_full_row_version() {
        let repository = Arc::new(FakeRepository::new(Some(access_model(1, None))));
        let consistency = Arc::new(FakeConsistency::new(2, [Some(2)]));
        let query = RecipientCanWriteQuery::with_timing(
            repository,
            consistency,
            Duration::from_millis(20),
            Duration::from_millis(1),
        );
        assert!(query.can_write(input("@LM@Chat")).await.is_err());
    }

    fn input(target: &str) -> RecipientCanWriteInput<'_> {
        RecipientCanWriteInput {
            product: "XDiary",
            role: "@BE",
            target,
        }
    }

    fn grant() -> AccessTargetReadModel {
        AccessTargetReadModel {
            target: "@LM@Chat".into(),
            granted_at: 1,
            expires_at: i64::MAX,
            revoked_at: None,
            throttle: None,
        }
    }

    fn access_model(version: i64, expires_at: Option<i64>) -> AgentAccessReadModel {
        AgentAccessReadModel {
            id: agent_access_id("XDiary", "@BE"),
            product: "XDiary".into(),
            role: "@BE".into(),
            write_targets: vec![AccessTargetReadModel {
                expires_at: expires_at.unwrap_or(i64::MAX),
                ..grant()
            }],
            read_targets: vec![],
            delegations: vec![],
            managers: vec![],
            version,
        }
    }

    #[derive(Default)]
    struct FakeRepository {
        row: Option<AgentAccessReadModel>,
        calls: Mutex<usize>,
        fail_read: std::sync::atomic::AtomicBool,
    }

    impl FakeRepository {
        fn new(row: Option<AgentAccessReadModel>) -> Self {
            Self {
                row,
                ..Self::default()
            }
        }

        fn calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }
    }

    #[async_trait]
    impl AccessQueryRepository for FakeRepository {
        async fn by_subject(
            &self,
            _product: &str,
            _role: &str,
        ) -> Result<Option<AgentAccessReadModel>, RepositoryError> {
            *self.calls.lock().unwrap() += 1;
            if self.fail_read.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(RepositoryError::Failure("read failed".into()));
            }
            Ok(self.row.clone())
        }

        async fn list(&self) -> Result<Vec<AgentAccessReadModel>, RepositoryError> {
            Ok(vec![])
        }
    }

    struct FakeConsistency {
        watermark: i64,
        versions: Mutex<VecDeque<Option<i64>>>,
        calls: Mutex<usize>,
        fail_watermark: std::sync::atomic::AtomicBool,
        fail_version: std::sync::atomic::AtomicBool,
    }

    impl FakeConsistency {
        fn new(watermark: i64, versions: impl IntoIterator<Item = Option<i64>>) -> Self {
            Self {
                watermark,
                versions: Mutex::new(versions.into_iter().collect()),
                calls: Mutex::new(0),
                fail_watermark: false.into(),
                fail_version: false.into(),
            }
        }

        fn version_calls(&self) -> usize {
            *self.calls.lock().unwrap()
        }
    }

    #[async_trait]
    impl AgentAccessProjectionConsistency for FakeConsistency {
        async fn subject_watermark(
            &self,
            _product: &str,
            _role: &str,
        ) -> Result<i64, RepositoryError> {
            if self
                .fail_watermark
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                return Err(RepositoryError::Failure("watermark failed".into()));
            }
            Ok(self.watermark)
        }

        async fn projected_version(
            &self,
            _product: &str,
            _role: &str,
        ) -> Result<Option<i64>, RepositoryError> {
            *self.calls.lock().unwrap() += 1;
            if self.fail_version.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(RepositoryError::Failure("version failed".into()));
            }
            Ok(self.versions.lock().unwrap().pop_front().unwrap_or(None))
        }
    }
}

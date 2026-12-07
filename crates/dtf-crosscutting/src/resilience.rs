//! Asynchronous retry with capped exponential backoff and deterministic jitter.

use std::{future::Future, num::NonZeroUsize, time::Duration};

/// Explicit classification of errors that may be retried.
///
/// There are deliberately no blanket implementations: each error type opts in
/// and decides whether a particular failure is retryable.
pub trait RetryableError {
    fn is_retryable(&self) -> bool;
}

/// Retry policy whose `max_attempts` includes the initial operation call.
///
/// Delays start at `initial_delay`, double after each failed retryable call and
/// never exceed `max_delay` before jitter. Full jitter chooses a delay between
/// zero and that exponential delay. The pseudo-random sequence is deterministic
/// for a given `jitter_seed`, so tests do not need a random-number dependency or
/// wall-clock sleeps.
#[derive(Debug, Clone)]
pub struct RetryPolicy {
    max_attempts: NonZeroUsize,
    initial_delay: Duration,
    max_delay: Duration,
    jitter_seed: u64,
}

impl RetryPolicy {
    pub const fn new(
        max_attempts: NonZeroUsize,
        initial_delay: Duration,
        max_delay: Duration,
    ) -> Self {
        Self {
            max_attempts,
            initial_delay,
            max_delay,
            jitter_seed: 0x4d59_5df4_d0f3_3173,
        }
    }

    /// Selects the deterministic full-jitter sequence used by this policy.
    pub const fn with_jitter_seed(mut self, jitter_seed: u64) -> Self {
        self.jitter_seed = jitter_seed;
        self
    }

    pub const fn max_attempts(&self) -> NonZeroUsize {
        self.max_attempts
    }

    /// Executes an asynchronous operation until success, a non-retryable error,
    /// or exhaustion of the total attempt budget.
    ///
    /// The API accepts and directly awaits a `Future`; it exposes no synchronous
    /// execution path and never calls `block_on`, so sync-over-async execution
    /// cannot be introduced through this API.
    pub async fn execute<T, E, F, Fut>(&self, mut operation: F) -> Result<T, E>
    where
        E: RetryableError,
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let mut attempt = 1usize;

        loop {
            match operation().await {
                Ok(value) => return Ok(value),
                Err(error) if error.is_retryable() && attempt < self.max_attempts.get() => {
                    let delay = self.retry_delay(attempt - 1);
                    tokio::time::sleep(delay).await;
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn retry_delay(&self, retry_index: usize) -> Duration {
        let exponential = self.exponential_delay(retry_index);
        if exponential.is_zero() {
            return Duration::ZERO;
        }

        let upper_bound = exponential.as_nanos();
        let jittered = self.random_u128(retry_index) % (upper_bound + 1);
        duration_from_nanos(jittered)
    }

    fn exponential_delay(&self, retry_index: usize) -> Duration {
        let mut delay = self.initial_delay.min(self.max_delay);
        if delay.is_zero() {
            return delay;
        }

        // A non-zero Duration needs fewer than 128 doublings to reach the
        // largest representable Duration. Capping the loop also handles huge
        // attempt budgets without an overflowing bit shift.
        for _ in 0..retry_index.min(128) {
            delay = delay.saturating_mul(2).min(self.max_delay);
            if delay == self.max_delay {
                break;
            }
        }
        delay
    }

    fn random_u128(&self, retry_index: usize) -> u128 {
        let mut state = self.jitter_seed ^ (retry_index as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let high = splitmix64(&mut state);
        let low = splitmix64(&mut state);
        (u128::from(high) << 64) | u128::from(low)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self::new(
            NonZeroUsize::new(3).expect("three is non-zero"),
            Duration::from_millis(100),
            Duration::from_secs(5),
        )
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn duration_from_nanos(nanoseconds: u128) -> Duration {
    const NANOS_PER_SECOND: u128 = 1_000_000_000;

    let seconds = nanoseconds / NANOS_PER_SECOND;
    let subsecond_nanos = (nanoseconds % NANOS_PER_SECOND) as u32;
    let seconds = u64::try_from(seconds).expect("jitter cannot exceed the source Duration");
    Duration::new(seconds, subsecond_nanos)
}

#[cfg(test)]
mod tests {
    use std::{num::NonZeroUsize, time::Duration};

    use super::{RetryPolicy, RetryableError};

    #[derive(Debug, PartialEq, Eq)]
    struct TestError {
        retryable: bool,
    }

    impl TestError {
        fn retryable() -> Self {
            Self { retryable: true }
        }

        fn permanent() -> Self {
            Self { retryable: false }
        }
    }

    impl RetryableError for TestError {
        fn is_retryable(&self) -> bool {
            self.retryable
        }
    }

    fn zero_delay_policy(max_attempts: usize) -> RetryPolicy {
        RetryPolicy::new(
            NonZeroUsize::new(max_attempts).expect("test attempt count must be non-zero"),
            Duration::ZERO,
            Duration::ZERO,
        )
    }

    #[tokio::test]
    async fn succeeds_after_retryable_failures() {
        let policy = zero_delay_policy(3);
        let mut attempts = 0usize;

        let result = policy
            .execute(|| {
                attempts += 1;
                let attempt = attempts;
                async move {
                    if attempt < 3 {
                        Err(TestError::retryable())
                    } else {
                        Ok("success")
                    }
                }
            })
            .await;

        assert_eq!(result, Ok("success"));
        assert_eq!(attempts, 3);
    }

    #[tokio::test]
    async fn returns_last_error_after_exact_attempt_budget() {
        let policy = zero_delay_policy(4);
        let mut attempts = 0usize;

        let result: Result<(), TestError> = policy
            .execute(|| {
                attempts += 1;
                async { Err(TestError::retryable()) }
            })
            .await;

        assert_eq!(result, Err(TestError::retryable()));
        assert_eq!(attempts, 4);
    }

    #[tokio::test]
    async fn does_not_retry_a_non_retryable_error() {
        let policy = zero_delay_policy(5);
        let mut attempts = 0usize;

        let result: Result<(), TestError> = policy
            .execute(|| {
                attempts += 1;
                async { Err(TestError::permanent()) }
            })
            .await;

        assert_eq!(result, Err(TestError::permanent()));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn backoff_is_capped_and_jitter_is_deterministic() {
        let policy = RetryPolicy::new(
            NonZeroUsize::new(10).expect("ten is non-zero"),
            Duration::from_millis(100),
            Duration::from_millis(450),
        )
        .with_jitter_seed(42);

        assert_eq!(policy.exponential_delay(0), Duration::from_millis(100));
        assert_eq!(policy.exponential_delay(1), Duration::from_millis(200));
        assert_eq!(policy.exponential_delay(2), Duration::from_millis(400));
        assert_eq!(policy.exponential_delay(3), Duration::from_millis(450));
        assert_eq!(policy.retry_delay(3), policy.retry_delay(3));
        assert!(policy.retry_delay(3) <= Duration::from_millis(450));
    }
}

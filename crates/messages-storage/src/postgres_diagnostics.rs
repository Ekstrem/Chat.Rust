use std::{future::Future, time::Instant};

use dtf_seedworks::{DomainEventData, RepositoryError};
use messages_domain::Chat;

/// Opt-in service diagnostics; no clocks are read with the target disabled.
pub(crate) async fn measure_postgres_stage(
    stage: &'static str,
    event: &DomainEventData<Chat>,
    work: impl Future<Output = Result<(), RepositoryError>>,
) -> Result<(), RepositoryError> {
    let started = tracing::enabled!(target: "chat_perf", tracing::Level::DEBUG).then(Instant::now);
    let result = work.await;
    if let Some(started) = started {
        tracing::debug!(
            target: "chat_perf",
            stage,
            operation = %event.command.command_name,
            correlation_id = %event.command.correlation_token,
            duration_ms = started.elapsed().as_secs_f64() * 1_000.0,
            success = result.is_ok(),
            "Messages benchmark timing"
        );
    }
    result
}

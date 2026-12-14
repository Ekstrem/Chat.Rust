use std::{env, time::Duration};

use chat_api::{build_budget_cqrs_host, build_postgres_app, build_single_app, BudgetCqrsOptions};
use dtf_crosscutting::DeploymentProfile;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("chat_api=info")),
        )
        .init();

    let profile = DeploymentProfile::from_env()?;
    let command_url = optional_env("CHAT_POSTGRES_URL")?;
    let read_url = optional_env("CHAT_READ_POSTGRES_URL")?;
    let allow_anonymous = optional_env("CHAT_ALLOW_ANONYMOUS")?
        .map(|value| value.parse::<bool>())
        .transpose()?;
    if profile == DeploymentProfile::BudgetCqrs {
        let command = command_url.ok_or("BudgetCqrs requires CHAT_POSTGRES_URL")?;
        let read = read_url.ok_or("BudgetCqrs requires CHAT_READ_POSTGRES_URL")?;
        if allow_anonymous != Some(true) {
            return Err("BudgetCqrs benchmark host requires explicit CHAT_ALLOW_ANONYMOUS=true; authenticated mode is not available".into());
        }
        let mut options = BudgetCqrsOptions::default();
        if let Some(value) = optional_env("CHAT_SSE_HEARTBEAT_MS")? {
            options.notification_heartbeat = Duration::from_millis(value.parse()?);
        }
        if let Some(value) = optional_env("CHAT_SSE_MAX_STREAMS")? {
            options.max_notification_streams = value.parse()?;
        }
        let (command_pool, read_pool) = tokio::try_join!(
            sqlx::PgPool::connect(&command),
            sqlx::PgPool::connect(&read),
        )?;
        let host = build_budget_cqrs_host(command_pool, read_pool, options).await?;
        let listen_addr =
            optional_env("CHAT_LISTEN_ADDR")?.unwrap_or_else(|| "127.0.0.1:8090".to_owned());
        let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
        tracing::info!(address = %listen_addr, %profile, "Messages benchmark host listening (explicit auth bypass)");
        host.serve(listener, shutdown_signal()).await?;
        return Ok(());
    }
    if profile != DeploymentProfile::Single {
        return Err(format!("Messages does not implement deployment profile {profile}").into());
    }
    let listen_addr =
        optional_env("CHAT_LISTEN_ADDR")?.unwrap_or_else(|| "127.0.0.1:8080".to_owned());
    let allow_anonymous = allow_anonymous.unwrap_or(true);
    let app = if let Some(command_url) = command_url.as_deref() {
        let (command_pool, read_pool) = tokio::try_join!(
            sqlx::PgPool::connect(command_url),
            sqlx::PgPool::connect(read_url.as_deref().unwrap_or(command_url)),
        )?;
        build_postgres_app(command_pool, read_pool, allow_anonymous).await?
    } else if read_url.is_some() {
        return Err("CHAT_READ_POSTGRES_URL requires CHAT_POSTGRES_URL".into());
    } else {
        build_single_app(allow_anonymous).await
    };
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    tracing::info!(address = %listen_addr, allow_anonymous, "Chat Single API listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut sigterm) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {},
                    _ = sigterm.recv() => {},
                }
                return;
            }
            Err(error) => tracing::warn!(%error, "could not install SIGTERM handler"),
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::error!(%error, "could not install Ctrl-C handler");
    }
}

fn optional_env(name: &str) -> Result<Option<String>, env::VarError> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error),
    }
}

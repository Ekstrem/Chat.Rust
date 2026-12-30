use std::{env, sync::Arc, time::Duration};

use dtf_crosscutting::DeploymentProfile;
use messages_api::{
    build_budget_cqrs_host, build_cqrs_command_host, build_postgres_app, build_replica_query_host,
    build_single_app, BudgetCqrsOptions, BudgetCqrsSecurity,
};
use messages_application::AccessVerdictClient;
use messages_storage::{GrpcAccessVerdictClient, HttpAccessVerdictClient};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("messages_api=info")),
        )
        .init();

    let profile = DeploymentProfile::from_env()?;
    let command_url = optional_env("CHAT_POSTGRES_URL")?;
    let read_url = optional_env("CHAT_READ_POSTGRES_URL")?;
    let allow_anonymous = optional_env("CHAT_ALLOW_ANONYMOUS")?
        .map(|value| value.parse::<bool>())
        .transpose()?;
    if profile == DeploymentProfile::Cqrs {
        let replica_url = optional_env("CHAT_QUERY_POSTGRES_URL")?;
        match optional_env("CHAT_CQRS_ROLE")?.as_deref() {
            Some("command") => {
                if replica_url.is_some() {
                    return Err("CQRS Command accepts no Query replica DSN".into());
                }
                let command = command_url.ok_or("CQRS Command requires CHAT_POSTGRES_URL")?;
                let read = read_url.ok_or("CQRS Command requires CHAT_READ_POSTGRES_URL")?;
                let security = budget_security(allow_anonymous, profile)?;
                let bypass_auth = security.is_bypass();
                let (command_pool, read_primary) = tokio::try_join!(
                    sqlx::PgPool::connect(&command),
                    sqlx::PgPool::connect(&read),
                )?;
                let host = build_cqrs_command_host(command_pool, read_primary, security).await?;
                let address = optional_env("CHAT_LISTEN_ADDR")?
                    .unwrap_or_else(|| "127.0.0.1:8090".to_owned());
                let listener = tokio::net::TcpListener::bind(&address).await?;
                tracing::info!(%address, %profile, bypass_auth, "Messages CQRS Command listening");
                host.serve(listener, shutdown_signal()).await?;
            }
            Some("query") => {
                if command_url.is_some() || read_url.is_some() {
                    return Err(
                        "CQRS Query accepts no Command Store or writable Read Store DSN".into(),
                    );
                }
                let replica_url =
                    replica_url.ok_or("CQRS Query requires CHAT_QUERY_POSTGRES_URL")?;
                let security = budget_security(allow_anonymous, profile)?;
                let bypass_auth = security.is_bypass();
                let pool = sqlx::PgPool::connect(&replica_url).await?;
                let host =
                    build_replica_query_host(pool, notification_options()?, security).await?;
                let address = optional_env("CHAT_LISTEN_ADDR")?
                    .unwrap_or_else(|| "127.0.0.1:8091".to_owned());
                let listener = tokio::net::TcpListener::bind(&address).await?;
                tracing::info!(%address, %profile, bypass_auth, "Messages CQRS Query listening");
                host.serve(listener, shutdown_signal()).await?;
            }
            _ => return Err("Cqrs requires CHAT_CQRS_ROLE=command or query".into()),
        }
        return Ok(());
    }
    if profile == DeploymentProfile::BudgetCqrs {
        let command = command_url.ok_or("BudgetCqrs requires CHAT_POSTGRES_URL")?;
        let read = read_url.ok_or("BudgetCqrs requires CHAT_READ_POSTGRES_URL")?;
        let security = budget_security(allow_anonymous, profile)?;
        let bypass_auth = security.is_bypass();
        let options = notification_options()?;
        let (command_pool, read_pool) = tokio::try_join!(
            sqlx::PgPool::connect(&command),
            sqlx::PgPool::connect(&read),
        )?;
        let host = build_budget_cqrs_host(command_pool, read_pool, options, security).await?;
        let listen_addr =
            optional_env("CHAT_LISTEN_ADDR")?.unwrap_or_else(|| "127.0.0.1:8090".to_owned());
        let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
        tracing::info!(address = %listen_addr, %profile, bypass_auth, "Messages host listening");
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

fn notification_options() -> Result<BudgetCqrsOptions, Box<dyn std::error::Error>> {
    let mut options = BudgetCqrsOptions::default();
    if let Some(value) = optional_env("CHAT_SSE_HEARTBEAT_MS")? {
        options.notification_heartbeat = Duration::from_millis(value.parse()?);
    }
    if let Some(value) = optional_env("CHAT_SSE_MAX_STREAMS")? {
        options.max_notification_streams = value.parse()?;
    }
    Ok(options)
}

fn budget_security(
    allow_anonymous: Option<bool>,
    profile: DeploymentProfile,
) -> Result<BudgetCqrsSecurity, Box<dyn std::error::Error>> {
    let mode = optional_env("AuthMode")?.map(|value| value.trim().to_ascii_lowercase());
    let bypass = match mode.as_deref() {
        None => allow_anonymous.unwrap_or(false),
        Some("bypass") => true,
        // Messages does not have anonymous onboarding routes. In both of
        // these modes the business and notification routes require JWT.
        Some("required" | "optional") => false,
        _ => return Err("AuthMode must be bypass, required or optional".into()),
    };
    if bypass {
        return Ok(BudgetCqrsSecurity::bypass());
    }
    let key = optional_env("CHAT_JWT_SIGNING_KEY")?
        .or(optional_env("Jwt__SigningKey")?)
        .ok_or("BudgetCqrs JWT requires CHAT_JWT_SIGNING_KEY (or Jwt__SigningKey)")?;
    let token = optional_env("CHAT_ACCESS_CONTROL_TOKEN")?
        .or(optional_env("Services__AccessControlToken")?)
        .ok_or(
            "BudgetCqrs JWT requires CHAT_ACCESS_CONTROL_TOKEN (or Services__AccessControlToken)",
        )?;
    let transport = optional_env("CHAT_ACCESS_CONTROL_TRANSPORT")?;
    let access: Arc<dyn AccessVerdictClient> = match transport.as_deref() {
        None | Some("http") => {
            let url = optional_env("CHAT_ACCESS_CONTROL_URL")?
                .or(optional_env("Services__AccessControl")?)
                .unwrap_or_else(|| "http://127.0.0.1:8080/".to_owned());
            Arc::new(HttpAccessVerdictClient::new(&url, &token)?)
        }
        Some("grpc") if profile == DeploymentProfile::BudgetCqrs => {
            let origin = optional_env("CHAT_ACCESS_CONTROL_GRPC_URL")?
                .ok_or("gRPC AccessControl requires CHAT_ACCESS_CONTROL_GRPC_URL")?;
            Arc::new(GrpcAccessVerdictClient::new(&origin, &token)?)
        }
        Some("grpc") => return Err("gRPC AccessControl is only enabled for BudgetCqrs".into()),
        _ => return Err("CHAT_ACCESS_CONTROL_TRANSPORT must be http or grpc".into()),
    };
    tracing::info!(
        transport = transport.as_deref().unwrap_or("http"),
        "AccessControl transport selected"
    );
    Ok(BudgetCqrsSecurity::required(&key, access)?)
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

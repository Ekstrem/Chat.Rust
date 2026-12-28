use agents_api::{
    build_app_with_recipient_access, build_services_with_mode,
    grpc::{pilot_port_from_env, serve_grpc},
    AgentsAuth, HttpRecipientAccessClient,
};
use agents_domain::AgentsContractMode;
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let grpc_port = pilot_port_from_env()?;
    let command_url = std::env::var("CHAT_POSTGRES_URL")?;
    let read_url = std::env::var("CHAT_READ_POSTGRES_URL").unwrap_or_else(|_| command_url.clone());
    let auth = auth_from_env()?;
    let contract_mode = AgentsContractMode::from_env()?;
    let (command_pool, read_pool) = tokio::try_join!(
        sqlx::PgPool::connect(&command_url),
        sqlx::PgPool::connect(&read_url)
    )?;
    let services = build_services_with_mode(command_pool, read_pool, contract_mode).await?;
    let access_control = std::env::var("Services__AccessControl")?;
    let recipient_access = HttpRecipientAccessClient::new(&access_control)?;
    let app = build_app_with_recipient_access(
        services.clone(),
        auth.clone(),
        Arc::new(recipient_access),
    )?;
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    if let Some(grpc_port) = grpc_port {
        let grpc_listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{grpc_port}")).await?;
        tokio::select! {
            result = axum::serve(listener, app) => result?,
            result = serve_grpc(grpc_listener, services, auth) => result?,
        }
    } else {
        axum::serve(listener, app).await?;
    }
    Ok(())
}

fn auth_from_env() -> Result<AgentsAuth, Box<dyn std::error::Error>> {
    let mode = std::env::var("AuthMode")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let key = std::env::var("CHAT_JWT_SIGNING_KEY")
        .or_else(|_| std::env::var("Jwt__SigningKey"))
        .unwrap_or_default();
    match mode.as_str() {
        "required" => Ok(AgentsAuth::required(&key)?),
        "optional" => Ok(AgentsAuth::optional(&key)?),
        "bypass" => Ok(AgentsAuth::Bypass),
        _ if !key.trim().is_empty() => Ok(AgentsAuth::required(&key)?),
        _ if std::env::var("CHAT_ALLOW_ANONYMOUS")
            .is_ok_and(|value| value.eq_ignore_ascii_case("true"))
            || matches!(
                std::env::var("CHAT_ENVIRONMENT").as_deref(),
                Ok("Development" | "Testing")
            ) =>
        {
            Ok(AgentsAuth::Bypass)
        }
        _ => {
            Err("AuthMode=required needs CHAT_JWT_SIGNING_KEY with at least 32 UTF-8 bytes".into())
        }
    }
}

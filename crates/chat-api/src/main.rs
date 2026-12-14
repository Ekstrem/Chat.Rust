use std::env;

use chat_api::{build_postgres_app, build_single_app};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("chat_api=info")),
        )
        .init();

    let listen_addr = env::var("CHAT_LISTEN_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let allow_anonymous = env::var("CHAT_ALLOW_ANONYMOUS")
        .ok()
        .and_then(|value| value.parse::<bool>().ok())
        .unwrap_or(true);

    let command_url = optional_env("CHAT_POSTGRES_URL")?;
    let read_url = optional_env("CHAT_READ_POSTGRES_URL")?;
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

fn optional_env(name: &str) -> Result<Option<String>, env::VarError> {
    match env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(error) => Err(error),
    }
}

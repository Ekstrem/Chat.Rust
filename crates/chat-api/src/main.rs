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

    let app = match env::var("CHAT_POSTGRES_URL") {
        Ok(url) => {
            let pool = sqlx::PgPool::connect(&url).await?;
            build_postgres_app(pool, allow_anonymous).await?
        }
        Err(_) => build_single_app(allow_anonymous).await,
    };
    let listener = tokio::net::TcpListener::bind(&listen_addr).await?;
    tracing::info!(address = %listen_addr, allow_anonymous, "Chat Single API listening");
    axum::serve(listener, app).await?;
    Ok(())
}

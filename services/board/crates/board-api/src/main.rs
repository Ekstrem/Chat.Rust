#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt().with_env_filter("warn").init();
    let config = board_api::StandaloneConfig::from_env()?;
    let store = board_storage::BoardStore::connect(&config.database_url).await?;
    store.migrate().await?;
    let app = board_api::build_app(
        store.clone(),
        config.options.clone(),
        &config.jwt_signing_key,
    )?;
    if config.enable_poller {
        board_api::spawn_poller(store, config.options);
    }
    let listener = tokio::net::TcpListener::bind(&config.bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

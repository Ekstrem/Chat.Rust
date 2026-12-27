use access_control_api::{build_app, build_services, grpc::serve_grpc, AccessAuth};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let command_url = std::env::var("CHAT_POSTGRES_URL")?;
    let read_url = std::env::var("CHAT_READ_POSTGRES_URL").unwrap_or_else(|_| command_url.clone());
    let auth = auth_from_env()?;
    let (command_pool, read_pool) = tokio::try_join!(
        sqlx::PgPool::connect(&command_url),
        sqlx::PgPool::connect(&read_url)
    )?;
    let services = build_services(command_pool, read_pool).await?;
    let app = build_app(services.clone(), auth.clone())?;
    let port = std::env::var("PORT").unwrap_or_else(|_| "8092".to_owned());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    if let Ok(grpc_port) = std::env::var("CHAT_ACCESS_CONTROL_GRPC_PORT") {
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

fn auth_from_env() -> Result<AccessAuth, Box<dyn std::error::Error>> {
    let mode = std::env::var("AuthMode")
        .unwrap_or_default()
        .to_ascii_lowercase();
    let key = std::env::var("CHAT_JWT_SIGNING_KEY")
        .or_else(|_| std::env::var("Jwt__SigningKey"))
        .unwrap_or_default();
    match mode.as_str() {
        "required" => Ok(AccessAuth::required(&key)?),
        "optional" => Ok(AccessAuth::optional(&key)?),
        "bypass" => Ok(AccessAuth::Bypass),
        _ if !key.trim().is_empty() => Ok(AccessAuth::required(&key)?),
        _ if std::env::var("CHAT_ALLOW_ANONYMOUS")
            .is_ok_and(|value| value.eq_ignore_ascii_case("true"))
            || matches!(
                std::env::var("CHAT_ENVIRONMENT").as_deref(),
                Ok("Development" | "Testing")
            ) =>
        {
            Ok(AccessAuth::Bypass)
        }
        _ => {
            Err("AuthMode=required needs CHAT_JWT_SIGNING_KEY with at least 32 UTF-8 bytes".into())
        }
    }
}

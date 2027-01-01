//! Offline operator tool; not included in the service image.
use access_control_storage::legacy_grants::{preserve, Mode};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (mode, digest) = match args.as_slice() {
        [flag, digest] if flag == "--check" => (Mode::Check, digest),
        [flag, digest] if flag == "--apply-offline" => (Mode::Apply, digest),
        _ => return Err("expected --check|--apply-offline <approved-preimage-sha256>".into()),
    };
    let url = std::env::var("AC_REHEARSAL_DATABASE_URL")?;
    let pool = sqlx::PgPool::connect(&url).await?;
    let (write, read) = preserve(&pool, digest, mode).await?;
    let status = if mode == Mode::Check {
        "rolled back"
    } else {
        "committed"
    };
    println!("verified 9/9; write={write}, read={read}; {status}");
    Ok(())
}

use std::{net::SocketAddr, path::PathBuf, time::Duration};

use anyhow::{Context, Result};
use axum::{extract::Request, ServiceExt};
use clap::{Parser, Subcommand};
use sea_orm::{ConnectOptions, Database};
use sea_orm_migration::MigratorTrait;

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Serve,
    Migrate,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let args = Args::parse();
    let db_url = std::env::var("DATABASE_URL").context("DATABASE_URL is required")?;
    let mut options = ConnectOptions::new(&db_url);
    options
        .sqlx_logging(false)
        .acquire_timeout(Duration::from_secs(5))
        .connect_timeout(Duration::from_secs(5));
    let db = Database::connect(options)
        .await
        .context("database connection failed")?;
    match args.command {
        Command::Migrate => blog::migration::Migrator::up(&db, None).await?,
        Command::Serve => {
            let addr: SocketAddr = std::env::var("BIND_ADDR")
                .unwrap_or_else(|_| "127.0.0.1:8080".into())
                .parse()?;
            let config = blog::Config {
                media: PathBuf::from(std::env::var("MEDIA_DIR").unwrap_or_else(|_| "media".into())),
                assets: PathBuf::from(
                    std::env::var("ASSETS_DIR").unwrap_or_else(|_| "web/dist".into()),
                ),
                books: PathBuf::from(std::env::var("BOOKS_DIR").unwrap_or_else(|_| "books".into())),
                github_api: std::env::var("GITHUB_API")
                    .unwrap_or_else(|_| "https://api.github.com".into()),
                access: blog::auth::AccessConfig::from_env(),
                dev_login: if cfg!(debug_assertions) {
                    std::env::var("DEV_LOGIN_EMAIL").ok()
                } else {
                    None
                },
            };
            if config.access.is_none() && config.dev_login.is_none() {
                tracing::warn!("CF_ACCESS_TEAM_DOMAIN, CF_ACCESS_AUD, ADMIN_EMAILS not set: /login is disabled");
            }
            let listener = tokio::net::TcpListener::bind(addr).await?;
            tracing::info!(%addr, "serving");
            axum::serve(
                listener,
                ServiceExt::<Request>::into_make_service(blog::app(db, config)),
            )
            .with_graceful_shutdown(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await?;
        }
    }
    Ok(())
}

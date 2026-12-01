use clap::{Parser, Subcommand};
use harness_server::admin::{self, AdminCmd};
use sqlx::postgres::PgPoolOptions;

#[derive(Parser)]
#[command(
    name = "harness-server",
    about = "harness-engineer shared memory server"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Administrative commands (run with DATABASE_URL; never exposed over HTTP)
    Admin {
        #[command(subcommand)]
        cmd: AdminCmd,
    },
    /// Run the HTTP + MCP server
    Serve,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let cli = Cli::parse();
    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&std::env::var("DATABASE_URL")?)
        .await?;
    match cli.cmd {
        Cmd::Admin { cmd } => {
            print!("{}", admin::run(&db, cmd).await?);
            Ok(())
        }
        Cmd::Serve => serve(db).await,
    }
}

async fn serve(db: sqlx::PgPool) -> anyhow::Result<()> {
    use harness_server::{adapters::embed::Embedder, backfill, http, state::AppState};
    let allowed_hosts: Vec<String> = std::env::var("HARNESS_ALLOWED_HOSTS")
        .unwrap_or_else(|_| "localhost,127.0.0.1".into())
        .split(',')
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();
    let state = AppState {
        db,
        embedder: Embedder::from_env(),
    };
    tokio::spawn(backfill::run_backfill(state.clone()));
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    tracing::info!(port = %port, "harness-server listening");
    axum::serve(listener, http::router(state, allowed_hosts)).await?;
    Ok(())
}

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
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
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
        Cmd::Admin { cmd } => admin::run(&db, cmd).await,
    }
}

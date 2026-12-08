use clap::{Parser, Subcommand};
use harness_server::admin::{self, AdminCmd};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgSslMode};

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
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,rmcp=error".into()),
        )
        .init();
    let cli = Cli::parse();
    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect_with(connect_options(
            &std::env::var("DATABASE_URL")?,
            std::env::var_os("PGHOSTADDR").is_some(),
        )?)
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
    let allowed_hosts =
        http::parse_allowed_hosts(std::env::var("HARNESS_ALLOWED_HOSTS").ok().as_deref())?;
    let state = AppState {
        db,
        embedder: Embedder::from_env(),
    };
    tokio::spawn(backfill::run_backfill(state.clone()));
    let port = std::env::var("PORT").unwrap_or_else(|_| "8080".into());
    let listener = tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await?;
    tracing::info!(port = %port, "harness-server listening");
    axum::serve(listener, http::router(state, allowed_hosts))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

/// Docker stops a container with SIGTERM; ctrl-c covers local runs.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let sigterm = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let sigterm = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = sigterm => {}
    }
}

/// A database on another machine is reached over TLS or not at all. sqlx's own default asks for
/// TLS and falls back to plain text when it is refused, which anyone on the path can arrange.
/// Only a loopback host counts as this machine, and only when no `hostaddr` (in the URL, or
/// `address_in_env` for `PGHOSTADDR`) sends the connection somewhere else under that name.
fn connect_options(url: &str, address_in_env: bool) -> anyhow::Result<PgConnectOptions> {
    let options: PgConnectOptions = url.parse()?;
    let host = options.get_host().trim_matches(['[', ']']);
    let local = matches!(host, "localhost" | "127.0.0.1" | "::1")
        && !address_in_env
        && !url.contains("hostaddr");
    let weak = matches!(
        options.get_ssl_mode(),
        PgSslMode::Disable | PgSslMode::Allow | PgSslMode::Prefer
    );
    Ok(if weak && !local {
        options.ssl_mode(PgSslMode::Require)
    } else {
        options
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_on_another_machine_is_reached_over_tls() {
        let mode = |url: &str| connect_options(url, false).unwrap().get_ssl_mode();
        for url in [
            "postgres://u:p@db.example.com/harness",
            "postgres://u:p@db.example.com/harness?sslmode=disable",
            "postgres://u:p@db.example.com/harness?sslmode=prefer",
            "postgres://u:p@10.0.0.5/harness",
            "postgres://u:p@[2001:db8::1]/harness",
            "postgres://u:p@production/harness?sslmode=disable",
            "postgres://u:p@localhost/harness?hostaddr=203.0.113.7&sslmode=disable",
        ] {
            assert!(matches!(mode(url), PgSslMode::Require), "{url}");
        }
        assert!(matches!(
            mode("postgres://u:p@db.example.com/harness?sslmode=verify-full"),
            PgSslMode::VerifyFull
        ));
        for url in [
            "postgres://u:p@localhost/harness",
            "postgres://u:p@127.0.0.1:5432/harness",
            "postgres://u:p@[::1]/harness",
        ] {
            assert!(matches!(mode(url), PgSslMode::Prefer), "{url}");
        }
        let pinned = connect_options("postgres://u:p@localhost/harness", true).unwrap();
        assert!(matches!(pinned.get_ssl_mode(), PgSslMode::Require));
        assert!(connect_options("not a url", false).is_err());
    }
}

mod client;
mod commands;
mod settings;

use clap::{Parser, Subcommand};
use settings::Home;
use std::io::Read;

#[derive(Parser)]
#[command(name = "harness", about = "Team memory for Claude Code and Codex")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Map this repo to a harness project (writes .harness/config.toml; commit it)
    Init {
        #[arg(long)]
        project: String,
    },
    /// Search team memory
    Search {
        query: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Show one memory
    Get {
        name: String,
        #[arg(long)]
        project: Option<String>,
    },
    /// Agent hook entry points (installed by `harness setup`)
    Hook {
        #[command(subcommand)]
        event: HookEvent,
    },
}

#[derive(Subcommand)]
enum HookEvent {
    SessionStart,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let cwd = std::env::current_dir()?;
    if let Cmd::Hook {
        event: HookEvent::SessionStart,
    } = cli.cmd
    {
        let mut stdin = String::new();
        let _ = std::io::stdin().take(1 << 20).read_to_string(&mut stdin);
        let engine = std::env::var("HARNESS_ENGINE").is_ok_and(|v| v == "1");
        if let Ok(home) = Home::from_env()
            && let Some(line) = commands::hook::session_start(&home, &stdin, engine, &cwd).await
        {
            println!("{line}");
        }
        std::process::exit(0); // a hook must never fail the session
    }
    let home = Home::from_env()?;
    match cli.cmd {
        Cmd::Init { project } => {
            let path = commands::init::init(&home, &cwd, &project).await?;
            println!(
                "wrote {} — commit it so teammates and worktrees map to {project}",
                path.display()
            );
        }
        Cmd::Search { query, project } => {
            commands::search::search(&home, &cwd, project, &query).await?
        }
        Cmd::Get { name, project } => commands::search::get(&home, &cwd, project, &name).await?,
        Cmd::Hook { .. } => unreachable!("handled above"),
    }
    Ok(())
}

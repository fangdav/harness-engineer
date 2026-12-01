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
    /// Connect this machine: store the key, register MCP with Claude Code and Codex, install hooks
    Setup {
        #[arg(long)]
        server: String,
        #[arg(long)]
        key: String,
    },
    /// Check this machine's harness setup
    Doctor,
    /// Import a directory of frontmatter memory files (e.g. ~/.claude/memory-pools/fight-stack)
    Import {
        dir: std::path::PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        dry_run: bool,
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
        Cmd::Setup { server, key } => {
            let opts = commands::setup::SetupOpts {
                server,
                key,
                shell: std::env::var("SHELL").unwrap_or_default(),
                harness_bin: std::env::current_exe()?,
            };
            let mut run = |cmd: &str, args: &[String]| -> anyhow::Result<()> {
                let out = std::process::Command::new(cmd).args(args).output()?;
                anyhow::ensure!(
                    out.status.success(),
                    "{cmd} {} failed: {}",
                    args.join(" "),
                    String::from_utf8_lossy(&out.stderr).trim()
                );
                Ok(())
            };
            for line in commands::setup::setup(&home, &opts, &mut run).await? {
                println!("✓ {line}");
            }
            println!(
                "Next: `harness init --project <slug>` in each repo, then restart your shell."
            );
        }
        Cmd::Doctor => {
            let claude_ok = std::process::Command::new("claude")
                .args(["mcp", "get", "harness"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            let checks = commands::doctor::doctor(&home, &cwd, claude_ok).await;
            for c in &checks {
                println!(
                    "{} {:<12} {}",
                    if c.ok { "PASS" } else { "FAIL" },
                    c.name,
                    c.detail
                );
            }
            if checks.iter().any(|c| !c.ok) {
                std::process::exit(1);
            }
        }
        Cmd::Import {
            dir,
            project,
            dry_run,
        } => {
            let s = commands::import::import(&home, &dir, &project, dry_run).await?;
            println!(
                "imported {}  skipped (already existed) {}  rejected {}  type defaulted to project {}",
                s.imported,
                s.skipped,
                s.rejected.len(),
                s.defaulted_type.len()
            );
            for (file, why) in &s.rejected {
                println!("  rejected {file}: {why}");
            }
        }
        Cmd::Hook { .. } => unreachable!("handled above"),
    }
    Ok(())
}

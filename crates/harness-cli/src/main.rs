#[expect(dead_code, reason = "the daemon runs the engine from Task 5")]
mod adapters;
mod client;
mod commands;
mod daemon;
mod process;
mod settings;

use anyhow::Context;
use clap::{Parser, Subcommand};
use commands::doctor::{self, Check};
use settings::Home;
use std::time::Duration;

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
        /// Your API key. Leave it out to be asked for it, so it stays out of shell history and `ps`.
        #[arg(long)]
        key: Option<String>,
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
    /// Run the fast lane: watch the queue and file lessons (started by the LaunchAgent)
    Daemon {
        /// Run one pass and exit
        #[arg(long)]
        once: bool,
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
    End,
}

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);
const PASS_EVERY: Duration = Duration::from_secs(30);

fn key_in_env() -> bool {
    std::env::var_os("HARNESS_API_KEY").is_some_and(|v| !v.is_empty())
}

/// Prints one line per check; true when all passed.
fn print_checks(checks: &[Check]) -> bool {
    for c in checks {
        println!(
            "{} {:<12} {}",
            if c.ok { "PASS" } else { "FAIL" },
            c.name,
            c.detail
        );
    }
    checks.iter().all(|c| c.ok)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Cmd::Hook { event } = &cli.cmd {
        let engine = std::env::var("HARNESS_ENGINE").is_ok_and(|v| v == "1");
        if let Ok(home) = Home::from_env() {
            match event {
                HookEvent::SessionStart => {
                    // The process cwd may have been deleted; that must not fail the hook.
                    let cwd = std::env::current_dir().ok();
                    if let Some(line) = commands::hook::run(&home, engine, cwd.as_deref()).await {
                        println!("{line}");
                    }
                }
                HookEvent::End => {
                    let stdin =
                        commands::hook::read_within(std::io::stdin(), commands::hook::END_BUDGET);
                    commands::hook::end(&home, &stdin, engine, chrono::Utc::now());
                }
            }
        }
        std::process::exit(0); // a hook must never fail the session
    }
    let home = Home::from_env()?;
    let cwd = std::env::current_dir().context("could not read the current directory")?;
    let mut run = |cmd: &str, args: &[String]| process::run(cmd, args, COMMAND_TIMEOUT);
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
            let key = match key {
                Some(key) => key,
                None => {
                    eprint!("Paste your harness API key: ");
                    commands::setup::read_key(&mut std::io::stdin().lock())?
                }
            };
            let opts = commands::setup::SetupOpts {
                server,
                key,
                shell: std::env::var("SHELL").unwrap_or_default(),
                harness_bin: std::env::current_exe()?,
                cwd,
                key_in_env: key_in_env(),
            };
            let mut done = Vec::new();
            let result = commands::setup::setup(&home, &opts, &mut run, &mut done).await;
            for line in &done {
                println!("✓ {line}");
            }
            let all_ok = print_checks(&result?);
            println!(
                "Next: `harness init --project <slug>` in each repo, then restart your shell."
            );
            if !all_ok {
                std::process::exit(1);
            }
        }
        Cmd::Doctor => {
            let shell = std::env::var("SHELL").unwrap_or_default();
            let env = doctor::Env {
                shell: &shell,
                key_in_env: key_in_env(),
                just_set_up: false,
            };
            if !print_checks(&doctor::doctor(&home, &cwd, &env, &mut run).await) {
                std::process::exit(1);
            }
        }
        Cmd::Import {
            dir,
            project,
            dry_run,
        } => {
            let s = commands::import::import(&home, &dir, &project, dry_run).await?;
            print!("{}", s.report(dry_run));
            if let Some(e) = s.error {
                anyhow::bail!("import stopped at a failed batch (counts above): {e}");
            }
        }
        Cmd::Daemon { once } => {
            let Some(_lock) = daemon::state::lock(&home)? else {
                println!("another harness daemon is running");
                return Ok(());
            };
            loop {
                let lane = settings::load_fast_lane(&home)?;
                if daemon::state::is_paused(&home) {
                    println!("paused");
                } else {
                    let items = daemon::queue::read_all(&home.queue_dir());
                    for batch in
                        daemon::pass::due_batches(items, chrono::Utc::now(), lane.debounce_secs)
                    {
                        println!("due: {} {} sessions", batch.project, batch.items.len());
                    }
                }
                if once {
                    break;
                }
                tokio::time::sleep(PASS_EVERY).await;
            }
        }
        Cmd::Hook { .. } => unreachable!("handled above"),
    }
    Ok(())
}

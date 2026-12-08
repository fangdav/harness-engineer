mod adapters;
mod client;
mod commands;
mod daemon;
mod launchd;
mod process;
mod settings;
mod slow_lane;

use anyhow::Context;
use clap::{Parser, Subcommand};
use commands::doctor::{self, Check};
use daemon::fast_lane::Server;
use harness_core::{
    change::StaleTarget,
    condenser::{CondenserConfig, Keep},
};
use settings::Home;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "harness",
    version,
    about = "Team memory for Claude Code and Codex"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Map this repo to a harness project (writes .harness/config.toml; commit it)
    Init {
        /// The project's slug on the server, as `harness doctor` lists it
        #[arg(long)]
        project: String,
    },
    /// Search team memory
    Search {
        /// What to look for, in plain words
        query: String,
        /// The project to search. Left out, it is the one `harness init` set for this repo
        #[arg(long)]
        project: Option<String>,
    },
    /// Show one memory
    Get {
        /// The memory's name, as a search result shows it
        name: String,
        /// The project to read from. Left out, it is the one `harness init` set for this repo
        #[arg(long)]
        project: Option<String>,
    },
    /// Connect this machine: store the key, register MCP with Claude Code and Codex, install hooks
    Setup {
        /// The server's address. Leave it out to set up again with the address and key saved
        /// by an earlier setup, which is how to restart a daemon that is not running.
        #[arg(long)]
        server: Option<String>,
        /// Your API key. Leave it out to be asked for it, so it stays out of shell history
        /// and `ps`. With `--server` left out too, the saved key is kept and nothing is asked.
        #[arg(long)]
        key: Option<String>,
    },
    /// Check this machine's harness setup
    Doctor,
    /// Import a folder of memory files, each a markdown file with frontmatter
    Import {
        /// The folder of `.md` files. Subfolders and `MEMORY.md` are left out
        dir: std::path::PathBuf,
        /// The project the memories go to, visible to all its members
        #[arg(long)]
        project: String,
        /// Read and check the files and print the counts, sending nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Run in the background: file the lessons of finished sessions as team memories, and make
    /// the nightly run (started at login by `harness setup`)
    Daemon {
        /// Run one pass and exit
        #[arg(long)]
        once: bool,
    },
    /// Show what harness is doing: the daemon, the queue, today's runs and their cost, and the
    /// last nightly run
    Status {
        /// Print JSON instead of text (the menu-bar app reads this)
        #[arg(long)]
        json: bool,
    },
    /// Start nothing new (no lessons filed, no nightly run) until `harness resume`; sessions keep queuing
    Pause,
    /// Undo `harness pause`
    Resume,
    /// List the open pull requests harness made on the repos under `[slow_lane] repos`
    Proposals {
        /// Print JSON instead of text (the menu-bar app reads this)
        #[arg(long)]
        json: bool,
    },
    /// Make the nightly run now: turn friction that came back in several sessions into pull requests
    /// on each repo's agent instructions
    Nightly {
        /// Run on this checkout only, instead of the `[slow_lane] repos` list in config.toml
        #[arg(long)]
        repo: Option<std::path::PathBuf>,
        /// Stop before anything reaches GitHub and print what would be opened
        #[arg(long)]
        dry_run: bool,
        /// Also open pull requests for change kinds whose skill has no recorded eval pass; the
        /// title and body say so
        #[arg(long)]
        allow_unpassed: bool,
    },
    /// Developer command: condense these transcripts and run the fast-lane engine once, now
    #[command(hide = true)]
    EngineRun {
        #[arg(long)]
        project: String,
        /// Use this server and the key in HARNESS_API_KEY instead of the saved settings
        #[arg(long)]
        server: Option<String>,
        #[command(flatten)]
        keep: CondenserFlags,
        /// Use this `claude` instead of the configured one (tests and the ablation's dry run)
        #[arg(long)]
        claude_path: Option<std::path::PathBuf>,
        #[arg(required = true)]
        transcripts: Vec<std::path::PathBuf>,
    },
    /// Developer command: print the sizes of one condensed transcript, never its text
    #[command(hide = true)]
    Condense {
        transcript: std::path::PathBuf,
        #[command(flatten)]
        keep: CondenserFlags,
        /// Also write the condensed text to this file (mode 0600)
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// Developer command: count the signals in these transcripts; prints counts, never text
    #[command(hide = true)]
    Signals {
        #[arg(required = true)]
        transcripts: Vec<std::path::PathBuf>,
    },
    /// Developer command: judge the uncommitted change in a clone with the product's diff check.
    /// The JSON is the answer; the exit code is 0 for a refusal too
    #[command(hide = true)]
    CheckChange {
        #[arg(long)]
        repo: std::path::PathBuf,
        /// For a staleness run: the file the dead reference is in
        #[arg(long, requires = "stale_ref")]
        stale_file: Option<String>,
        /// For a staleness run: the dead reference a deleted line must hold
        #[arg(long, requires = "stale_file")]
        stale_ref: Option<String>,
    },
    /// Developer command: run one slow-lane skill in a folder holding `repo/` and its input
    /// files, and print the engine record. The eval harness runs every case through this
    #[command(hide = true)]
    SlowRun {
        #[arg(long)]
        skill: slow_lane::Skill,
        #[arg(long)]
        work: std::path::PathBuf,
        /// Use this `claude` instead of the configured one
        #[arg(long)]
        claude_path: Option<std::path::PathBuf>,
        /// Run on a model other than the flags file's (plumbing checks; never the run of record)
        #[arg(long)]
        model: Option<String>,
    },
    /// Developer command: print the slow-lane flags and skill text this binary was built with.
    /// The eval harness records its pass against these, never against the files on disk
    #[command(hide = true)]
    SlowSkills,
    /// Agent hook entry points (installed by `harness setup`)
    Hook {
        #[command(subcommand)]
        event: HookEvent,
    },
}

/// What the condenser keeps beyond the base format: the ablation's arms.
#[derive(clap::Args)]
struct CondenserFlags {
    #[arg(long)]
    queue: bool,
    #[arg(long, default_value = "off")]
    thinking: Keep,
    #[arg(long, default_value = "off")]
    ok_output: Keep,
}

impl From<CondenserFlags> for CondenserConfig {
    fn from(flags: CondenserFlags) -> Self {
        CondenserConfig {
            queue: flags.queue,
            thinking: flags.thinking,
            ok_output: flags.ok_output,
        }
    }
}

#[derive(Subcommand)]
enum HookEvent {
    SessionStart,
    End,
}

const COMMAND_TIMEOUT: Duration = Duration::from_secs(10);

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

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if let Cmd::Hook { event } = &cli.cmd {
        commands::hook::exit_zero_on_panic();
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
            let (server, key) = settings::setup_target(&home, server, key)?;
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
                path_var: std::env::var_os("PATH").unwrap_or_default(),
                proxy: ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]
                    .into_iter()
                    .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty())),
                install_agent: cfg!(target_os = "macos"),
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
                check_agent: cfg!(target_os = "macos"),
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
        Cmd::Daemon { once } => commands::daemon::run(&home, once).await?,
        Cmd::Status { json } => {
            let status = commands::status::gather(&home, chrono::Utc::now(), &mut run)?;
            if json {
                println!("{}", commands::status::json(&status));
            } else {
                print!("{}", commands::status::render(&status));
            }
        }
        Cmd::Pause => {
            commands::status::pause(&home)?;
            println!(
                "paused: nothing new starts until `harness resume` (a run already going finishes). Sessions keep queuing."
            );
        }
        Cmd::Resume => {
            commands::status::resume(&home)?;
            println!("resumed: queued sessions are processed from the next pass on.");
        }
        Cmd::Proposals { json } => {
            let mut run =
                |cmd: &str, args: &[String]| process::run(cmd, args, process::NETWORK_TIMEOUT);
            let found = commands::proposals::gather(&home, &mut run);
            if json {
                println!("{}", serde_json::to_string(&found)?);
            } else {
                print!("{}", commands::proposals::render(&found));
            }
        }
        Cmd::EngineRun {
            project,
            server,
            keep,
            claude_path,
            transcripts,
        } => {
            let mut lane = settings::load_fast_lane(&home)?;
            lane.condenser = keep.into();
            if let Some(path) = claude_path {
                lane.claude_path = path;
            }
            let (url, key) = match server {
                Some(url) => (
                    url,
                    std::env::var("HARNESS_API_KEY")
                        .context("--server needs the key in HARNESS_API_KEY")?,
                ),
                None => {
                    let (cfg, key) = settings::load(&home)?;
                    (cfg.server_url, key)
                }
            };
            let server = Server {
                url: &url,
                key: &key,
            };
            let report = commands::engine_run::engine_run(
                &home,
                &lane,
                &server,
                &project,
                &transcripts,
                chrono::Utc::now(),
            )?;
            println!("{}", serde_json::to_string(&report)?);
            if !report.engine.ok() {
                std::process::exit(1);
            }
        }
        Cmd::Condense {
            transcript,
            keep,
            out,
        } => {
            let sizes =
                commands::engine_run::condense_file(&transcript, &keep.into(), out.as_deref())?;
            println!("{}", serde_json::to_string(&sizes)?);
        }
        Cmd::Signals { transcripts } => {
            let counts = commands::slow::signal_counts(&transcripts, chrono::Utc::now())?;
            println!("{}", serde_json::to_string(&counts)?);
        }
        Cmd::CheckChange {
            repo,
            stale_file,
            stale_ref,
        } => {
            let stale = stale_file
                .zip(stale_ref)
                .map(|(file, reference)| StaleTarget { file, reference });
            let verdict = commands::slow::check_change(&mut run, &repo, stale.as_ref());
            println!("{verdict}");
        }
        Cmd::SlowRun {
            skill,
            work,
            claude_path,
            model,
        } => {
            let record =
                commands::slow::slow_run(&home, skill, &work, claude_path, model.as_deref())?;
            println!("{}", serde_json::to_string(&record)?);
            if !record.ok() {
                std::process::exit(1);
            }
        }
        Cmd::Nightly {
            repo,
            dry_run,
            allow_unpassed,
        } => {
            let opts = commands::slow::NightlyOpts {
                repo: match repo {
                    Some(repo) => Some(std::path::absolute(repo)?),
                    None => None,
                },
                dry_run,
                allow_unpassed,
            };
            let mut run =
                |cmd: &str, args: &[String]| process::run(cmd, args, process::NETWORK_TIMEOUT);
            match commands::slow::nightly(&home, &opts, chrono::Utc::now(), &mut run)? {
                None => println!("paused: `harness resume` starts runs again."),
                Some(actions) if actions.is_empty() => println!(
                    "nothing to do: no repo is listed under [slow_lane] repos, or no friction came back in 2 sessions."
                ),
                Some(actions) => {
                    for a in actions {
                        let about = match a.fingerprint.is_empty() {
                            true => String::new(),
                            false => format!(" [{}]", a.fingerprint),
                        };
                        println!("{} {}: {}{about}", a.project, a.what, a.detail);
                    }
                }
            }
        }
        Cmd::SlowSkills => println!("{}", commands::slow::built_skills()),
        Cmd::Hook { .. } => unreachable!("handled above"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    #[test]
    fn every_option_and_argument_of_a_listed_command_has_help() {
        fn bare(command: &clap::Command, found: &mut Vec<String>) {
            for arg in command.get_arguments().filter(|a| !a.is_hide_set()) {
                if arg.get_help().is_none() {
                    found.push(format!("{} {}", command.get_name(), arg.get_id()));
                }
            }
            for sub in command.get_subcommands().filter(|c| !c.is_hide_set()) {
                bare(sub, found);
            }
        }
        let mut found = Vec::new();
        bare(&super::Cli::command(), &mut found);
        assert_eq!(found, Vec::<String>::new());
    }
}

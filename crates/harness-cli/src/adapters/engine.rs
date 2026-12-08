//! The only place that starts `claude` (rule 11). The fast lane's flags are the isolation recipe
//! in docs/plans/02-laptop-app-fast-lane/spec.md §5; the slow lane's are
//! skills/slow-lane/flags.json (03 spec §7). Change them there first.

use anyhow::Context;
use harness_core::{
    change::{self, Reply},
    secrets,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const PROMPT: &str = include_str!("fast_lane_prompt.md");
pub const TIMEOUT: Duration = Duration::from_secs(15 * 60);
const ALLOWED_TOOLS: &str =
    "mcp__harness__memory_search,mcp__harness__memory_get,mcp__harness__memory_write";
const OUTPUT_FILE: &str = "engine-output.json";
const STDERR_FILE: &str = "engine-stderr.txt";
/// More than this from one run is noise, and reading it all could stall the daemon.
const STDERR_KEPT: u64 = 64 * 1024;
const UNAVAILABLE: &str = "memory unavailable";
const LINE_CHARS: usize = 200;
const NAME_CHARS: usize = 80;
/// Every slow-lane flag. The eval pass in evals/slow-lane/passed.json is tied to this text.
pub const SLOW_FLAGS: &str = include_str!("../../../../skills/slow-lane/flags.json");
pub const SLOW_TIMEOUT: Duration = Duration::from_secs(20 * 60);

pub struct EngineRun<'a> {
    pub claude_path: &'a Path,
    /// launchd gives the daemon no shell profile, so a proxy the shell sets must be passed on here.
    pub proxy: Option<&'a str>,
    pub model: &'a str,
    pub max_turns: u32,
    pub server_url: &'a str,
    pub key: &'a str,
    /// The one project the server lets this run write to.
    pub project: &'a str,
    /// The run's own folder: the cwd, and the only place the engine can read.
    pub work_dir: &'a Path,
    pub prompt: &'a str,
    pub timeout: Duration,
    pub stderr: &'a File,
}

/// What the daemon keeps from a run: numbers, statuses and names, never the model's own words (rule 2).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EngineResult {
    pub exit_ok: bool,
    pub is_error: bool,
    pub subtype: String,
    /// The HTTP status of the API error that ended the run, when Claude Code reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_error_status: Option<u64>,
    pub num_turns: u64,
    pub total_cost_usd: f64,
    pub duration_ms: u64,
    /// Only the protocol lines of the final reply (`protocol_lines`).
    pub result: String,
    /// Names of the tools the run was refused.
    #[serde(default)]
    pub permission_denials: Vec<String>,
    /// `<server>: <status>` for each MCP server the run started with.
    #[serde(default)]
    pub mcp_servers: Vec<String>,
    /// Names of the tools that returned an error.
    #[serde(default)]
    pub tool_errors: Vec<String>,
}

/// The lines of a final reply that follow the reply protocol, cut to a fixed length. Everything
/// else is dropped: the reply is model text and may quote the transcript.
pub fn protocol_lines(reply: &str) -> String {
    reply
        .lines()
        .filter_map(|l| {
            // The prompt shows the protocol lines as a bulleted list in backticks, and the model
            // often copies that markup along with the line.
            let l = l
                .trim()
                .trim_start_matches(['-', '*', ' '])
                .trim_matches('`');
            if l.contains(UNAVAILABLE) {
                Some(UNAVAILABLE.to_string())
            } else if l.starts_with("filed: ")
                || l.starts_with("superseded: ")
                || l == "nothing to file"
            {
                // It lands in the run log and in `harness status`, and may quote a memory.
                Some(secrets::redact(
                    &l.chars().take(LINE_CHARS).collect::<String>(),
                ))
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl EngineResult {
    pub(crate) fn failed(subtype: &str) -> Self {
        EngineResult {
            is_error: true,
            subtype: subtype.into(),
            ..EngineResult::default()
        }
    }

    /// Why the run does not count, in a few words for the log. None means it succeeded.
    /// Exit 0 alone is not enough: an engine that could not reach memory still exits 0.
    pub fn failure(&self) -> Option<&str> {
        if self.is_error {
            Some(&self.subtype)
        } else if !self.exit_ok {
            Some("exit_nonzero")
        } else if self
            .permission_denials
            .iter()
            .any(|t| t.starts_with("mcp__harness__"))
        {
            Some("memory tool denied")
        } else if self.result.lines().any(|l| l == UNAVAILABLE) {
            Some(UNAVAILABLE)
        } else if self.result.is_empty() {
            Some("reply outside the protocol")
        } else {
            None
        }
    }

    pub fn ok(&self) -> bool {
        self.failure().is_none()
    }
}

fn name(value: &Value) -> Option<String> {
    Some(value.as_str()?.chars().take(NAME_CHARS).collect())
}

/// Names of the tools whose result came back as an error, in first-seen order.
fn tool_errors(events: &[Value]) -> Vec<String> {
    let blocks = |kind: &'static str| {
        events
            .iter()
            .filter(move |e| e["type"] == kind)
            .filter_map(|e| e["message"]["content"].as_array())
            .flatten()
    };
    let called: HashMap<&str, &Value> = blocks("assistant")
        .filter(|b| b["type"] == "tool_use")
        .filter_map(|b| Some((b["id"].as_str()?, &b["name"])))
        .collect();
    let mut names = Vec::new();
    for block in blocks("user").filter(|b| b["type"] == "tool_result" && b["is_error"] == true) {
        let tool = block["tool_use_id"]
            .as_str()
            .and_then(|id| called.get(id))
            .and_then(|n| name(n))
            .unwrap_or_else(|| "?".into());
        if !names.contains(&tool) {
            names.push(tool);
        }
    }
    names
}

/// `${HARNESS_API_KEY}` is expanded by Claude Code from the child's environment, so the key is not in `ps`.
/// `X-Harness-Project` binds the run to one project on the server; without it the server refuses engine writes.
fn mcp_config(server_url: &str, project: &str) -> String {
    let headers = json!({
        "Authorization": "Bearer ${HARNESS_API_KEY}",
        "X-Harness-Source": "engine",
        "X-Harness-Project": project
    });
    json!({"mcpServers": {"harness": {
        "type": "http",
        "url": format!("{}/mcp", server_url.trim_end_matches('/')),
        "headers": headers
    }}})
    .to_string()
}

fn args(run: &EngineRun) -> Vec<String> {
    let mcp = mcp_config(run.server_url, run.project);
    let max_turns = run.max_turns.to_string();
    [
        "-p",
        run.prompt,
        "--model",
        run.model,
        "--restricted",
        "--tools",
        "Read",
        "--allowedTools",
        ALLOWED_TOOLS,
        "--mcp-config",
        &mcp,
        "--strict-mcp-config",
        "--no-session-persistence",
        "--permission-prompts",
        "none",
        "--max-turns",
        &max_turns,
        "--output-format",
        "json",
    ]
    .map(String::from)
    .to_vec()
}

/// One slow-lane skill run in `work_dir`, which holds `repo/` and the input files.
pub struct SkillRun<'a> {
    pub claude_path: &'a Path,
    pub proxy: Option<&'a str>,
    /// The whole skill file. It is the prompt, byte for byte.
    pub skill_text: &'a str,
    /// Developer runs only: a model other than the flags file's. Evals on it cannot be recorded.
    pub model: Option<&'a str>,
    pub work_dir: &'a Path,
    pub timeout: Duration,
    pub stderr: &'a File,
}

fn skill_args(run: &SkillRun) -> Vec<String> {
    let mut flags: Vec<String> = serde_json::from_str(SLOW_FLAGS)
        .expect("flags.json is compiled in; `the_flags_file_is_a_list_of_strings` parses it");
    if let Some(model) = run.model
        && let Some(at) = flags.iter().position(|f| f == "--model")
        && let Some(value) = flags.get_mut(at + 1)
    {
        *value = model.to_string();
    }
    // A skill file starts with `---`, which `claude` reads as an option unless it follows `--`.
    let mut args = vec!["-p".to_string()];
    args.extend(flags);
    args.extend(["--".to_string(), run.skill_text.to_string()]);
    args
}

/// The slow lane's reply protocol (03 spec §7), kept the way `protocol_lines` keeps the fast
/// lane's: the title and summary, or the `no change:` line, and nothing else the model said.
fn slow_protocol_lines(reply: &str) -> String {
    match change::parse_reply(reply) {
        Some(Reply::Change { title, summary }) => format!("title: {title}\nsummary: {summary}"),
        Some(Reply::NoChange(reason)) => format!("no change: {reason}"),
        None => String::new(),
    }
}

#[cfg(test)]
fn parse_output(text: &str) -> Option<EngineResult> {
    parse_output_keeping(text, protocol_lines)
}

/// Stdout is one result object, or an array of events whose last `result` element is the record.
fn parse_output_keeping(text: &str, keep: fn(&str) -> String) -> Option<EngineResult> {
    let value: Value = serde_json::from_str(text).ok()?;
    let events = match &value {
        Value::Array(events) => events.as_slice(),
        Value::Object(_) => std::slice::from_ref(&value),
        _ => return None,
    };
    let record = events.iter().rev().find(|e| e["type"] == "result")?;
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let is_error = record["is_error"].as_bool().unwrap_or(true);
    let reply = record["result"].as_str().unwrap_or_default();
    // A run with no login never reaches the API, so it carries no status; Claude Code's own
    // reply says so. 401 puts it with the other access failures.
    let no_login = is_error && reply.contains("Please run /login");
    Some(EngineResult {
        exit_ok: true,
        is_error,
        subtype: record["subtype"].as_str().unwrap_or_default().to_string(),
        api_error_status: record["api_error_status"]
            .as_u64()
            .or(no_login.then_some(401)),
        num_turns: record["num_turns"].as_u64().unwrap_or(0),
        total_cost_usd: record["total_cost_usd"].as_f64().unwrap_or(0.0),
        duration_ms: record["duration_ms"].as_u64().unwrap_or(0),
        result: keep(reply),
        permission_denials: list(&record["permission_denials"])
            .iter()
            .filter_map(|d| name(d).or_else(|| name(&d["tool_name"])))
            .collect(),
        mcp_servers: events
            .iter()
            .find(|e| e["type"] == "system" && e["subtype"] == "init")
            .map(|init| list(&init["mcp_servers"]))
            .unwrap_or_default()
            .iter()
            .filter_map(|s| Some(format!("{}: {}", name(&s["name"])?, name(&s["status"])?)))
            .collect(),
        tool_errors: tool_errors(events),
    })
}

/// `claude` runs in its own process group (see `run`), so this also ends whatever it started.
fn kill_group(child: &mut Child) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", &format!("-{}", child.id())])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    let _ = child.kill();
    let _ = child.wait();
}

/// Err only when the process could not be started at all. Every other bad end is a failed `EngineResult`.
pub fn run(run: &EngineRun) -> anyhow::Result<EngineResult> {
    spawn(&Spawn {
        claude_path: run.claude_path,
        args: args(run),
        key: run.key,
        proxy: run.proxy,
        work_dir: run.work_dir,
        timeout: run.timeout,
        stderr: run.stderr,
        keep: protocol_lines,
    })
}

/// Runs one slow-lane skill with exactly the flags in `SLOW_FLAGS`. The slow lane gets no
/// harness key and no MCP server. Errors as `run` does.
pub fn run_skill(run: &SkillRun) -> anyhow::Result<EngineResult> {
    spawn(&Spawn {
        claude_path: run.claude_path,
        args: skill_args(run),
        key: "",
        proxy: run.proxy,
        work_dir: run.work_dir,
        timeout: run.timeout,
        stderr: run.stderr,
        keep: slow_protocol_lines,
    })
}

struct Spawn<'a> {
    claude_path: &'a Path,
    args: Vec<String>,
    key: &'a str,
    proxy: Option<&'a str>,
    work_dir: &'a Path,
    timeout: Duration,
    stderr: &'a File,
    /// Which lines of the final reply this lane keeps.
    keep: fn(&str) -> String,
}

/// A file opened, then unlinked: the engine has file tools in its work folder and must not read
/// or rewrite what it printed. The open handle still works.
fn hidden_file(path: &Path) -> std::io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    std::fs::remove_file(path)?;
    Ok(file)
}

fn spawn(run: &Spawn) -> anyhow::Result<EngineResult> {
    // Stdout goes to a file, not a pipe: a pipe fills up while we wait and the child would stall.
    let mut printed = hidden_file(&run.work_dir.join(OUTPUT_FILE))?;
    let mut said = hidden_file(&run.work_dir.join(STDERR_FILE))?;
    let mut child = Command::new(run.claude_path)
        .args(&run.args)
        .current_dir(run.work_dir)
        .env("HARNESS_ENGINE", "1")
        .env("HARNESS_API_KEY", run.key)
        .envs(
            run.proxy
                .iter()
                .flat_map(|p| crate::process::PROXY_VARS.map(|k| (k, *p))),
        )
        .stdin(Stdio::null())
        .stdout(printed.try_clone()?)
        .stderr(said.try_clone()?)
        .process_group(0)
        .spawn()
        .with_context(|| format!("could not start {}", run.claude_path.display()))?;
    let deadline = Instant::now() + run.timeout;
    let ended = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None) => {
                kill_group(&mut child);
                break Err("timeout");
            }
            Err(_) => {
                kill_group(&mut child);
                break Err("wait_failed");
            }
        }
    };
    // What the engine wrote to stderr may quote what it read, so it reaches the log through the scanner.
    let mut kept = Vec::new();
    let _ = said.seek(SeekFrom::Start(0));
    let _ = said.take(STDERR_KEPT).read_to_end(&mut kept);
    let said = secrets::redact(&String::from_utf8_lossy(&kept));
    let _ = std::io::Write::write_all(&mut &*run.stderr, said.as_bytes());
    let status = match ended {
        Ok(status) => status,
        Err(why) => return Ok(EngineResult::failed(why)),
    };
    let mut stdout = String::new();
    let _ = printed.seek(SeekFrom::Start(0));
    let _ = printed.read_to_string(&mut stdout);
    let Some(mut result) = parse_output_keeping(&stdout, run.keep) else {
        return Ok(EngineResult::failed("no_result"));
    };
    result.exit_ok = status.success();
    Ok(result)
}

/// Stand-ins for `claude`, shared by every test that runs the engine.
#[cfg(test)]
pub(crate) mod fake {
    use std::path::{Path, PathBuf};

    pub fn script(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("claude");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// Records its arguments, cwd, environment, proxy variables and the session files it was given into `dir`,
    /// then prints `stdout` and exits with `exit`.
    pub fn fake_claude(dir: &Path, stdout: &str, exit: i32) -> PathBuf {
        std::fs::write(dir.join("canned"), stdout).unwrap();
        let d = dir.display();
        script(
            dir,
            &format!(
                "printf '%s\\n' \"$@\" > '{d}/args'\npwd > '{d}/cwd'\nprintf '%s|%s' \"$HARNESS_ENGINE\" \"$HARNESS_API_KEY\" > '{d}/env'\nprintf '%s|%s|%s' \"$HTTPS_PROXY\" \"$HTTP_PROXY\" \"$ALL_PROXY\" > '{d}/proxy'\ncp -p session-*.md '{d}/' 2>/dev/null\ncat '{d}/canned'\nexit {exit}"
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{fake_claude, script};
    use super::*;

    const OBJECT: &str = r#"{"type":"result","subtype":"success","is_error":false,"num_turns":4,"total_cost_usd":0.031,"duration_ms":41000,"result":"filed: orders-tests-need-db-feature"}"#;

    fn run_with(fake: &Path, work: &Path, timeout: Duration) -> EngineResult {
        run_through(None, fake, work, timeout)
    }

    fn run_through(
        proxy: Option<&str>,
        fake: &Path,
        work: &Path,
        timeout: Duration,
    ) -> EngineResult {
        let stderr = File::create(work.join("stderr.log")).unwrap();
        run(&EngineRun {
            claude_path: fake,
            proxy,
            model: "sonnet",
            max_turns: 30,
            server_url: "https://h.example",
            key: "hk_test",
            project: "acme-shop",
            work_dir: work,
            prompt: "PROMPT",
            timeout,
            stderr: &stderr,
        })
        .unwrap()
    }

    #[test]
    fn passes_the_recipe_and_keeps_the_key_out_of_the_arguments() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let out = run_with(
            &fake_claude(dir.path(), OBJECT, 0),
            work.path(),
            Duration::from_secs(10),
        );
        assert!(out.ok());
        assert_eq!(
            (out.num_turns, out.result.as_str()),
            (4, "filed: orders-tests-need-db-feature")
        );
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        assert_eq!(&lines[..2], ["-p", "PROMPT"]);
        for flag in [
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
        ] {
            assert!(lines.contains(&flag), "{flag}");
        }
        for (flag, value) in [
            ("--model", "sonnet"),
            ("--tools", "Read"),
            (
                "--allowedTools",
                "mcp__harness__memory_search,mcp__harness__memory_get,mcp__harness__memory_write",
            ),
            (
                "--mcp-config",
                r#"{"mcpServers":{"harness":{"type":"http","url":"https://h.example/mcp","headers":{"Authorization":"Bearer ${HARNESS_API_KEY}","X-Harness-Source":"engine","X-Harness-Project":"acme-shop"}}}}"#,
            ),
            ("--permission-prompts", "none"),
            ("--max-turns", "30"),
            ("--output-format", "json"),
        ] {
            let at = lines
                .iter()
                .position(|l| *l == flag)
                .unwrap_or_else(|| panic!("{flag} missing"));
            assert_eq!(lines[at + 1], value, "{flag}");
        }
        assert!(
            !args.contains("hk_test"),
            "the key travels in the environment only"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("env")).unwrap(),
            "1|hk_test"
        );
        let cwd = std::fs::read_to_string(dir.path().join("cwd")).unwrap();
        assert_eq!(
            Path::new(cwd.trim()).canonicalize().unwrap(),
            work.path().canonicalize().unwrap()
        );
    }

    const SKILL: &str = "---\nname: propose-harness-change\n---\n\nYou are the harness slow lane.";

    fn run_skill_with(fake: &Path, work: &Path, model: Option<&str>) -> EngineResult {
        let stderr = File::create(work.join("stderr.log")).unwrap();
        run_skill(&SkillRun {
            claude_path: fake,
            proxy: Some("http://proxy.example:8080"),
            skill_text: SKILL,
            model,
            work_dir: work,
            timeout: Duration::from_secs(10),
            stderr: &stderr,
        })
        .unwrap()
    }

    #[test]
    fn the_flags_file_is_a_list_of_strings() {
        let flags: Vec<String> = serde_json::from_str(SLOW_FLAGS).unwrap();
        assert_eq!(&flags[..3], ["--model", "opus", "--restricted"]);
    }

    #[test]
    fn run_skill_passes_the_flags_file_and_runs_above_the_repo() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        std::fs::create_dir(work.path().join("repo")).unwrap();
        let canned = json!({"type": "result", "subtype": "success", "is_error": false, "num_turns": 9,
            "result": "I read the secret tok-123.\n\n**title:** Add the db feature rule\nsummary: Added one rule.\nIt names the feature."});
        let fake = fake_claude(dir.path(), &canned.to_string(), 0);
        let out = run_skill_with(&fake, work.path(), None);
        assert!(out.ok());
        assert_eq!(
            out.result,
            "title: Add the db feature rule\nsummary: Added one rule. It names the feature."
        );

        let flags: Vec<String> = serde_json::from_str(SLOW_FLAGS).unwrap();
        let mut want = vec!["-p".to_string()];
        want.extend(flags);
        want.push("--".into());
        want.extend(SKILL.lines().map(String::from));
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert_eq!(args.lines().collect::<Vec<_>>(), want);
        for banned in ["Bash", "--mcp-config", "--dangerously-skip-permissions"] {
            assert!(!args.contains(banned), "{banned}");
        }
        let cwd = std::fs::read_to_string(dir.path().join("cwd")).unwrap();
        assert_eq!(
            Path::new(cwd.trim()).canonicalize().unwrap(),
            work.path().canonicalize().unwrap(),
            "the cwd is the work folder, never repo/"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("env")).unwrap(),
            "1|",
            "the slow lane gets no key"
        );
        let proxy = std::fs::read_to_string(dir.path().join("proxy")).unwrap();
        assert!(proxy.starts_with("http://proxy.example:8080|"), "{proxy}");

        run_skill_with(&fake, work.path(), Some("sonnet"));
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        assert_eq!(
            args.lines().take(4).collect::<Vec<_>>(),
            ["-p", "--model", "sonnet", "--restricted"]
        );
    }

    #[test]
    fn a_reply_line_that_quotes_a_secret_is_not_kept() {
        let reply = format!("filed: deploy-key\nfiled: hk_{}", "a".repeat(64));
        assert_eq!(
            protocol_lines(&reply),
            "filed: deploy-key\n[line removed: it looked like a harness API key]"
        );
    }

    #[test]
    fn a_slow_lane_reply_keeps_only_its_protocol_lines() {
        for (reply, kept) in [
            (
                "Nothing fits.\nno change: `already-covered`",
                "no change: already-covered",
            ),
            ("no change: it seemed fine", ""),
            ("I added the rule.", ""),
            ("filed: a-memory", ""),
        ] {
            assert_eq!(slow_protocol_lines(reply), kept, "{reply:?}");
        }
        let record = json!({"type": "result", "subtype": "success", "is_error": false, "result": "I added the rule."});
        let r = parse_output_keeping(&record.to_string(), slow_protocol_lines).unwrap();
        assert_eq!(r.failure(), Some("reply outside the protocol"));
    }

    #[test]
    fn the_child_gets_the_lanes_proxy_and_nothing_extra_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let fake = fake_claude(dir.path(), OBJECT, 0);
        let seen = || std::fs::read_to_string(dir.path().join("proxy")).unwrap();
        let proxy = "http://proxy.example:8080";
        run_through(Some(proxy), &fake, work.path(), Duration::from_secs(10));
        assert_eq!(seen(), format!("{proxy}|{proxy}|{proxy}"));
        // Without a proxy the child sees only what this test process itself has.
        run_with(&fake, work.path(), Duration::from_secs(10));
        let inherited = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
            .map(|k| std::env::var(k).unwrap_or_default())
            .join("|");
        assert_eq!(seen(), inherited);
        assert!(!seen().contains("proxy.example"));
    }

    #[test]
    fn a_blocked_request_keeps_its_http_status_in_the_log_line() {
        let canned = r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":403,"num_turns":1,"total_cost_usd":0,"duration_ms":900,"result":"API Error: Request blocked (HTTP 403)"}"#;
        let r = parse_output(canned).unwrap();
        assert_eq!((r.api_error_status, r.ok()), (Some(403), false));
        let line = serde_json::to_string(&r).unwrap();
        assert!(line.contains(r#""api_error_status":403"#), "{line}");
        assert_eq!(serde_json::from_str::<EngineResult>(&line).unwrap(), r);
        let fine = parse_output(OBJECT).unwrap();
        assert_eq!(fine.api_error_status, None);
        assert!(
            !serde_json::to_string(&fine)
                .unwrap()
                .contains("api_error_status")
        );
    }

    #[test]
    fn a_run_that_is_not_logged_in_is_recorded_as_http_401() {
        for reply in [
            "Not logged in · Please run /login",
            "Invalid API key · Please run /login",
        ] {
            let canned = json!({"type": "result", "subtype": "success", "is_error": true,
                "num_turns": 1, "total_cost_usd": 0, "duration_ms": 40, "result": reply});
            let r = parse_output(&canned.to_string()).unwrap();
            assert_eq!((r.api_error_status, r.result.as_str()), (Some(401), ""));
        }
        let unrelated = json!({"type": "result", "subtype": "success", "is_error": false,
            "num_turns": 3, "result": "The session says to run /login.\nnothing to file"});
        assert_eq!(
            parse_output(&unrelated.to_string())
                .unwrap()
                .api_error_status,
            None
        );
    }

    #[test]
    fn the_run_is_bound_to_its_project() {
        let config = mcp_config("https://h.example", "acme-shop");
        let headers =
            &serde_json::from_str::<Value>(&config).unwrap()["mcpServers"]["harness"]["headers"];
        assert_eq!(headers["X-Harness-Project"], "acme-shop");
        assert_eq!(headers["X-Harness-Source"], "engine");
    }

    #[test]
    fn parses_object_and_array_output() {
        let array =
            format!(r#"[{{"type":"system","subtype":"init"}},{{"type":"assistant"}},{OBJECT}]"#);
        for text in [OBJECT.to_string(), array] {
            let r = parse_output(&text).unwrap();
            assert_eq!(
                (r.subtype.as_str(), r.is_error, r.total_cost_usd),
                ("success", false, 0.031)
            );
        }
        assert!(parse_output("").is_none());
        assert!(parse_output(r#"[{"type":"system"}]"#).is_none());
        assert!(parse_output(r#"{"type":"system"}"#).is_none());
    }

    #[test]
    fn hitting_the_turn_limit_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let canned = r#"[{"type":"result","subtype":"error_max_turns","is_error":true,"num_turns":31,"total_cost_usd":0.2,"duration_ms":90000}]"#;
        let out = run_with(
            &fake_claude(dir.path(), canned, 1),
            work.path(),
            Duration::from_secs(10),
        );
        assert!(!out.ok());
        assert_eq!(out.subtype, "error_max_turns");
    }

    #[test]
    fn a_good_reply_from_a_run_that_exited_non_zero_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let out = run_with(
            &fake_claude(dir.path(), OBJECT, 3),
            work.path(),
            Duration::from_secs(10),
        );
        assert_eq!((out.ok(), out.exit_ok, out.is_error), (false, false, false));
    }

    #[test]
    fn a_reply_outside_the_protocol_is_a_failure() {
        for (reply, ok) in [
            ("filed: a-b", true),
            ("- filed: parcelwren-chunk-37", true),
            ("- `superseded: old -> new`", true),
            ("* `nothing to file`", true),
            ("I filed: nothing", false),
            ("Two lessons.\nfiled: a\nsuperseded: old -> new", true),
            ("nothing to file", true),
            ("memory unavailable", false),
            ("filed: a\nmemory unavailable", false),
            ("I could not find the memory tools, sorry.", false),
            ("", false),
        ] {
            let record =
                json!({"type": "result", "subtype": "success", "is_error": false, "result": reply});
            let r = parse_output(&record.to_string()).unwrap();
            assert_eq!(r.ok(), ok, "{reply:?}");
        }
    }

    #[test]
    fn only_the_protocol_lines_of_the_reply_are_kept() {
        let reply = format!(
            "The user said the deploy token is tok-123.\n- `filed: orders-tests-need-db-feature`\nsuperseded: old-port -> fixture-port\nSorry, memory unavailable for the rest: tok-123\nfiled: {}",
            "x".repeat(400)
        );
        assert_eq!(
            protocol_lines(&reply),
            format!(
                "filed: orders-tests-need-db-feature\nsuperseded: old-port -> fixture-port\nmemory unavailable\nfiled: {}",
                "x".repeat(193)
            )
        );
        assert_eq!(protocol_lines("I filed: nothing"), "");
        let record =
            json!({"type": "result", "subtype": "success", "is_error": false, "result": reply});
        let kept = parse_output(&record.to_string()).unwrap();
        assert!(!kept.result.contains("tok-123"));
        assert_eq!(kept.failure(), Some("memory unavailable"));
    }

    #[test]
    fn a_failed_run_says_why_in_names_and_statuses_only() {
        let events = json!([
            {"type": "system", "subtype": "init", "mcp_servers": [{"name": "harness", "status": "failed"}]},
            {"type": "assistant", "message": {"content": [
                {"type": "text", "text": "the fixture port is 5433"},
                {"type": "tool_use", "id": "t1", "name": "mcp__harness__memory_search", "input": {"query": "fixture port 5433"}},
                {"type": "tool_use", "id": "t2", "name": "Read", "input": {"file_path": "session-1.md"}}]}},
            {"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "t1", "is_error": true, "content": "connection refused while searching 5433"},
                {"type": "tool_result", "tool_use_id": "t2", "content": "[you] the fixture port is 5433"}]}},
            {"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t3", "name": "mcp__harness__memory_search", "input": {}}]}},
            {"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": "t3", "is_error": true, "content": "connection refused"},
                {"type": "tool_result", "tool_use_id": "t9", "is_error": true, "content": "orphan"}]}},
            {"type": "result", "subtype": "success", "is_error": false, "num_turns": 6, "total_cost_usd": 0.05,
             "duration_ms": 7000, "result": "memory unavailable",
             "permission_denials": [{"tool_name": "mcp__harness__memory_archive", "tool_use_id": "t4", "tool_input": {"name": "fixture-port-5433"}}, "Bash"]}
        ]);
        let r = parse_output(&events.to_string()).unwrap();
        assert_eq!(
            r,
            EngineResult {
                exit_ok: true,
                is_error: false,
                subtype: "success".into(),
                api_error_status: None,
                num_turns: 6,
                total_cost_usd: 0.05,
                duration_ms: 7000,
                result: "memory unavailable".into(),
                permission_denials: vec!["mcp__harness__memory_archive".into(), "Bash".into()],
                mcp_servers: vec!["harness: failed".into()],
                tool_errors: vec!["mcp__harness__memory_search".into(), "?".into()],
            }
        );
        assert!(
            !serde_json::to_string(&r).unwrap().contains("5433"),
            "no tool input, tool output or model text is kept"
        );
    }

    #[test]
    fn a_denied_memory_tool_fails_the_run_but_another_denied_tool_does_not() {
        for (tool, failure) in [
            ("mcp__harness__memory_write", Some("memory tool denied")),
            ("Bash", None),
        ] {
            let record = json!({"type": "result", "subtype": "success", "is_error": false,
                "result": "nothing to file", "permission_denials": [{"tool_name": tool}]});
            let mut r = parse_output(&record.to_string()).unwrap();
            assert_eq!(r.failure(), failure, "{tool}");
            r.exit_ok = false;
            assert_eq!(r.failure(), Some("exit_nonzero"));
        }
    }

    #[test]
    fn a_timeout_also_ends_what_claude_started() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild");
        let fake = script(
            dir.path(),
            &format!(
                "[ -f warm ] || {{ touch warm; exit 0; }}\nsleep 30 &\necho $! > '{}'\nwait",
                pid_file.display()
            ),
        );
        // macOS can take seconds to start a script it has not seen before. The first run absorbs
        // that, so the second is certain to reach its `sleep` before the timeout.
        run_with(&fake, work.path(), Duration::from_secs(60));
        let out = run_with(&fake, work.path(), Duration::from_secs(2));
        assert_eq!(out.subtype, "timeout");
        let pid = std::fs::read_to_string(&pid_file).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let alive = || {
            Command::new("/bin/kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        while alive() {
            assert!(Instant::now() < deadline, "the grandchild outlived the run");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn garbage_output_and_a_hung_run_are_failures_not_errors() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let out = run_with(
            &fake_claude(dir.path(), "Segmentation fault", 0),
            work.path(),
            Duration::from_secs(10),
        );
        assert_eq!((out.ok(), out.subtype.as_str()), (false, "no_result"));

        let slow = script(dir.path(), "exec sleep 30");
        let started = Instant::now();
        let out = run_with(&slow, work.path(), Duration::from_millis(300));
        assert_eq!((out.ok(), out.subtype.as_str()), (false, "timeout"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn what_the_engine_writes_to_stderr_reaches_the_log_without_a_secret() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let key = format!("hk_{}", "a".repeat(64));
        let noisy = script(
            dir.path(),
            &format!(
                "echo 'warning: slow start' >&2\necho 'could not parse {key}' >&2\nls > listing"
            ),
        );
        let out = run_with(&noisy, work.path(), Duration::from_secs(10));
        assert_eq!(
            out.subtype, "no_result",
            "the log is written on a bad end too"
        );
        assert_eq!(
            std::fs::read_to_string(work.path().join("stderr.log")).unwrap(),
            "warning: slow start\n[line removed: it looked like a harness API key]\n"
        );
        let listing = std::fs::read_to_string(work.path().join("listing")).unwrap();
        assert!(
            !listing.contains("engine-"),
            "the engine cannot see the files its output goes to: {listing}"
        );
    }

    #[test]
    fn an_engine_stopped_for_time_still_has_its_stderr_logged() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let stuck = script(dir.path(), "echo 'still waiting' >&2\nexec sleep 30");
        // Long enough for a script this machine has not run before to reach its first line.
        let out = run_with(&stuck, work.path(), Duration::from_secs(3));
        assert_eq!(out.subtype, "timeout");
        assert_eq!(
            std::fs::read_to_string(work.path().join("stderr.log")).unwrap(),
            "still waiting\n"
        );
    }

    #[test]
    fn an_engine_that_floods_stderr_adds_a_bounded_amount_to_the_log() {
        let dir = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let flood = script(dir.path(), "head -c 300000 /dev/zero | tr '\\0' 'x' >&2");
        run_with(&flood, work.path(), Duration::from_secs(10));
        let logged = std::fs::metadata(work.path().join("stderr.log"))
            .unwrap()
            .len();
        assert_eq!(logged, STDERR_KEPT);
    }

    #[test]
    fn a_claude_that_cannot_be_started_is_an_error_naming_the_path() {
        let work = tempfile::tempdir().unwrap();
        let stderr = File::create(work.path().join("stderr.log")).unwrap();
        let err = run(&EngineRun {
            claude_path: Path::new("/nonexistent/claude"),
            proxy: None,
            model: "sonnet",
            max_turns: 30,
            server_url: "https://h.example",
            key: "hk_test",
            project: "acme-shop",
            work_dir: work.path(),
            prompt: "PROMPT",
            timeout: Duration::from_secs(1),
            stderr: &stderr,
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "could not start /nonexistent/claude");
    }
}

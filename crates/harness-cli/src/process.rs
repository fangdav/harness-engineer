use anyhow::{Context, bail};
use std::{
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// How commands and tests run external programs: `(cmd, args)` in, stdout out.
pub type Runner<'a> = dyn FnMut(&str, &[String]) -> anyhow::Result<String> + 'a;

/// Runs `cmd`, returning its stdout. A non-zero exit or a run past `timeout` is an error.
pub fn run(cmd: &str, args: &[String], timeout: Duration) -> anyhow::Result<String> {
    let shown = format!("{cmd} {}", args.join(" "));
    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not run `{cmd}` (is it on PATH?)"))?;
    let deadline = Instant::now() + timeout;
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{shown} timed out after {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "{shown} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), script.into()]
    }

    #[test]
    fn returns_stdout_on_success() {
        let out = run("sh", &sh("echo hello"), Duration::from_secs(5)).unwrap();
        assert_eq!(out, "hello\n");
    }

    #[test]
    fn a_failing_command_reports_its_stderr() {
        let err = run("sh", &sh("echo boom >&2; exit 3"), Duration::from_secs(5)).unwrap_err();
        assert_eq!(err.to_string(), "sh -c echo boom >&2; exit 3 failed: boom");
    }

    #[test]
    fn a_hung_command_times_out() {
        let started = Instant::now();
        let err = run("sh", &sh("sleep 5"), Duration::from_millis(200)).unwrap_err();
        assert_eq!(err.to_string(), "sh -c sleep 5 timed out after 200ms");
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}

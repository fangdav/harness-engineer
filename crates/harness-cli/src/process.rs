use anyhow::{Context, bail};
use std::{
    io::Read,
    process::{Command, Stdio},
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// How commands and tests run external programs: `(cmd, args)` in, stdout out.
pub type Runner<'a> = dyn FnMut(&str, &[String]) -> anyhow::Result<String> + 'a;

/// Reads a child's pipe to its end on another thread. A pipe nobody reads fills up at about
/// 64 KB, and the child then waits forever to write the rest.
fn drain(pipe: Option<impl Read + Send + 'static>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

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
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            // The readers are not joined: something the child started may still hold the pipes.
            bail!("{shown} timed out after {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );
    if !status.success() {
        bail!(
            "{shown} failed: {}",
            String::from_utf8_lossy(&stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), script.into()]
    }

    #[test]
    fn a_command_printing_more_than_a_pipe_buffer_returns_it_all() {
        let out = run(
            "sh",
            &sh("head -c 300000 /dev/zero | tr '\\0' 'a'"),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(out.len(), 300_000);
        let err = run(
            "sh",
            &sh("head -c 300000 /dev/zero | tr '\\0' 'e' >&2; exit 1"),
            Duration::from_secs(10),
        )
        .unwrap_err();
        assert!(err.to_string().len() > 300_000, "stderr is drained too");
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

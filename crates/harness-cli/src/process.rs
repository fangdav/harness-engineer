use anyhow::{Context, bail};
use std::{
    ffi::OsStr,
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

/// For the nightly run's `git clone`, `git push` and `gh` calls, which cross the network.
pub const NETWORK_TIMEOUT: Duration = Duration::from_secs(120);

/// Runs `cmd`, returning its stdout. A non-zero exit or a run past `timeout` is an error.
pub fn run(cmd: &str, args: &[String], timeout: Duration) -> anyhow::Result<String> {
    run_with(None, None, cmd, args, timeout)
}

/// The variables a proxy URL is passed in. `git`, `gh` and `claude` each read at least one.
pub const PROXY_VARS: [&str; 3] = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"];

/// `run`, with `path` as the PATH that `cmd` is looked up on and that it and its own children
/// see, and `proxy` as the proxy they go through. None keeps this process's own.
pub fn run_with(
    path: Option<&OsStr>,
    proxy: Option<&str>,
    cmd: &str,
    args: &[String],
    timeout: Duration,
) -> anyhow::Result<String> {
    let shown = format!("{cmd} {}", args.join(" "));
    let mut command = Command::new(cmd);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    command.envs(proxy.iter().flat_map(|p| PROXY_VARS.map(|k| (k, *p))));
    let mut child = command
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
    fn a_given_path_is_where_the_command_and_its_children_are_found() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("acme-tool");
        std::fs::write(&tool, "#!/bin/sh\necho from the tool\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = format!("/usr/bin:/bin:{}", dir.path().display());
        // A long timeout: macOS can take seconds to let a script run for the first time when
        // many other tests are starting processes.
        let on = |cmd: &str, args: &[String]| {
            run_with(
                Some(OsStr::new(&path)),
                None,
                cmd,
                args,
                Duration::from_secs(60),
            )
        };
        assert_eq!(on("acme-tool", &[]).unwrap(), "from the tool\n");
        assert_eq!(on("sh", &sh("acme-tool")).unwrap(), "from the tool\n");
        let err = run("acme-tool", &[], Duration::from_secs(5)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "could not run `acme-tool` (is it on PATH?)"
        );
        let err = on("acme-other-tool", &[]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "could not run `acme-other-tool` (is it on PATH?)"
        );
    }

    #[test]
    fn a_given_proxy_reaches_the_command_as_all_three_variables() {
        let show = sh("printf '%s|%s|%s' \"$HTTPS_PROXY\" \"$HTTP_PROXY\" \"$ALL_PROXY\"");
        let out = run_with(
            None,
            Some("http://proxy.example:8080"),
            "sh",
            &show,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(
            out,
            "http://proxy.example:8080|http://proxy.example:8080|http://proxy.example:8080"
        );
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

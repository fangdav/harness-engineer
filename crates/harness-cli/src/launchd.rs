use crate::{daemon::state, process::Runner, settings::Home};
use std::{os::unix::fs::MetadataExt, path::Path, time::Duration};

pub const LABEL: &str = "com.harness-engineer.daemon";
const LOG: &str = "daemon.log";
const BOOTSTRAP_TRIES: u32 = 3;
const BOOTSTRAP_WAIT: Duration = Duration::from_secs(1);

/// The LaunchAgent that keeps `harness daemon` running. launchd gives it no shell profile, so the
/// daemon reads the key and the claude path from files, never from the environment.
pub fn plist(harness_bin: &Path, log: &Path) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{bin}</string><string>daemon</string></array>
  <key>KeepAlive</key><true/>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Background</string>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#,
        bin = harness_bin.display(),
        log = log.display()
    )
}

/// The plist is written as text, so a path that would need XML escaping is refused.
pub fn check_paths(home: &Home, harness_bin: &Path) -> anyhow::Result<()> {
    for p in [harness_bin, &home.root] {
        anyhow::ensure!(
            !p.display().to_string().contains(['<', '&']),
            "{} cannot go in a LaunchAgent plist (it contains < or &)",
            p.display()
        );
    }
    Ok(())
}

/// The launchd name of the user's GUI domain. The home folder's owner is the user.
pub fn domain(home: &Home) -> std::io::Result<String> {
    Ok(format!("gui/{}", std::fs::metadata(&home.root)?.uid()))
}

/// Writes the plist and (re)loads it. Safe to run again: the old job is removed first.
pub fn install(home: &Home, harness_bin: &Path, run: &mut Runner<'_>) -> anyhow::Result<()> {
    check_paths(home, harness_bin)?;
    let domain = domain(home)?;
    // Created here, private, so launchd does not create it with default permissions.
    state::log_file(home, LOG)?;
    let path = home.launch_agent();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, plist(harness_bin, &home.logs_dir().join(LOG)))?;
    // "No such process" on a first install is expected.
    let _ = run(
        "launchctl",
        &["bootout".into(), format!("{domain}/{LABEL}")],
    );
    let bootstrap = ["bootstrap".into(), domain, path.display().to_string()];
    let mut tries = 1;
    // launchd can still be tearing the old job down when bootout returns, and refuses the new one
    // until it has finished.
    while let Err(e) = run("launchctl", &bootstrap) {
        if tries == BOOTSTRAP_TRIES {
            return Err(e);
        }
        tries += 1;
        std::thread::sleep(BOOTSTRAP_WAIT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    #[test]
    fn the_plist_runs_the_daemon_and_keeps_it_alive() {
        let text = plist(
            Path::new("/opt/bin/harness"),
            Path::new("/Users/sam/.harness/logs/daemon.log"),
        );
        let flat: String = text.split_whitespace().collect();
        for part in [
            "<key>Label</key><string>com.harness-engineer.daemon</string>",
            "<key>ProgramArguments</key><array><string>/opt/bin/harness</string><string>daemon</string></array>",
            "<key>KeepAlive</key><true/>",
            "<key>StandardOutPath</key><string>/Users/sam/.harness/logs/daemon.log</string>",
            "<key>StandardErrorPath</key><string>/Users/sam/.harness/logs/daemon.log</string>",
        ] {
            assert!(flat.contains(part), "{part}");
        }
        for tag in ["plist", "dict", "array"] {
            assert_eq!(
                text.matches(&format!("<{tag}")).count(),
                text.matches(&format!("</{tag}>")).count(),
                "{tag}"
            );
        }
        assert_eq!(
            text.matches("<key>").count(),
            text.matches("</key>").count()
        );
        assert_eq!(
            text.matches("<string>").count(),
            text.matches("</string>").count()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_plist_passes_the_systems_own_lint() {
        let (dir, _home) = temp_home();
        let file = dir.path().join("daemon.plist");
        std::fs::write(
            &file,
            plist(Path::new("/opt/bin/harness"), Path::new("/tmp/daemon.log")),
        )
        .unwrap();
        let out = std::process::Command::new("/usr/bin/plutil")
            .arg("-lint")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stdout)
        );
    }

    #[test]
    fn install_boots_out_then_bootstraps() {
        let (_dir, home) = temp_home();
        let uid = std::fs::metadata(&home.root).unwrap().uid();
        let mut calls: Vec<String> = Vec::new();
        let mut run = |cmd: &str, args: &[String]| {
            calls.push(format!("{cmd} {}", args.join(" ")));
            Ok(String::new())
        };
        for _ in 0..2 {
            install(&home, Path::new("/opt/bin/harness"), &mut run).unwrap();
        }
        let plist_path = home.launch_agent();
        let once = [
            format!("launchctl bootout gui/{uid}/com.harness-engineer.daemon"),
            format!("launchctl bootstrap gui/{uid} {}", plist_path.display()),
        ];
        assert_eq!(calls, [once.clone(), once].concat());
        assert_eq!(
            std::fs::read_to_string(&plist_path).unwrap(),
            plist(
                Path::new("/opt/bin/harness"),
                &home.logs_dir().join("daemon.log")
            )
        );
        assert!(plist_path.ends_with("Library/LaunchAgents/com.harness-engineer.daemon.plist"));
        let log = std::fs::metadata(home.logs_dir().join("daemon.log")).unwrap();
        assert_eq!(log.permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_failed_bootout_is_ignored_but_a_failed_bootstrap_is_an_error() {
        let (_dir, home) = temp_home();
        let mut bootstraps = 0;
        let mut fail_after_bootout = |_: &str, args: &[String]| {
            if args[0] == "bootstrap" {
                bootstraps += 1;
                if bootstraps == 2 {
                    return Ok(String::new());
                }
            }
            anyhow::bail!("launchctl {} failed: 5: Input/output error", args[0])
        };
        install(
            &home,
            Path::new("/opt/bin/harness"),
            &mut fail_after_bootout,
        )
        .unwrap();
        assert_eq!(
            bootstraps, 2,
            "the old job was still going away; tried again"
        );

        let mut always_fail = |_: &str, args: &[String]| -> anyhow::Result<String> {
            anyhow::bail!("launchctl {} failed: no", args[0])
        };
        let err = install(&home, Path::new("/opt/bin/harness"), &mut always_fail).unwrap_err();
        assert_eq!(err.to_string(), "launchctl bootstrap failed: no");
    }

    #[test]
    fn a_path_that_would_break_the_plist_is_refused_before_anything_is_written() {
        let (_dir, home) = temp_home();
        let mut run = |_: &str, _: &[String]| -> anyhow::Result<String> {
            panic!("nothing may run");
        };
        let err = install(&home, Path::new("/opt/a&b/harness"), &mut run).unwrap_err();
        assert_eq!(
            err.to_string(),
            "/opt/a&b/harness cannot go in a LaunchAgent plist (it contains < or &)"
        );
        assert!(!home.launch_agent().exists());
    }
}

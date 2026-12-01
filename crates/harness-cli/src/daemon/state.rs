use crate::settings::Home;
use std::fs::{File, TryLockError};

pub fn is_paused(home: &Home) -> bool {
    home.state_dir().join("paused").exists()
}

/// Holds the daemon lock until dropped. None means another daemon has it.
pub fn lock(home: &Home) -> std::io::Result<Option<File>> {
    std::fs::create_dir_all(home.state_dir())?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(home.state_dir().join("daemon.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn temp_home() -> (tempfile::TempDir, Home) {
        let dir = tempfile::tempdir().unwrap();
        let home = Home {
            root: dir.path().to_path_buf(),
        };
        (dir, home)
    }

    #[test]
    fn paused_follows_the_marker_file() {
        let (_dir, home) = temp_home();
        assert!(!is_paused(&home));
        std::fs::create_dir_all(home.state_dir()).unwrap();
        std::fs::write(home.state_dir().join("paused"), "").unwrap();
        assert!(is_paused(&home));
        std::fs::remove_file(home.state_dir().join("paused")).unwrap();
        assert!(!is_paused(&home));
    }

    #[test]
    fn a_second_lock_is_refused_until_the_first_is_dropped() {
        let (_dir, home) = temp_home();
        let first = lock(&home).unwrap();
        assert!(first.is_some());
        assert!(lock(&home).unwrap().is_none());
        drop(first);
        // A process another test is spawning at this instant holds a copy of the lock's
        // descriptor until its exec closes it, so the release can lag by a few milliseconds.
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&home).unwrap().is_none() {
            assert!(
                Instant::now() < deadline,
                "the lock was never released after the drop"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

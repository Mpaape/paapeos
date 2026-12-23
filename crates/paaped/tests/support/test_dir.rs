//! The directory of a test for what a process it starts keeps: the state of
//! a server, the profile of a browser. The television's browser test
//! includes this file too.

use std::io::ErrorKind;
use std::path::Path;
use std::time::{Duration, Instant};

/// Set it to keep the directory of a test that failed, and hear where it is.
const KEEP: &str = "PAAPEOS_KEEP_TEST_FILES";

/// A directory removed when dropped. Whoever writes in it is stopped, and
/// waited for, before that.
#[derive(Debug)]
pub struct TestDir(Option<tempfile::TempDir>);

impl TestDir {
    /// A new, empty directory whose name begins with `prefix`.
    pub fn new(prefix: &str) -> TestDir {
        TestDir(Some(
            tempfile::TempDir::with_prefix(prefix).expect("a temporary directory"),
        ))
    }

    /// Its path.
    pub fn path(&self) -> &Path {
        self.0.as_ref().expect("there until it is dropped").path()
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let Some(directory) = self.0.take() else {
            return;
        };
        // Removed by hand: `TempDir` tries once and says nothing.
        let path = directory.keep();
        if std::thread::panicking() && std::env::var_os(KEEP).is_some() {
            eprintln!("the test's files are kept in {}", path.display());
            return;
        }
        // On Windows a file still in use cannot be removed for a moment.
        let started = Instant::now();
        loop {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => return,
                Err(error) if error.kind() == ErrorKind::NotFound => return,
                Err(error) if started.elapsed() >= Duration::from_secs(2) => {
                    eprintln!("could not remove {}: {error}", path.display());
                    return;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

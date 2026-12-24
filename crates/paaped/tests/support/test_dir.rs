//! The directory of a test for what a process it starts keeps: the state of
//! a server, the profile of a browser. The television's browser test
//! includes this file too.

use std::io::{ErrorKind, Write as _};
use std::net::TcpStream;
use std::path::Path;
use std::process::Child;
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
            let removed = std::fs::remove_dir_all(&path);
            // A process that a killed one had started may still write, and
            // make the directory again: it has to stay away.
            std::thread::sleep(Duration::from_millis(200));
            if !path.exists() {
                return;
            }
            if started.elapsed() >= Duration::from_secs(2) {
                let why = match removed {
                    Err(error) if error.kind() != ErrorKind::NotFound => error.to_string(),
                    _ => "it was made again".to_string(),
                };
                // Not `eprintln!`: a test that passes would keep it to itself.
                let _ = writeln!(
                    std::io::stderr(),
                    "could not remove {}: {why}",
                    path.display()
                );
                return;
            }
        }
    }
}

/// Ends a browser and waits for it. Asked over its debugging `socket` it
/// ends the processes it started too, which write in its profile; killing it
/// leaves them behind for a moment.
pub fn close_browser(process: &mut Child, socket: Option<&TcpStream>) {
    const CLOSE: &[u8] = br#"{"id":0,"method":"Browser.close"}"#;
    if let Some(mut socket) = socket {
        // One text frame, masked with zeros as the tests' other frames are.
        let length = u8::try_from(CLOSE.len()).expect("a short message");
        let mut frame = vec![0x81, 0x80 | length, 0, 0, 0, 0];
        frame.extend_from_slice(CLOSE);
        if socket.write_all(&frame).is_ok() {
            let asked = Instant::now();
            while asked.elapsed() < Duration::from_secs(10) {
                if matches!(process.try_wait(), Ok(Some(_))) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    let _ = process.kill();
    let _ = process.wait();
}

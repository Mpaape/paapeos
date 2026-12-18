//! A command line runs whatever stack the program's first thread has
//! (issue 61): Windows gives it one mebibyte, and built unoptimised, parsing
//! the command line alone needs more.

use std::thread;

/// What Windows gives a program's first thread.
const WINDOWS_FIRST_THREAD: usize = 1024 * 1024;

#[test]
fn a_command_line_runs_from_a_thread_with_the_stack_windows_gives_the_first() {
    let out = thread::Builder::new()
        .name("first".to_string())
        .stack_size(WINDOWS_FIRST_THREAD)
        .spawn(|| {
            let mut out = Vec::new();
            let code = paapeos_cli::commands::start(["paapeos", "completions", "bash"], &mut out);
            assert_eq!(code, std::process::ExitCode::SUCCESS);
            out
        })
        .unwrap()
        .join()
        .unwrap();
    let script = String::from_utf8(out).unwrap();
    assert!(script.contains("paapeos"), "{script}");
}

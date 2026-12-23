//! A program that ends by itself leaves a note, and the next start offers it
//! (ADR 60). The program is this test, started again.

use paapeos_client::reports::{watch, App, Shelf, Trail, Why};
use paapeos_core::failure::Client;
use std::path::PathBuf;
use std::process::Command;

/// Tells the test that it is the program that ends, and where to write.
const DIRECTORY: &str = "PAAPEOS_TEST_ENDED";
const SECRET: &str = "swordfish at https://media.example.org/A-Great-Film";

#[test]
fn the_program_that_ends() {
    let Some(directory) = std::env::var_os(DIRECTORY) else {
        return;
    };
    let trail = Trail::default();
    let app = App::new(Client::Desktop, "0.14.0", "windows");
    watch(&Shelf::new(PathBuf::from(directory)), &app, &trail);
    trail.visit("connecting");
    trail.visit("shell");
    panic!("{SECRET}");
}

#[test]
fn the_program_that_goes_on() {
    let Some(directory) = std::env::var_os(DIRECTORY) else {
        return;
    };
    let app = App::new(Client::Desktop, "0.14.0", "windows");
    let shelf = Shelf::new(PathBuf::from(directory));
    watch(&shelf, &app, &Trail::default());
    let task = std::thread::spawn(|| panic!("only this task"));
    assert!(task.join().is_err());
}

#[test]
fn a_task_that_panics_is_not_taken_for_the_end_of_the_program() {
    let directory = std::env::temp_dir().join(format!("paapeos-goes-on-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let program = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_program_that_goes_on", "--nocapture"])
        .env(DIRECTORY, &directory)
        .output()
        .unwrap();
    assert!(program.status.success(), "{program:?}");
    let said = String::from_utf8_lossy(&program.stderr);
    assert!(said.contains("only this task"), "{said}");
    assert!(Shelf::new(directory.clone()).waiting().is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_program_that_panics_leaves_a_report_that_dismissing_removes() {
    let directory = std::env::temp_dir().join(format!("paapeos-ended-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let shelf = Shelf::new(directory.clone());
    assert!(shelf.waiting().is_empty());

    let program = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_program_that_ends", "--nocapture"])
        .env(DIRECTORY, &directory)
        .env("PAAPEOS_TOKEN", "hunter2")
        .output()
        .unwrap();
    assert!(!program.status.success());
    let said = String::from_utf8_lossy(&program.stderr);
    assert!(
        said.contains("panicked at") && said.contains(SECRET),
        "{said}"
    );

    let kept = std::fs::read_to_string(directory.join("ended.json")).unwrap();
    for private in ["swordfish", "example.org", "Great", "hunter2"] {
        assert!(!kept.contains(private), "{kept}");
    }
    let waiting = shelf.waiting();
    let [(Why::Ended, report)] = &waiting[..] else {
        panic!("{waiting:?}")
    };
    assert_eq!(report.key(), "D-APP-000@shell");
    assert_eq!(report.steps, ["connecting", "shell"]);
    assert_eq!((&*report.version, &*report.system), ("0.14.0", "windows"));
    assert!(report.ended.as_ref().unwrap().starts_with("ended.rs:"));

    shelf.discard(Why::Ended);
    assert!(shelf.waiting().is_empty());
    std::fs::remove_dir_all(directory).unwrap();
}

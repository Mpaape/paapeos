//! Both halves in a directory of the test's. The programs the helper runs
//! are played by the test, which keeps what it was asked to run.

use super::*;
use crate::state::TempDir;
use std::cell::RefCell;

/// What `apt-get -s dist-upgrade` prints for two security updates, one of
/// them of another architecture, an ordinary update and a new package.
const SIMULATED: &str = "\
Reading package lists...
Inst libssl3 [3.0.11-1~deb12u2] (3.0.15-1~deb12u1 Debian-Security:12/stable-security [amd64])
Inst base-files [12.4+deb12u5] (12.4+deb12u8 Debian:12.8/stable [amd64])
Inst zlib1g:i386 [1:1.2.13-1] (1:1.2.13-2 Debian-Security:12/stable-security [i386])
Inst linux-image-6.1.0-28-amd64 (6.1.119-1 Debian-Security:12/stable-security [amd64])
Conf libssl3 (3.0.15-1~deb12u1 Debian-Security:12/stable-security [amd64])
";

struct Machine {
    dir: TempDir,
    ran: RefCell<Vec<String>>,
}

impl Machine {
    fn new() -> Machine {
        Machine {
            dir: TempDir::new("maintenance"),
            ran: RefCell::default(),
        }
    }

    fn paths(&self) -> AgentPaths {
        AgentPaths::new(&self.dir.0)
    }

    fn result(&self) -> PathBuf {
        self.dir.0.join(RESULT)
    }

    fn follow(&self, run: &str) -> (MaintenanceState, Option<String>) {
        let report = follow(&self.paths(), &self.result(), run);
        assert_eq!(report.run, run);
        assert!(report.validate().is_ok());
        (report.state, report.detail)
    }

    /// The helper, on a system whose programs answer as `answer` says.
    fn help(
        &self,
        manager: PackageManager,
        answer: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Vec<String>, String> {
        self.ran.borrow_mut().clear();
        Helper {
            request: self.paths().updates_request(),
            result: self.result(),
            manager,
            run: &|program, args| {
                let line = format!("{program} {}", args.join(" "));
                self.ran.borrow_mut().push(line.clone());
                answer(&line)
            },
        }
        .apply()
    }
}

fn debian(line: &str) -> Result<String, String> {
    Ok(match line {
        line if line.contains(" -s ") => SIMULATED.into(),
        line if line.contains("showauto") => "libssl3\n".into(),
        _ => String::new(),
    })
}

#[test]
fn only_security_updates_are_installed_each_at_the_version_simulated() {
    let machine = Machine::new();
    assert_eq!(machine.follow("one").0, MaintenanceState::Waiting);
    // Whatever a task writes into the request, nothing reads it.
    std::fs::write(machine.paths().updates_request(), "--allow-downgrades evil").unwrap();
    let done = machine.help(PackageManager::Apt, debian).unwrap();
    let exact = ["libssl3=3.0.15-1~deb12u1", "zlib1g:i386=1:1.2.13-2"];
    assert_eq!(done, exact);
    assert_eq!(
        *machine.ran.borrow(),
        [
            "apt-get -o DPkg::Lock::Timeout=600 update".to_string(),
            "apt-get -s dist-upgrade".into(),
            "apt-mark showauto libssl3 zlib1g:i386".into(),
            format!(
                "apt-get -y --no-remove --only-upgrade -o DPkg::Lock::Timeout=600 \
                 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold \
                 -o Dpkg::Use-Pty=0 install {}",
                exact.join(" ")
            ),
            "apt-mark auto libssl3".into(),
        ]
    );
    assert!(!machine.paths().updates_request().exists());
    assert_eq!(machine.follow("one"), (MaintenanceState::Done, None));
}

#[test]
fn nothing_is_installed_when_nothing_waits() {
    let machine = Machine::new();
    machine.follow("one");
    let done = machine.help(PackageManager::Apt, |_| Ok(String::new()));
    assert_eq!(done, Ok(Vec::new()));
    assert_eq!(
        machine.ran.borrow().len(),
        2,
        "the lists and the simulation"
    );
    assert_eq!(machine.follow("one").0, MaintenanceState::Done);
}

#[test]
fn a_failure_is_told_and_what_was_automatic_stays_so() {
    let machine = Machine::new();
    machine.follow("one");
    let why = format!("apt-get: exit status: 100: E: broken\n{}", "x".repeat(500));
    let done = machine.help(PackageManager::Apt, |line| {
        if line.contains(" install ") {
            return Err(why.clone());
        }
        debian(line)
    });
    assert_eq!(done, Err(why.clone()));
    assert_eq!(
        machine.ran.borrow().last().unwrap(),
        "apt-mark auto libssl3"
    );
    let (state, detail) = machine.follow("one");
    assert_eq!(state, MaintenanceState::Failed);
    assert!(detail
        .unwrap()
        .starts_with("apt-get: exit status: 100: E: broken x"));
    // The next run is another one: the end of the last is not its end.
    assert_eq!(machine.follow("two").0, MaintenanceState::Waiting);
    assert!(machine.paths().updates_request().exists());
}

#[test]
fn a_system_of_apk_gets_all_its_updates() {
    let machine = Machine::new();
    machine.follow("one");
    machine
        .help(PackageManager::Apk, |_| Ok(String::new()))
        .unwrap();
    assert_eq!(*machine.ran.borrow(), ["apk update", "apk upgrade"]);
}

#[test]
fn a_run_is_asked_for_once_even_by_an_agent_that_starts_again() {
    let machine = Machine::new();
    machine.follow("one");
    std::fs::remove_file(machine.paths().updates_request()).unwrap();
    // Taken and not over: nothing is asked again.
    assert_eq!(machine.follow("one").0, MaintenanceState::Waiting);
    assert!(!machine.paths().updates_request().exists());
}

#[test]
fn a_request_nothing_takes_is_a_failure() {
    let machine = Machine::new();
    machine.follow("one");
    let request = machine.paths().updates_request();
    let long_ago = std::time::SystemTime::now() - 2 * TAKEN;
    std::fs::File::options()
        .write(true)
        .open(&request)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();
    let (state, detail) = machine.follow("one");
    assert_eq!(state, MaintenanceState::Failed);
    assert!(detail.unwrap().contains("nothing took the request"));
    assert!(!request.exists());
}

#[test]
fn a_request_that_cannot_be_taken_installs_nothing() {
    let machine = Machine::new();
    std::fs::create_dir_all(machine.paths().updates_request().join("held")).unwrap();
    let error = machine.help(PackageManager::Apt, debian).unwrap_err();
    assert!(error.contains("cannot take the request"), "{error}");
    assert!(machine.ran.borrow().is_empty());
}

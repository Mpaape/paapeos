//! The trust commands against a temporary store: a Linux root in a
//! temporary directory and a fake runner for the system's programs.

use super::store::*;
use std::cell::RefCell;
use std::path::PathBuf;

const PEM: &str = "-----BEGIN CERTIFICATE-----\nAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8gISIjJCUmJygpKissLS4v\n-----END CERTIFICATE-----\n";

struct Fake {
    calls: RefCell<Vec<String>>,
    fails: Option<&'static str>,
    answers: String,
}

impl Fake {
    fn new(fails: Option<&'static str>) -> Fake {
        Fake {
            calls: RefCell::new(Vec::new()),
            fails,
            answers: String::new(),
        }
    }
}

impl Runner for Fake {
    fn run(&self, program: &str, args: &[String]) -> Result<String, String> {
        self.calls
            .borrow_mut()
            .push(format!("{program} {}", args.join(" ")));
        if self.fails == Some(program) {
            return Err(format!("{program} failed"));
        }
        Ok(self.answers.clone())
    }
}

fn root(files: &tempfile::TempDir, name: &str, dir: &str) -> PathBuf {
    let root = files
        .path()
        .join(format!("paapeos-trust-{name}-{}", std::process::id()));
    std::fs::create_dir_all(root.join(dir)).unwrap();
    root
}

fn authority() -> Authority {
    Authority::of(PEM).unwrap()
}

#[test]
fn the_authority_is_named_by_its_fingerprint_and_thumbprint() {
    let a = authority();
    assert_eq!(a.fingerprint.len(), 95);
    assert_eq!(a.thumbprint.len(), 40);
    assert!(a.file_name().starts_with("paapeos-house-"));
    assert!(Authority::of("nothing").is_none());
}

#[test]
fn linux_install_status_and_remove_in_a_temporary_root() {
    let files = tempfile::TempDir::with_prefix("paapeos-trust-").unwrap();
    let root = root(&files, "debian", "usr/local/share/ca-certificates");
    let store = Linux::find(&root).unwrap();
    assert!(store.name().contains("Debian"));
    let runner = Fake::new(None);
    assert!(!store.holds(&authority(), &runner).unwrap());
    let plan = store.install(&authority());
    // The dry run shows exactly this, and nothing is written.
    let shown: Vec<String> = plan.steps.iter().map(ToString::to_string).collect();
    assert!(shown[0].starts_with("write "));
    assert_eq!(shown[1], "run update-ca-certificates ");
    assert!(!store.holds(&authority(), &runner).unwrap());
    execute(&plan, &runner).unwrap();
    assert!(store.holds(&authority(), &runner).unwrap());
    assert_eq!(*runner.calls.borrow(), ["update-ca-certificates "]);
    execute(&store.remove(&authority()), &runner).unwrap();
    assert!(!store.holds(&authority(), &runner).unwrap());
}

#[test]
fn a_failed_refresh_undoes_the_file_it_wrote_or_removed() {
    let files = tempfile::TempDir::with_prefix("paapeos-trust-").unwrap();
    let root = root(&files, "fedora", "etc/pki/ca-trust/source/anchors");
    let store = Linux::find(&root).unwrap();
    assert!(store.name().contains("Fedora"));
    let failing = Fake::new(Some("update-ca-trust"));
    let error = execute(&store.install(&authority()), &failing).unwrap_err();
    assert!(error.contains("update-ca-trust"), "{error}");
    assert!(!store.holds(&authority(), &failing).unwrap(), "undone");
    // Installed, then a remove whose refresh fails puts the file back.
    execute(&store.install(&authority()), &Fake::new(None)).unwrap();
    assert!(execute(&store.remove(&authority()), &failing).is_err());
    assert!(store.holds(&authority(), &failing).unwrap(), "put back");
}

#[test]
fn a_system_without_a_known_store_says_so() {
    let files = tempfile::TempDir::with_prefix("paapeos-trust-").unwrap();
    let root = root(&files, "none", "etc");
    assert!(Linux::find(&root).is_none());
}

#[test]
fn macos_and_windows_use_their_own_programs_and_the_thumbprint() {
    let files = tempfile::TempDir::with_prefix("paapeos-trust-").unwrap();
    let scratch = files.path().to_path_buf();
    let a = authority();
    let mac = Mac {
        scratch: scratch.clone(),
    };
    let install: Vec<String> = mac
        .install(&a)
        .steps
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(install[1].starts_with(
        "run security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain"
    ));
    assert_eq!(
        mac.remove(&a).steps[0].to_string(),
        format!(
            "run security delete-certificate -Z {} /Library/Keychains/System.keychain",
            a.thumbprint
        )
    );
    let mut runner = Fake::new(None);
    runner.answers = format!("SHA-1 hash: {}\n", a.thumbprint.to_lowercase());
    assert!(mac.holds(&a, &runner).unwrap());
    let windows = Windows { scratch };
    let install: Vec<String> = windows
        .install(&a)
        .steps
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(install[1].starts_with("run certutil -addstore -f Root "));
    assert_eq!(
        windows.remove(&a).steps[0].to_string(),
        format!("run certutil -delstore Root {}", a.thumbprint)
    );
    assert!(windows.holds(&a, &Fake::new(None)).unwrap());
    assert!(!windows.holds(&a, &Fake::new(Some("certutil"))).unwrap());
}

#[test]
fn remove_takes_out_what_was_recorded_and_only_that() {
    let files = tempfile::TempDir::with_prefix("paapeos-trust-").unwrap();
    let root = root(&files, "records", "usr/local/share/ca-certificates");
    let records = Records::at(root.join("trusted.json"));
    let store = Linux::find(&root).unwrap();
    let runner = Fake::new(None);
    let ours = authority();
    execute(&store.install(&ours), &runner).unwrap();
    records.add(&ours).unwrap();
    records.add(&ours).unwrap();
    assert_eq!(records.load().unwrap().len(), 1, "recorded once");
    // One the owner put there by hand, with another fingerprint.
    let theirs = Authority::of(&PEM.replace("AAEC", "AAED")).unwrap();
    assert_ne!(theirs.fingerprint, ours.fingerprint);
    execute(&store.install(&theirs), &runner).unwrap();
    for pem in records.load().unwrap() {
        let each = Authority::of(&pem).unwrap();
        execute(&store.remove(&each), &runner).unwrap();
        records.forget(&each).unwrap();
    }
    assert!(!store.holds(&ours, &runner).unwrap());
    assert!(
        store.holds(&theirs, &runner).unwrap(),
        "never ours to remove"
    );
    assert!(records.load().unwrap().is_empty());
}

#[test]
fn the_file_a_system_program_reads_is_new_in_a_private_directory() {
    let scratch = private_scratch().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&scratch).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    // These two are not of a `TempDir`: the code under test makes them.
    let another = private_scratch().unwrap();
    assert_ne!(scratch, another);
    std::fs::remove_dir_all(another).unwrap();
    let mac = Mac {
        scratch: scratch.clone(),
    };
    let plan = mac.install(&authority());
    let Step::Write { path, fresh, .. } = &plan.steps[0] else {
        panic!("a write first");
    };
    assert!(fresh);
    // A file someone put there first is refused, not overwritten.
    std::fs::write(path, "planted").unwrap();
    assert!(execute(&plan, &Fake::new(None)).is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "planted");
    std::fs::remove_dir_all(scratch).unwrap();
}

#[tokio::test]
async fn a_session_over_plain_http_confirms_nothing() {
    use paapeos_client::ClientConfig;
    // Nothing answers at this address: an answer over http would prove
    // nothing, so it is not even asked.
    let house = super::House {
        plain: ClientConfig::new("http://192.0.2.1:9").unwrap(),
        token: Some("paapeos_kept".into()),
        config: None,
    };
    assert_eq!(super::session_fingerprint(&house).await.unwrap(), None);
}

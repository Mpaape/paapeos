//! The helper against a release server on this machine, with releases
//! signed by a made-up Sigstore whose trust the test passes in. Installing
//! is copying the program to its place, as the plan's step does; the real
//! `install` has its own tests in `paapeos-service`.

use super::*;
use crate::state::TempDir;
use axum::extract::Path as Url;
use axum::http::StatusCode;
use flate2::write::GzEncoder;
use paapeos_provenance::testing::{sign, Signing};
use paapeos_provenance::Tag;
use sha2::{Digest as _, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const REPOSITORY: &str = "owner/name";
const TARGET: &str = "x86_64-unknown-linux-musl";

/// A release's files, by name.
type Files = BTreeMap<String, Vec<u8>>;

/// The archive of `version`, whose program holds `program`.
fn archive(version: &str, program: &str) -> Vec<u8> {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, text) in [("LICENSE", "a licence"), ("paapeos-agent", program)] {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(0o755);
        let path = format!("paapeos-agent-{version}-{TARGET}/{name}");
        tar.append_data(&mut header, path, text.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// A release of `version` signed as it must be, and the trust it takes.
fn release(version: &str) -> (Files, Trust) {
    let name = format!("paapeos-agent-{version}-{TARGET}.tar.gz");
    let archive = archive(version, &format!("agent {version}"));
    let sum: String = Sha256::digest(&archive)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let sums = format!("{sum}  {name}\n").into_bytes();
    let (bundle, trust) = sign(&sums, &Signing::release(REPOSITORY, version));
    let files = Files::from([
        ("SHA256SUMS".into(), sums),
        ("SHA256SUMS.sigstore.json".into(), bundle),
        (name, archive),
    ]);
    (files, trust)
}

/// Serves `files` as the release `version`; answers its source.
async fn serve(version: &str, files: Files) -> String {
    let (tag, files) = (format!("v{version}"), Arc::new(files));
    let app = axum::Router::new().route(
        "/{tag}/{file}",
        axum::routing::get(move |Url((asked, file)): Url<(String, String)>| {
            let found = files.get(&file).filter(|_| asked == tag).cloned();
            async move { found.ok_or(StatusCode::NOT_FOUND) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{address}")
}

/// A machine that runs the agent 1.2.3.
struct Machine {
    dir: TempDir,
    /// What each `install` was run with: the text of the program.
    installs: Mutex<Vec<String>>,
    /// How long a download may take.
    download: Duration,
}

impl Machine {
    fn new(name: &str) -> Machine {
        let dir = TempDir::new(name);
        for sub in ["agent", "bin", "state"] {
            std::fs::create_dir_all(dir.0.join(sub)).unwrap();
        }
        std::fs::write(dir.0.join("bin/paapeos-agent"), "agent 1.2.3").unwrap();
        Machine {
            dir,
            installs: Mutex::new(Vec::new()),
            download: Duration::from_secs(30),
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.0.join(path)
    }

    fn ask(&self, version: &str) {
        ask(&AgentPaths::new(self.at("agent")), version).unwrap();
    }

    fn installs(&self) -> Vec<String> {
        self.installs.lock().unwrap().clone()
    }

    /// Puts `program` in place. When its text is `heard`, that agent's
    /// first heartbeat is answered.
    fn install(&self, program: &Path, heard: &str) -> Installed {
        let text = std::fs::read_to_string(program).unwrap();
        self.installs.lock().unwrap().push(text.clone());
        std::fs::copy(program, self.at("bin/paapeos-agent")).unwrap();
        if text == heard {
            let status = format!(r#"{{"last_heartbeat_unix": {}}}"#, now_unix() + 10);
            std::fs::write(self.at("agent/status.json"), status).unwrap();
        }
        Installed::Done
    }

    async fn upgrade(
        &self,
        within: UpgradeMode,
        (source, trust): (&str, &Trust),
        install: &dyn Fn(&Path) -> Installed,
    ) -> Result<String, UpgradeError> {
        Helper {
            request: self.at("agent/upgrade.request"),
            status: self.at("agent/status.json"),
            state: self.at("state"),
            program: self.at("bin/paapeos-agent"),
            installed: "1.2.3".into(),
            within,
            source: source.into(),
            repository: REPOSITORY.into(),
            trust: trust.clone(),
            target: TARGET.into(),
            download: self.download,
            patience: Duration::from_millis(700),
            install,
        }
        .run()
        .await
    }

    /// Runs the helper, which must refuse saying `what`, having run nothing
    /// and left the agent as it was.
    async fn refuses(&self, within: UpgradeMode, from: (&str, &Trust), what: &str) {
        let error = self
            .upgrade(within, from, &|program| self.install(program, ""))
            .await
            .unwrap_err();
        assert!(matches!(error, UpgradeError::Refused(_)), "{error:?}");
        assert!(error.to_string().contains(what), "{what:?} in {error}");
        assert_eq!(self.installs(), [""; 0], "nothing ran");
        self.runs("agent 1.2.3");
    }

    /// The program in place, and nothing left over from the upgrade.
    fn runs(&self, program: &str) {
        let text = std::fs::read_to_string(self.at("bin/paapeos-agent")).unwrap();
        assert_eq!(text, program);
        assert!(!self.at("agent/upgrade.request").exists(), "it was taken");
        assert!(!self.at("state/work").exists());
    }
}

#[tokio::test]
async fn a_signed_release_within_the_limit_is_installed() {
    let machine = Machine::new("upgrade");
    let (files, trust) = release("1.2.4");
    let source = serve("1.2.4", files).await;
    machine.ask("1.2.4");
    let done = machine
        .upgrade(UpgradeMode::Patch, (&source, &trust), &|program| {
            machine.install(program, "agent 1.2.4")
        })
        .await;
    assert_eq!(done, Ok("1.2.4".to_string()));
    assert_eq!(machine.installs(), ["agent 1.2.4"]);
    machine.runs("agent 1.2.4");
}

#[tokio::test]
async fn what_the_project_did_not_sign_is_refused() {
    let machine = Machine::new("upgrade-tampered");
    let (files, trust) = release("1.2.4");
    let archive = format!("paapeos-agent-1.2.4-{TARGET}.tar.gz");
    let changed = |name: &str, with: &dyn Fn(&mut Vec<u8>)| {
        let mut files = files.clone();
        with(files.get_mut(name).unwrap());
        files
    };
    // Another sum, as for a changed archive.
    let sums = changed("SHA256SUMS", &|sums| sums[0] ^= 1);
    // Another archive than the one the signed sums list.
    let other = changed(&archive, &|bytes| *bytes = self::archive("1.2.4", "evil"));
    let bundle = changed("SHA256SUMS.sigstore.json", &|bundle| {
        *bundle = b"{}".to_vec();
    });
    for (files, what) in [
        (sums, "not the one that was signed"),
        (other, "does not match its checksum"),
        (bundle, "not a Sigstore bundle"),
    ] {
        machine.ask("1.2.4");
        let source = serve("1.2.4", files).await;
        let from = (source.as_str(), &trust);
        machine.refuses(UpgradeMode::Any, from, what).await;
    }
    let source = serve("1.2.4", files).await;
    // Signed, but not by the Sigstore this build trusts.
    machine.ask("1.2.4");
    let shipped = Trust::public_good();
    let from = (source.as_str(), &shipped);
    machine.refuses(UpgradeMode::Any, from, "Fulcio").await;
    // The signed files of one release offered as another.
    let (files, trust) = release("1.2.4");
    let source = serve("1.2.5", files).await;
    machine.ask("1.2.5");
    let from = (source.as_str(), &trust);
    machine.refuses(UpgradeMode::Any, from, "signed by").await;
    // Sums signed for one program released alone, offered as the release of
    // everything at the same version.
    let (mut files, _) = release("1.2.4");
    let alone = Tag::parse("android-v1.2.4").unwrap();
    let (bundle, trust) = sign(&files["SHA256SUMS"], &Signing::tag(REPOSITORY, &alone));
    files.insert("SHA256SUMS.sigstore.json".into(), bundle);
    let source = serve("1.2.4", files).await;
    machine.ask("1.2.4");
    let from = (source.as_str(), &trust);
    machine.refuses(UpgradeMode::Any, from, "signed by").await;
}

#[tokio::test]
async fn an_older_version_or_one_beyond_the_limit_is_refused_before_any_download() {
    let machine = Machine::new("upgrade-limit");
    // Nothing listens there: a download would say it could not be read.
    let trust = Trust::public_good();
    let from = ("http://127.0.0.1:1", &trust);
    for (within, version, what) in [
        (UpgradeMode::Any, "1.2.2", "not a release newer"),
        (UpgradeMode::Any, "1.2.3", "not a release newer"),
        (UpgradeMode::Any, "2.0.0-rc.1", "not a release newer"),
        (UpgradeMode::Patch, "1.3.0", "further"),
        (UpgradeMode::Minor, "2.0.0", "further"),
        (UpgradeMode::Off, "1.2.4", "further"),
        (UpgradeMode::Patch, "1.2.4", "could not be read"),
    ] {
        machine.ask(version);
        machine.refuses(within, from, what).await;
    }
}

/// The agent takes work again after a while: an upgrade that came later
/// would cut it.
#[tokio::test]
async fn a_download_that_takes_too_long_is_given_up() {
    let mut machine = Machine::new("upgrade-slow");
    machine.download = Duration::from_millis(300);
    // It takes the connection and never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let source = format!("http://{}", silent.local_addr().unwrap());
    let trust = Trust::public_good();
    machine.ask("1.2.4");
    let from = (source.as_str(), &trust);
    machine
        .refuses(UpgradeMode::Any, from, "was not downloaded in")
        .await;
}

#[tokio::test]
async fn a_request_that_is_not_a_version_is_refused_and_not_repeated() {
    let machine = Machine::new("upgrade-request");
    let trust = Trust::public_good();
    let from = ("http://127.0.0.1:1", &trust);
    let long = "1".repeat(200);
    for (text, what) in [
        ("1.2.4/../../evil", "not a version"),
        ("1.2.4\n--within any", "not a version"),
        ("", "not a version"),
        (long.as_str(), "longer than"),
    ] {
        std::fs::write(machine.at("agent/upgrade.request"), text).unwrap();
        machine.refuses(UpgradeMode::Any, from, what).await;
    }
    std::fs::create_dir(machine.at("agent/upgrade.request")).unwrap();
    let error = machine
        .upgrade(UpgradeMode::Any, from, &|_| Installed::Done)
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::Refused(_)), "{error:?}");
    machine.runs("agent 1.2.3");
}

/// A link could show root's files in a message, or have them deleted.
#[cfg(unix)]
#[tokio::test]
async fn a_request_that_is_a_link_is_not_followed() {
    let machine = Machine::new("upgrade-link");
    let trust = Trust::public_good();
    let from = ("http://127.0.0.1:1", &trust);
    let secret = machine.at("secret");
    std::fs::write(&secret, "1.2.4").unwrap();
    std::os::unix::fs::symlink(&secret, machine.at("agent/upgrade.request")).unwrap();
    machine.refuses(UpgradeMode::Any, from, "a link").await;
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), "1.2.4");
    // Nor is the status, when the new agent is waited for.
    let (files, trust) = release("1.2.4");
    let source = serve("1.2.4", files).await;
    let status = format!(r#"{{"last_heartbeat_unix": {}}}"#, now_unix() + 60);
    std::fs::write(&secret, status).unwrap();
    std::os::unix::fs::symlink(&secret, machine.at("agent/status.json")).unwrap();
    machine.ask("1.2.4");
    let error = machine
        .upgrade(UpgradeMode::Patch, (&source, &trust), &|program| {
            machine.install(program, "")
        })
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::PutBack(_)), "{error:?}");
}

#[tokio::test]
async fn an_agent_that_does_not_reach_its_server_is_put_back() {
    let machine = Machine::new("upgrade-back");
    let (files, trust) = release("1.2.4");
    let source = serve("1.2.4", files).await;
    // The old agent's last heartbeat does not count for the new one.
    let old = format!(r#"{{"last_heartbeat_unix": {}}}"#, now_unix());
    std::fs::write(machine.at("agent/status.json"), old).unwrap();
    machine.ask("1.2.4");
    let error = machine
        .upgrade(UpgradeMode::Patch, (&source, &trust), &|program| {
            machine.install(program, "")
        })
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::PutBack(_)), "{error:?}");
    assert!(error.to_string().contains("did not reach its server"));
    assert_eq!(machine.installs(), ["agent 1.2.4", "agent 1.2.3"]);
    machine.runs("agent 1.2.3");
}

#[tokio::test]
async fn a_failed_install_is_put_back_and_a_refused_one_changed_nothing() {
    let machine = Machine::new("upgrade-failed");
    let (files, trust) = release("1.2.4");
    let source = serve("1.2.4", files).await;
    let from = (source.as_str(), &trust);
    // The new program's install says how it ended; the old one's works.
    let ending = |end: Installed| {
        let machine = &machine;
        move |program: &Path| {
            machine.install(program, "");
            let new = std::fs::read_to_string(program).unwrap() == "agent 1.2.4";
            if new {
                end.clone()
            } else {
                Installed::Done
            }
        }
    };
    machine.ask("1.2.4");
    let failed = ending(Installed::Failed("a step failed".into()));
    let error = machine
        .upgrade(UpgradeMode::Patch, from, &failed)
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::PutBack(_)), "{error:?}");
    assert!(error.to_string().contains("a step failed"), "{error}");
    assert_eq!(machine.installs(), ["agent 1.2.4", "agent 1.2.3"]);
    machine.runs("agent 1.2.3");

    machine.ask("1.2.4");
    let refusing = |_: &Path| Installed::Refused("a directory is not safe".into());
    let error = machine
        .upgrade(UpgradeMode::Patch, from, &refusing)
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::Refused(_)), "{error:?}");
    machine.runs("agent 1.2.3");

    // The old one cannot be put back either: it is kept, and said where.
    machine.ask("1.2.4");
    let broken = |_: &Path| Installed::Failed("no space left".into());
    let error = machine
        .upgrade(UpgradeMode::Patch, from, &broken)
        .await
        .unwrap_err();
    assert!(matches!(error, UpgradeError::Broken(_)), "{error:?}");
    let kept = machine.at("state").join("work").join("before");
    assert!(error.to_string().contains(&*kept.to_string_lossy()));
    assert_eq!(std::fs::read_to_string(kept).unwrap(), "agent 1.2.3");
}

#[test]
fn an_agent_asks_once_and_only_within_its_owners_limit() {
    let dir = TempDir::new("upgrade-asks");
    let paths = AgentPaths::new(&dir.0);
    assert!(worth_asking(UpgradeMode::Any, &paths, "999.0.0"));
    assert!(!worth_asking(UpgradeMode::Off, &paths, "999.0.0"));
    assert!(!worth_asking(UpgradeMode::Minor, &paths, "999.0.0"));
    assert!(!worth_asking(UpgradeMode::Any, &paths, RUNNING));
    ask(&paths, "999.0.0").unwrap();
    assert_eq!(
        std::fs::read_to_string(paths.upgrade_request()).unwrap(),
        "999.0.0"
    );
    assert!(!worth_asking(UpgradeMode::Any, &paths, "999.0.0"));
    assert!(worth_asking(UpgradeMode::Any, &paths, "999.0.1"));
}

//! The executor in a temporary root, as an ordinary user: files,
//! directories, the binary, the undo.

use super::*;
use crate::plan::{Owner, Plan, Step};
use std::path::{Path, PathBuf};

struct Root(PathBuf);

impl Root {
    fn new(name: &str) -> Root {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "paapeos-service-test-{}-{name}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Root(path)
    }
    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TEST: Options = Options { set_owners: false };

fn run(plan: &Plan) -> Result<String, (Failure, String)> {
    let mut out = Vec::new();
    let result = execute(plan, &[], TEST, &mut out);
    let out = String::from_utf8(out).unwrap();
    result
        .map(|()| out.clone())
        .map_err(|failure| (failure, out))
}

fn failing() -> Step {
    Step::Command {
        argv: vec![std::env::current_exe()
            .unwrap()
            .with_file_name("no-such-program")
            .to_string_lossy()
            .into_owned()],
        undo: None,
        may_fail: false,
    }
}

fn source(root: &Root, text: &str) -> PathBuf {
    let path = root.at("download/program");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

fn install_plan(root: &Root, from: &Path) -> Plan {
    Plan {
        steps: vec![
            Step::Directory {
                path: root.at("var/lib/demo"),
                mode: 0o700,
                owner: Owner::Account("demo".into()),
            },
            Step::Binary {
                from: from.to_path_buf(),
                to: root.at("usr/local/bin/demo"),
            },
            Step::File {
                path: root.at("etc/systemd/system/demo.service"),
                contents: "[Service]\n".into(),
                mode: 0o644,
                owner: Owner::Root,
            },
        ],
        ..Plan::default()
    }
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn access_list_commands_need_no_separate_undo() {
    for argv in [
        vec!["icacls".to_string(), "dir".into(), "/reset".into()],
        vec!["takeown".to_string(), "/F".into(), "dir".into()],
    ] {
        assert!(trivially_undone(&argv));
    }
}

#[test]
fn a_plan_makes_its_directories_and_files_with_their_modes() {
    let root = Root::new("install");
    let from = source(&root, "new program");
    let out = run(&install_plan(&root, &from)).unwrap();
    assert!(out.starts_with("[1/3] directory "), "{out}");
    assert_eq!(
        std::fs::read_to_string(root.at("usr/local/bin/demo")).unwrap(),
        "new program"
    );
    assert_eq!(
        std::fs::read_to_string(root.at("etc/systemd/system/demo.service")).unwrap(),
        "[Service]\n"
    );
    #[cfg(unix)]
    {
        assert_eq!(mode(&root.at("var/lib/demo")), 0o700);
        assert_eq!(mode(&root.at("usr/local/bin/demo")), 0o755);
        assert_eq!(mode(&root.at("etc/systemd/system/demo.service")), 0o644);
        assert_eq!(mode(&root.at("usr/local/bin")), 0o755);
    }
    // Nothing is left beside the files.
    let names: Vec<String> = std::fs::read_dir(root.at("usr/local/bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["demo"]);
    // Running it again (an upgrade) is fine.
    run(&install_plan(&root, &from)).unwrap();
}

#[test]
fn a_failure_undoes_what_the_run_made() {
    let root = Root::new("undo");
    let from = source(&root, "new program");
    let mut plan = install_plan(&root, &from);
    plan.steps.push(failing());
    let (failure, _) = run(&plan).unwrap_err();
    assert_eq!(failure.undone.len(), 3, "{failure}");
    assert!(failure.left.is_empty(), "{failure}");
    for made in ["var/lib", "usr", "etc"] {
        assert!(!root.at(made).exists(), "{made} is left");
    }
    let said = failure.to_string();
    assert!(said.contains("failed: cannot run"), "{said}");
    assert!(said.contains("undone: "), "{said}");
}

#[test]
fn a_failed_upgrade_puts_the_old_files_back() {
    let root = Root::new("upgrade");
    run(&install_plan(&root, &source(&root, "old program"))).unwrap();
    std::fs::write(root.at("var/lib/demo/state.toml"), "joined").unwrap();
    let mut plan = install_plan(&root, &source(&root, "new program"));
    plan.steps.push(failing());
    let (failure, _) = run(&plan).unwrap_err();
    assert_eq!(
        std::fs::read_to_string(root.at("usr/local/bin/demo")).unwrap(),
        "old program",
        "{failure}"
    );
    // The data directory was there: it stays, with what it holds.
    assert_eq!(
        std::fs::read_to_string(root.at("var/lib/demo/state.toml")).unwrap(),
        "joined"
    );
    let names: Vec<String> = std::fs::read_dir(root.at("usr/local/bin"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["demo"], "no backup is left");
}

#[test]
fn a_removal_is_undone_and_otherwise_deleted_at_the_end() {
    let root = Root::new("remove");
    let file = root.at("etc/demo.conf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "mine").unwrap();
    let remove = Plan {
        steps: vec![Step::Remove { path: file.clone() }, failing()],
        ..Plan::default()
    };
    run(&remove).unwrap_err();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "mine");
    let remove = Plan {
        steps: vec![Step::Remove { path: file.clone() }],
        ..Plan::default()
    };
    run(&remove).unwrap();
    assert!(!file.exists());
    assert_eq!(std::fs::read_dir(root.at("etc")).unwrap().count(), 0);
}

#[test]
fn a_failure_after_a_purge_says_what_was_deleted() {
    let root = Root::new("purge");
    let data = root.at("var/lib/demo");
    std::fs::create_dir_all(data.join("work")).unwrap();
    let plan = Plan {
        steps: vec![Step::Purge { path: data.clone() }, failing()],
        ..Plan::default()
    };
    let (failure, _) = run(&plan).unwrap_err();
    assert!(!data.exists());
    assert_eq!(failure.left.len(), 1);
    assert!(failure.left[0].contains("was deleted"));
}

#[test]
fn a_command_that_may_fail_does_not_stop_the_plan() {
    let root = Root::new("may-fail");
    let Step::Command { argv, .. } = failing() else {
        unreachable!()
    };
    let plan = Plan {
        steps: vec![
            Step::Command {
                argv,
                undo: None,
                may_fail: true,
            },
            Step::Directory {
                path: root.at("made"),
                mode: 0o700,
                owner: Owner::Root,
            },
        ],
        ..Plan::default()
    };
    let out = run(&plan).unwrap();
    assert!(out.contains("did not succeed, which is fine here"), "{out}");
    assert!(root.at("made").is_dir());
}

#[cfg(unix)]
#[test]
fn links_are_never_followed() {
    let root = Root::new("links");
    let elsewhere = root.at("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("precious"), "keep").unwrap();
    // A directory that is a link is refused, not entered.
    std::os::unix::fs::symlink(&elsewhere, root.at("data")).unwrap();
    let plan = Plan {
        steps: vec![Step::Directory {
            path: root.at("data"),
            mode: 0o700,
            owner: Owner::Root,
        }],
        ..Plan::default()
    };
    let (failure, _) = run(&plan).unwrap_err();
    assert!(failure.error.contains("not a directory"), "{failure}");
    // A purge removes the link, not what it points to.
    let plan = Plan {
        steps: vec![Step::Purge {
            path: root.at("data"),
        }],
        ..Plan::default()
    };
    run(&plan).unwrap();
    assert!(!root.at("data").exists());
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("precious")).unwrap(),
        "keep"
    );
    // A link planted at a file's place is replaced, and its target untouched.
    std::os::unix::fs::symlink(elsewhere.join("precious"), root.at("unit")).unwrap();
    let plan = Plan {
        steps: vec![Step::File {
            path: root.at("unit"),
            contents: "ours".into(),
            mode: 0o644,
            owner: Owner::Root,
        }],
        ..Plan::default()
    };
    run(&plan).unwrap();
    assert!(!std::fs::symlink_metadata(root.at("unit"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(
        std::fs::read_to_string(elsewhere.join("precious")).unwrap(),
        "keep"
    );
}

#[cfg(unix)]
#[test]
fn setup_gets_its_secret_through_the_environment_only() {
    let root = Root::new("setup");
    let check = r#"test "$DEMO_TOKEN" = "s3""cret" && test "$#" = 1 && echo "Joined as $1""#;
    let step = |argv: Vec<&str>| Step::Setup {
        argv: argv.into_iter().map(String::from).collect(),
        account: Some("demo".into()),
        secret_env: "DEMO_TOKEN",
        cwd: root.0.clone(),
    };
    let plan = Plan {
        steps: vec![step(vec!["sh", "-c", check, "sh", "machine"])],
        ..Plan::default()
    };
    let secret = [Secret {
        env: "DEMO_TOKEN",
        value: "s3cret",
    }];
    let mut out = Vec::new();
    execute(&plan, &secret, TEST, &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("Joined as machine"), "{out}");
    assert!(!out.contains("s3cret"));
    // Its error is said, without a line that holds the secret.
    let plan = Plan {
        steps: vec![step(vec![
            "sh",
            "-c",
            r#"echo "error: refused $DEMO_TOKEN" >&2; echo "error: the token was refused" >&2; exit 1"#,
        ])],
        ..Plan::default()
    };
    let failure = execute(&plan, &secret, TEST, &mut Vec::new()).unwrap_err();
    assert_eq!(failure.error, "error: the token was refused");
    // Without the secret it does not run.
    let failure = execute(&plan, &[], TEST, &mut Vec::new()).unwrap_err();
    assert!(failure.error.contains("DEMO_TOKEN was not given"));
}

#[test]
fn what_a_failed_setup_said_is_its_errors_without_colours() {
    let stderr = "\u{1b}[2m2026\u{1b}[0m \u{1b}[33m WARN\u{1b}[0m plain http\nerror: cannot reach the server\n\u{1b}[31mERROR\u{1b}[0m cannot reach the server\n";
    assert_eq!(said_by(stderr, "s3cret"), "error: cannot reach the server");
    assert_eq!(said_by("refused\n", "s3cret"), "refused");
    assert_eq!(said_by("error: s3cret is bad\n", "s3cret"), "");
}

#[cfg(unix)]
#[test]
fn a_backup_whose_undo_failed_is_kept_and_said() {
    let root = Root::new("backup");
    let unit = root.at("demo.service");
    std::fs::write(&unit, "the only copy").unwrap();
    // Something else puts a directory, not empty, where the removed file
    // was: the file cannot be put back.
    let plan = Plan {
        steps: vec![
            Step::Remove { path: unit.clone() },
            Step::Command {
                argv: vec![
                    "mkdir".into(),
                    "-p".into(),
                    unit.join("in-the-way").to_string_lossy().into_owned(),
                ],
                undo: None,
                may_fail: false,
            },
            failing(),
        ],
        ..Plan::default()
    };
    let (failure, _) = run(&plan).unwrap_err();
    let kept: Vec<PathBuf> = std::fs::read_dir(&root.0)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| std::fs::read_to_string(path).is_ok_and(|text| text == "the only copy"))
        .collect();
    assert_eq!(kept.len(), 1, "{failure}");
    assert!(
        failure.to_string().contains(&kept[0].display().to_string()),
        "{failure}"
    );
}

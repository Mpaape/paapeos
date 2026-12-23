use super::*;
use crate::facts::{AccountTool, DirFacts, Facts};
use crate::layout::{
    ConfigFile, Description, Layout, Manager, Os, System, UpdateUnits, UpgradeUnits,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

const UNIT: &str = "ExecStart=/usr/local/bin/demo-agent run\nConfig=/etc/demo/config.toml\n";
const PLIST: &str = "<string>/usr/local/bin/demo-agent</string>\n";

fn agent() -> Description {
    Description {
        name: "demo-agent",
        summary: "demo agent",
        program: "demo-agent",
        systemd_unit: UNIT,
        openrc_script: UNIT,
        launchd_plist: PLIST,
        systemd_dynamic_user: false,
        upgrade: Some(UpgradeUnits {
            path: "PathExists=/var/lib/demo-agent/upgrade.request\n",
            service: "ExecStart=/usr/local/bin/demo-agent upgrade --within patch\n",
        }),
        updates: Some(UpdateUnits {
            path: "PathExists=/var/lib/demo-agent/updates.request\n",
            service: "ExecStart=/usr/local/bin/demo-agent apply-security-updates\n",
        }),
        config: None,
        marker: Some("state.toml"),
        stop_timeout: Duration::from_secs(60),
        windows_args: |layout| {
            vec![
                "--dir".into(),
                layout.data.to_string_lossy().into_owned(),
                "service".into(),
            ]
        },
        by_hand: |layout| format!("{} run", layout.binary.display()),
    }
}

fn server() -> Description {
    Description {
        name: "demo",
        program: "demod",
        systemd_unit: "ExecStart=/usr/local/bin/demod --config /etc/demo/config.toml\n",
        systemd_dynamic_user: true,
        upgrade: None,
        updates: None,
        config: Some(ConfigFile {
            dir: "demo",
            contents: |layout| format!("state = {:?}\n", layout.data.join("state.redb")),
        }),
        marker: None,
        windows_args: |layout| {
            vec![
                "--config".into(),
                layout
                    .config
                    .as_ref()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                "service".into(),
            ]
        },
        ..agent()
    }
}

fn system(os: Os, manager: Option<Manager>) -> System {
    System {
        os,
        manager,
        root: PathBuf::from("/"),
        program_files: PathBuf::from(r"C:\Program Files"),
        program_data: PathBuf::from(r"C:\ProgramData"),
    }
}

fn fresh(os: Os) -> Facts {
    Facts {
        admin: true,
        current_exe: PathBuf::from("/home/someone/Downloads/demo-agent"),
        installed_exe: match os {
            Os::Windows => PathBuf::from(r"C:\Program Files\paapeOS\demo-agent.exe"),
            _ => PathBuf::from("/usr/local/bin/demo-agent"),
        },
        account_exists: os == Os::Windows,
        account_tool: match os {
            Os::Linux => Some(AccountTool::Useradd),
            Os::MacOs => Some(AccountTool::Dscl),
            Os::Windows => None,
        },
        nologin: PathBuf::from("/usr/sbin/nologin"),
        taken_ids: vec![200, 201, 205],
        binary_exists: false,
        unit_exists: false,
        upgrade_exists: false,
        updates_exists: false,
        running: false,
        vendor_unit: None,
        data_exists: false,
        config_exists: false,
        marker_exists: false,
        ancestors: vec![DirFacts {
            path: PathBuf::from("/usr/local/bin"),
            uid: 0,
            gid: 0,
            mode: 0o755,
        }],
        invoking_uid: Some(1000),
    }
}

fn installed(os: Os) -> Facts {
    Facts {
        account_exists: true,
        binary_exists: true,
        unit_exists: true,
        running: true,
        data_exists: true,
        config_exists: true,
        marker_exists: true,
        ..fresh(os)
    }
}

fn join() -> Setup {
    Setup {
        args: vec![
            "join".into(),
            "--url".into(),
            "https://paapeos.example.org".into(),
        ],
        secret_env: "DEMO_TOKEN",
    }
}

fn plan_for(
    description: &Description,
    system: &System,
    facts: &Facts,
    setup: Option<&Setup>,
) -> Result<Plan, Refusal> {
    let layout = Layout::new(description, system, None);
    install(
        description,
        system,
        &layout,
        facts,
        setup,
        &Upgrades::Keep,
        None,
    )
}

fn upgrades_for(
    description: &Description,
    system: &System,
    facts: &Facts,
    upgrades: &Upgrades,
) -> Result<Plan, Refusal> {
    let layout = Layout::new(description, system, None);
    install(description, system, &layout, facts, None, upgrades, None)
}

fn within(limit: &str) -> Upgrades {
    Upgrades::On(vec!["--within".into(), limit.into()])
}

fn commands(plan: &Plan) -> Vec<String> {
    plan.steps
        .iter()
        .filter_map(|step| match step {
            Step::Command { argv, .. } => Some(argv.join(" ")),
            _ => None,
        })
        .collect()
}

fn position(plan: &Plan, wanted: impl Fn(&Step) -> bool) -> usize {
    plan.steps
        .iter()
        .position(wanted)
        .unwrap_or_else(|| panic!("no such step in\n{plan}"))
}

#[test]
fn systemd_installs_an_account_its_directory_the_binary_and_the_unit() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = plan_for(&description, &system, &fresh(Os::Linux), Some(&join())).unwrap();
    let commands = commands(&plan);
    assert_eq!(
        commands,
        [
            "useradd --system --user-group --home-dir /var/lib/demo-agent --no-create-home --shell /usr/sbin/nologin demo-agent",
            "systemctl daemon-reload",
            "systemctl enable demo-agent",
            "systemctl restart demo-agent",
        ]
    );
    assert!(plan.steps.contains(&Step::Directory {
        path: PathBuf::from("/var/lib/demo-agent"),
        mode: 0o700,
        owner: Owner::Account("demo-agent".into()),
    }));
    assert!(plan.steps.contains(&Step::Binary {
        from: PathBuf::from("/home/someone/Downloads/demo-agent"),
        to: PathBuf::from("/usr/local/bin/demo-agent"),
    }));
    let setup = position(&plan, |step| matches!(step, Step::Setup { .. }));
    let unit = position(&plan, |step| matches!(step, Step::File { .. }));
    let binary = position(&plan, |step| matches!(step, Step::Binary { .. }));
    assert!(
        binary < setup && setup < unit,
        "joins with the new binary, before the unit starts it"
    );
    let Step::Setup { argv, account, .. } = &plan.steps[setup] else {
        unreachable!()
    };
    assert_eq!(
        account.as_deref(),
        Some("demo-agent"),
        "joins as the account"
    );
    assert_eq!(argv[0], "/usr/local/bin/demo-agent");
    // A fresh install is undone whole; the reload comes after the files.
    assert!(plan.steps.contains(&Step::Command {
        argv: vec!["systemctl".into(), "restart".into(), "demo-agent".into()],
        undo: Some(vec!["systemctl".into(), "stop".into(), "demo-agent".into()]),
        may_fail: false,
    }));
    assert_eq!(
        plan.after_undo,
        [vec!["systemctl".to_string(), "daemon-reload".into()]]
    );
}

#[test]
fn opting_in_to_upgrades_writes_roots_units_and_watches_before_the_agent_starts() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = upgrades_for(&description, &system, &fresh(Os::Linux), &within("minor")).unwrap();
    for (path, contents) in [
        (
            "/etc/systemd/system/demo-agent-upgrade.path",
            "PathExists=/var/lib/demo-agent/upgrade.request\n",
        ),
        (
            "/etc/systemd/system/demo-agent-upgrade.service",
            "ExecStart=/usr/local/bin/demo-agent upgrade --within minor\n",
        ),
    ] {
        assert!(
            plan.steps.contains(&Step::File {
                path: PathBuf::from(path),
                contents: contents.into(),
                mode: 0o644,
                owner: Owner::Root,
            }),
            "{path} in\n{plan}"
        );
    }
    assert_eq!(
        commands(&plan)[1..],
        [
            "systemctl daemon-reload",
            "systemctl enable demo-agent-upgrade.path",
            "systemctl restart demo-agent-upgrade.path",
            "systemctl enable demo-agent",
            "systemctl restart demo-agent",
        ]
    );
    assert!(plan.steps.contains(&Step::Command {
        argv: argv(&["systemctl", "restart", "demo-agent-upgrade.path"]),
        undo: Some(argv(&["systemctl", "stop", "demo-agent-upgrade.path"])),
        may_fail: false,
    }));
    // The upgrade a helper runs never touches the one-shot it runs in, and
    // its undo leaves the watch as it was.
    let there = Facts {
        upgrade_exists: true,
        ..installed(Os::Linux)
    };
    let plan = upgrades_for(&description, &system, &there, &within("minor")).unwrap();
    assert!(!commands(&plan)
        .iter()
        .any(|c| c.contains("upgrade.service")));
    assert!(plan.steps.contains(&Step::Command {
        argv: argv(&["systemctl", "restart", "demo-agent-upgrade.path"]),
        undo: None,
        may_fail: false,
    }));
}

#[test]
fn upgrades_stay_as_they_were_until_they_are_turned_off() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let there = Facts {
        upgrade_exists: true,
        ..installed(Os::Linux)
    };
    let touches = |plan: &Plan| plan.to_string().contains("demo-agent-upgrade");
    let kept = upgrades_for(&description, &system, &there, &Upgrades::Keep).unwrap();
    assert!(!touches(&kept), "{kept}");
    // Not there: nothing to remove.
    let never = upgrades_for(&description, &system, &installed(Os::Linux), &Upgrades::Off).unwrap();
    assert!(!touches(&never), "{never}");
    let off = upgrades_for(&description, &system, &there, &Upgrades::Off).unwrap();
    let removes = |plan: &Plan| {
        let stopped = position(plan, |s| {
            matches!(s, Step::Command { argv, .. }
                if argv.join(" ") == "systemctl disable --now demo-agent-upgrade.path")
        });
        for unit in ["path", "service"] {
            let path = PathBuf::from(format!("/etc/systemd/system/demo-agent-upgrade.{unit}"));
            let removed = position(
                plan,
                |s| matches!(s, Step::Remove { path: gone } if *gone == path),
            );
            let reload = position(
                plan,
                |s| matches!(s, Step::Command { argv, .. } if argv[1] == "daemon-reload"),
            );
            assert!(stopped < removed && removed < reload, "{plan}");
        }
    };
    removes(&off);
    // Uninstalling removes them too, and --purge the helper's directory.
    let layout = Layout::new(&description, &system, None);
    let state = Step::Purge {
        path: PathBuf::from("/var/lib/demo-agent-upgrade"),
    };
    for purge in [false, true] {
        let plan = uninstall(&description, &system, &layout, &there, purge).unwrap();
        removes(&plan);
        assert_eq!(plan.steps.contains(&state), purge, "{plan}");
    }
}

#[test]
fn upgrades_are_refused_where_nothing_would_do_them() {
    let description = agent();
    for (os, manager, said) in [
        (Os::Linux, Manager::OpenRc, "OpenRC"),
        (Os::MacOs, Manager::Launchd, "launchd"),
        (Os::Windows, Manager::WindowsScm, "Windows service control"),
    ] {
        let system = system(os, Some(manager));
        let refusal =
            upgrades_for(&description, &system, &fresh(os), &within("patch")).unwrap_err();
        let message = refusal.to_string();
        assert!(message.contains("only with systemd"), "{message}");
        assert!(message.contains(said), "{message}");
        assert!(message.contains("nothing was changed"), "{message}");
        // Off and left out are what they already are.
        for upgrades in [Upgrades::Off, Upgrades::Keep] {
            assert!(upgrades_for(&description, &system, &fresh(os), &upgrades).is_ok());
        }
    }
    // A package's agent is upgraded by the package's repository.
    let facts = Facts {
        vendor_unit: Some(PathBuf::from("/usr/lib/systemd/system/demo-agent.service")),
        ..fresh(Os::Linux)
    };
    let system = system(Os::Linux, Some(Manager::Systemd));
    let refusal = upgrades_for(&description, &system, &facts, &within("patch")).unwrap_err();
    assert!(matches!(refusal, Refusal::PackageOwns(_)), "{refusal:?}");
    assert!(refusal.to_string().contains("repository"), "{refusal}");
}

fn updates_for(
    description: &Description,
    system: &System,
    facts: &Facts,
    updates: Option<bool>,
) -> Result<Plan, Refusal> {
    let layout = Layout::new(description, system, None);
    let upgrades = Upgrades::Keep;
    install(
        description,
        system,
        &layout,
        facts,
        None,
        &upgrades,
        updates,
    )
}

#[test]
fn security_updates_have_units_of_their_own_only_where_they_are_allowed() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let units = ["path", "service"]
        .map(|unit| PathBuf::from(format!("/etc/systemd/system/demo-agent-updates.{unit}")));
    let plan = updates_for(&description, &system, &fresh(Os::Linux), Some(true)).unwrap();
    let texts = description.updates.unwrap();
    for (path, contents) in units.iter().zip([texts.path, texts.service]) {
        let file = Step::File {
            path: path.clone(),
            contents: contents.into(),
            mode: 0o644,
            owner: Owner::Root,
        };
        assert!(plan.steps.contains(&file), "{} in\n{plan}", path.display());
    }
    assert_eq!(
        commands(&plan)[1..],
        [
            "systemctl daemon-reload",
            "systemctl enable demo-agent-updates.path",
            "systemctl restart demo-agent-updates.path",
            "systemctl enable demo-agent",
            "systemctl restart demo-agent",
        ]
    );
    // One choice is not the other.
    let touches = |plan: &Plan, what: &str| plan.to_string().contains(what);
    assert!(!touches(&plan, "demo-agent-upgrade"), "{plan}");
    let upgrades =
        upgrades_for(&description, &system, &fresh(Os::Linux), &within("patch")).unwrap();
    assert!(!touches(&upgrades, "demo-agent-updates"), "{upgrades}");
    // Off by default, and as it was when not said.
    let there = Facts {
        updates_exists: true,
        ..installed(Os::Linux)
    };
    for facts in [fresh(Os::Linux), there.clone()] {
        let plan = updates_for(&description, &system, &facts, None).unwrap();
        assert!(!touches(&plan, "demo-agent-updates"), "{plan}");
    }
    // Turned off and uninstalled, both units go; --purge takes the results.
    let layout = Layout::new(&description, &system, None);
    let state = Step::Purge {
        path: PathBuf::from("/var/lib/demo-agent-updates"),
    };
    for (plan, purged) in [
        (
            updates_for(&description, &system, &there, Some(false)).unwrap(),
            false,
        ),
        (
            uninstall(&description, &system, &layout, &there, false).unwrap(),
            false,
        ),
        (
            uninstall(&description, &system, &layout, &there, true).unwrap(),
            true,
        ),
    ] {
        assert!(commands(&plan)
            .iter()
            .any(|c| c == "systemctl disable --now demo-agent-updates.path"));
        for path in &units {
            let removed = Step::Remove { path: path.clone() };
            assert!(plan.steps.contains(&removed), "{plan}");
        }
        assert_eq!(plan.steps.contains(&state), purged, "{plan}");
    }
}

#[test]
fn security_updates_are_refused_where_nothing_would_install_them() {
    let description = agent();
    for (os, manager, said) in [
        (Os::Linux, Manager::OpenRc, "OpenRC"),
        (Os::MacOs, Manager::Launchd, "launchd"),
        (Os::Windows, Manager::WindowsScm, "Windows service control"),
    ] {
        let system = system(os, Some(manager));
        let refusal = updates_for(&description, &system, &fresh(os), Some(true)).unwrap_err();
        let message = refusal.to_string();
        assert!(message.contains("only with systemd"), "{message}");
        assert!(message.contains(said), "{message}");
        assert!(message.contains("nothing was changed"), "{message}");
        assert!(updates_for(&description, &system, &fresh(os), Some(false)).is_ok());
    }
    let facts = Facts {
        vendor_unit: Some(PathBuf::from("/usr/lib/systemd/system/demo-agent.service")),
        ..fresh(Os::Linux)
    };
    let system = system(Os::Linux, Some(Manager::Systemd));
    let refusal = updates_for(&description, &system, &facts, Some(true)).unwrap_err();
    assert!(matches!(refusal, Refusal::PackageOwns(_)), "{refusal:?}");
}

#[test]
fn an_upgrade_replaces_and_restarts_and_its_undo_restarts_the_old_one() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = plan_for(&description, &system, &installed(Os::Linux), None).unwrap();
    assert!(!commands(&plan).iter().any(|c| c.starts_with("useradd")));
    assert!(!plan.steps.iter().any(|s| matches!(s, Step::Setup { .. })));
    assert!(plan.steps.contains(&Step::Command {
        argv: vec!["systemctl".into(), "enable".into(), "demo-agent".into()],
        undo: None,
        may_fail: false,
    }));
    assert!(plan.after_undo.contains(&vec![
        "systemctl".into(),
        "restart".into(),
        "demo-agent".into()
    ]));
}

#[test]
fn the_running_binary_in_its_place_is_not_copied_over_itself() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let facts = Facts {
        current_exe: PathBuf::from("/usr/local/bin/demo-agent"),
        ..installed(Os::Linux)
    };
    let plan = plan_for(&description, &system, &facts, None).unwrap();
    assert!(!plan.steps.iter().any(|s| matches!(s, Step::Binary { .. })));
    assert!(plan.notes[0].contains("stays as it is"));
}

#[test]
fn the_running_binary_behind_a_linked_directory_is_in_its_place() {
    let facts = Facts {
        current_exe: PathBuf::from("/data/local/bin/demo-agent"),
        installed_exe: PathBuf::from("/data/local/bin/demo-agent"),
        ..installed(Os::Linux)
    };
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = plan_for(&agent(), &system, &facts, None).unwrap();
    assert!(!plan.steps.iter().any(|s| matches!(s, Step::Binary { .. })));
    // The plan goes on naming the path of the layout.
    let note = &plan.notes[0];
    assert!(note.starts_with(&agent_binary(&system)), "{note}");
}

fn agent_binary(system: &System) -> String {
    let layout = Layout::new(&agent(), system, None);
    layout.binary.display().to_string()
}

#[test]
fn a_dynamic_user_gets_no_account_and_a_safe_configuration_once() {
    let description = server();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = plan_for(&description, &system, &fresh(Os::Linux), None).unwrap();
    assert!(!commands(&plan).iter().any(|c| c.contains("useradd")));
    assert!(plan.steps.contains(&Step::Directory {
        path: PathBuf::from("/etc/demo"),
        mode: 0o755,
        owner: Owner::Root,
    }));
    assert!(plan.steps.contains(&Step::File {
        path: PathBuf::from("/etc/demo/config.toml"),
        // Joined as the host running the tests joins paths.
        contents: format!(
            "state = {:?}\n",
            Path::new("/var/lib/demo").join("state.redb")
        ),
        mode: 0o644,
        owner: Owner::Root,
    }));
    // systemd makes /var/lib/demo itself.
    assert!(!plan
        .steps
        .iter()
        .any(|s| matches!(s, Step::Directory { path, .. } if path == Path::new("/var/lib/demo"))));
    // An existing configuration is never written.
    let plan = plan_for(&description, &system, &installed(Os::Linux), None).unwrap();
    assert!(!plan
        .steps
        .iter()
        .any(|s| matches!(s, Step::File { path, .. } if path.ends_with("config.toml"))));
    assert!(plan.notes.iter().any(|n| n.contains("is kept as it is")));
}

#[test]
fn a_configuration_elsewhere_is_named_in_the_unit() {
    let description = server();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let layout = Layout::new(&description, &system, Some(Path::new("/srv/demo.toml")));
    let plan = install(
        &description,
        &system,
        &layout,
        &fresh(Os::Linux),
        None,
        &Upgrades::Off,
        None,
    )
    .unwrap();
    let unit = plan
        .steps
        .iter()
        .find_map(|s| match s {
            Step::File { path, contents, .. } if path.ends_with("demo.service") => Some(contents),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        unit,
        "ExecStart=/usr/local/bin/demod --config /srv/demo.toml\n"
    );
    // The operator's directory is not made with our mode.
    assert!(!plan
        .steps
        .iter()
        .any(|s| matches!(s, Step::Directory { path, .. } if path == Path::new("/srv"))));
}

#[test]
fn openrc_with_busybox_uses_addgroup_and_adduser_and_rc_update() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::OpenRc));
    let facts = Facts {
        account_tool: Some(AccountTool::BusyboxAdduser),
        nologin: PathBuf::from("/sbin/nologin"),
        ..fresh(Os::Linux)
    };
    let plan = plan_for(&description, &system, &facts, Some(&join())).unwrap();
    assert_eq!(
        commands(&plan),
        [
            "addgroup -S demo-agent",
            "adduser -S -D -H -h /var/lib/demo-agent -s /sbin/nologin -G demo-agent demo-agent",
            "rc-update add demo-agent default",
            "rc-service demo-agent restart",
        ]
    );
    assert!(plan.steps.iter().any(|s| matches!(
        s,
        Step::File { path, mode: 0o755, .. } if path == Path::new("/etc/init.d/demo-agent")
    )));
}

#[test]
fn without_a_known_service_manager_it_refuses_and_says_what_to_run() {
    let description = agent();
    let system = system(Os::Linux, None);
    let refusal = plan_for(&description, &system, &fresh(Os::Linux), None).unwrap_err();
    let Refusal::NoManager(message) = refusal else {
        panic!("{refusal:?}")
    };
    assert!(message.contains("nothing was changed"));
    assert!(message.contains("/usr/local/bin/demo-agent run"));
    let layout = Layout::new(&description, &system, None);
    assert!(uninstall(&description, &system, &layout, &fresh(Os::Linux), false).is_err());
}

#[test]
fn a_service_a_package_installed_is_not_installed_twice() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let facts = Facts {
        vendor_unit: Some(PathBuf::from("/usr/lib/systemd/system/demo-agent.service")),
        ..fresh(Os::Linux)
    };
    let refusal = plan_for(&description, &system, &facts, None).unwrap_err();
    assert!(matches!(refusal, Refusal::PackageOwns(_)), "{refusal:?}");
    assert!(refusal
        .to_string()
        .contains("systemctl enable --now demo-agent"));
    let layout = Layout::new(&description, &system, None);
    let refusal = uninstall(&description, &system, &layout, &facts, true).unwrap_err();
    assert!(refusal.to_string().contains("remove that package"));
}

#[test]
fn a_directory_others_can_write_is_refused() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let mut facts = fresh(Os::Linux);
    facts.ancestors[0].mode = 0o777;
    let refusal = plan_for(&description, &system, &facts, None).unwrap_err();
    assert!(matches!(refusal, Refusal::UnsafeDirectory(_)));
    assert!(refusal.to_string().contains("/usr/local/bin"));
    // Another user's directory is refused; the sudo user's is not.
    facts.ancestors[0].mode = 0o755;
    facts.ancestors[0].uid = 1001;
    assert!(plan_for(&description, &system, &facts, None).is_err());
    facts.ancestors[0].uid = 1000;
    assert!(plan_for(&description, &system, &facts, None).is_ok());
    // Writable by a group: root's (or macOS's admin) only.
    facts.ancestors[0].mode = 0o775;
    facts.ancestors[0].gid = 80;
    assert!(plan_for(&description, &system, &facts, None).is_err());
    let mac = self::system(Os::MacOs, Some(Manager::Launchd));
    let mut mac_facts = fresh(Os::MacOs);
    mac_facts.ancestors = facts.ancestors.clone();
    assert!(plan_for(&description, &mac, &mac_facts, None).is_ok());
}

#[test]
fn macos_makes_a_hidden_role_account_and_a_launch_daemon() {
    let description = server();
    let system = system(Os::MacOs, Some(Manager::Launchd));
    let plan = plan_for(&description, &system, &fresh(Os::MacOs), None).unwrap();
    let commands = commands(&plan);
    // 200 and 201 are taken.
    assert!(commands.contains(&"dscl . -create /Users/_demo UniqueID 202".to_string()));
    assert!(commands.contains(&"dscl . -create /Groups/_demo PrimaryGroupID 202".to_string()));
    assert!(commands.contains(&"dscl . -create /Users/_demo IsHidden 1".to_string()));
    assert!(commands.contains(&"dscl . -create /Users/_demo Password *".to_string()));
    assert!(commands.ends_with(&[
        "launchctl enable system/demo".to_string(),
        "launchctl bootstrap system /Library/LaunchDaemons/demo.plist".to_string(),
    ]));
    let base = PathBuf::from("/Library/Application Support/demo");
    assert!(plan.steps.contains(&Step::Directory {
        path: base.clone(),
        mode: 0o750,
        owner: Owner::RootGroup("_demo".into()),
    }));
    assert!(plan.steps.contains(&Step::Directory {
        path: base.join("data"),
        mode: 0o700,
        owner: Owner::Account("_demo".into()),
    }));
    assert!(plan.steps.contains(&Step::File {
        path: base.join("config.toml"),
        contents: format!("state = {:?}\n", base.join("data").join("state.redb")),
        mode: 0o640,
        owner: Owner::RootGroup("_demo".into()),
    }));
    // The base directory is made once.
    let made = plan
        .steps
        .iter()
        .filter(|s| matches!(s, Step::Directory { path, .. } if *path == base))
        .count();
    assert_eq!(made, 1);
}

#[test]
fn a_macos_upgrade_boots_the_old_daemon_out_first() {
    let description = agent();
    let system = system(Os::MacOs, Some(Manager::Launchd));
    let plan = plan_for(&description, &system, &installed(Os::MacOs), None).unwrap();
    assert_eq!(commands(&plan)[0], "launchctl bootout system/demo-agent");
    let bootout = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[1] == "bootout"),
    );
    assert!(matches!(
        &plan.steps[bootout + 1],
        Step::WaitUntilFails { argv, .. } if argv.join(" ") == "launchctl print system/demo-agent"
    ));
    assert!(!commands(&plan).iter().any(|c| c.contains("-create")));
}

#[test]
fn windows_registers_a_service_under_its_virtual_account() {
    let description = agent();
    let system = system(Os::Windows, Some(Manager::WindowsScm));
    let facts = Facts {
        current_exe: PathBuf::from(r"C:\Users\someone\Downloads\demo-agent.exe"),
        ..fresh(Os::Windows)
    };
    let plan = plan_for(&description, &system, &facts, Some(&join())).unwrap();
    let data = PathBuf::from(r"C:\ProgramData").join("demo-agent");
    let binary = PathBuf::from(r"C:\Program Files")
        .join("paapeOS")
        .join("demo-agent.exe");
    let register = position(&plan, |s| matches!(s, Step::WindowsService { .. }));
    assert_eq!(
        plan.steps[register],
        Step::WindowsService {
            name: "demo-agent".into(),
            display: "demo agent".into(),
            binary: binary.clone(),
            args: vec![
                "--dir".into(),
                data.to_string_lossy().into_owned(),
                "service".into()
            ],
            account: r"NT SERVICE\demo-agent".into(),
            exists: false,
        }
    );
    // The access list names the service, so it comes after it.
    let acl = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[0] == "icacls"),
    );
    assert!(register < acl);
    let Step::Command { argv, .. } = &plan.steps[acl] else {
        unreachable!()
    };
    assert!(argv.contains(&"/inheritance:r".to_string()));
    assert!(argv.contains(&r"NT SERVICE\demo-agent:(OI)(CI)F".to_string()));
    assert_eq!(argv.len(), 7, "only the service, SYSTEM and Administrators");
    let setup = position(&plan, |s| matches!(s, Step::Setup { .. }));
    assert!(acl < setup);
    assert!(matches!(
        &plan.steps[setup],
        Step::Setup { account: None, .. }
    ));
    assert_eq!(
        plan.steps.last(),
        Some(&Step::StartWindowsService {
            name: "demo-agent".into()
        })
    );
    assert!(!commands(&plan).iter().any(|c| c.contains("useradd")));
}

#[test]
fn a_fresh_windows_install_refuses_a_data_directory_it_did_not_make() {
    let description = agent();
    let system = system(Os::Windows, Some(Manager::WindowsScm));
    let facts = Facts {
        data_exists: true,
        ..fresh(Os::Windows)
    };
    let refusal = plan_for(&description, &system, &facts, None).unwrap_err();
    assert!(
        matches!(refusal, Refusal::UnsafeDirectory(_)),
        "{refusal:?}"
    );
    let message = refusal.to_string();
    assert!(message.contains("already exists"));
    assert!(message.contains("was not made by this installer"));
    assert!(message.contains("nothing was changed"));
    assert!(message.contains("Remove it deliberately"));
}

#[test]
fn a_windows_upgrade_stops_the_service_and_resets_the_data_directory() {
    let description = agent();
    let system = system(Os::Windows, Some(Manager::WindowsScm));
    let plan = plan_for(&description, &system, &installed(Os::Windows), None).unwrap();
    assert!(matches!(plan.steps[0], Step::StopWindowsService { .. }));
    assert!(plan
        .steps
        .iter()
        .any(|s| matches!(s, Step::WindowsService { exists: true, .. })));
    let data = PathBuf::from(r"C:\ProgramData").join("demo-agent");
    let takeown = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[0] == "takeown"),
    );
    let reset = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[0] == "icacls" && argv.contains(&"/reset".into())),
    );
    let narrowed = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[0] == "icacls" && argv.contains(&"/inheritance:r".into())),
    );
    assert!(takeown < reset && reset < narrowed);
    assert_eq!(
        plan.steps[takeown],
        Step::Command {
            argv: vec![
                "takeown".into(),
                "/F".into(),
                data.to_string_lossy().into_owned(),
                "/A".into(),
            ],
            undo: None,
            may_fail: false,
        }
    );
    assert_eq!(
        plan.steps[reset],
        Step::Command {
            argv: vec![
                "icacls".into(),
                data.to_string_lossy().into_owned(),
                "/reset".into(),
                "/C".into(),
            ],
            undo: None,
            may_fail: false,
        }
    );
    let shown = plan.to_string();
    assert!(shown.contains("takeown /F"), "{shown}");
    assert!(shown.contains("/reset /C"), "{shown}");
}

#[test]
fn windows_writes_the_configuration_inside_the_protected_directory() {
    let description = server();
    let system = system(Os::Windows, Some(Manager::WindowsScm));
    let plan = plan_for(&description, &system, &fresh(Os::Windows), None).unwrap();
    let acl = position(
        &plan,
        |s| matches!(s, Step::Command { argv, .. } if argv[0] == "icacls"),
    );
    let config = position(
        &plan,
        |s| matches!(s, Step::File { path, .. } if path.ends_with("config.toml")),
    );
    assert!(acl < config, "the file inherits the narrowed access list");
}

#[test]
fn uninstall_keeps_configuration_and_data_unless_purged() {
    for (os, manager) in [
        (Os::Linux, Manager::Systemd),
        (Os::Linux, Manager::OpenRc),
        (Os::MacOs, Manager::Launchd),
        (Os::Windows, Manager::WindowsScm),
    ] {
        let description = server();
        let system = system(os, Some(manager));
        let layout = Layout::new(&description, &system, None);
        let facts = installed(os);
        let plan = uninstall(&description, &system, &layout, &facts, false).unwrap();
        assert!(
            !plan.steps.iter().any(|s| matches!(s, Step::Purge { .. })),
            "{os:?}: the state is never deleted without --purge"
        );
        assert!(plan.notes.iter().any(|n| n.contains("--purge")));
        assert!(plan.steps.contains(&Step::Remove {
            path: layout.binary.clone()
        }));
        let purged = uninstall(&description, &system, &layout, &facts, true).unwrap();
        let purges: Vec<&Path> = purged
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Purge { path } => Some(path.as_path()),
                _ => None,
            })
            .collect();
        match os {
            Os::Linux if manager == Manager::Systemd => assert_eq!(
                purges,
                [
                    Path::new("/etc/demo"),
                    Path::new("/var/lib/demo"),
                    Path::new("/var/lib/private/demo")
                ]
            ),
            Os::Linux => assert_eq!(purges, [Path::new("/etc/demo"), Path::new("/var/lib/demo")]),
            Os::MacOs => assert_eq!(purges, [Path::new("/Library/Application Support/demo")]),
            Os::Windows => assert_eq!(purges, [Path::new(r"C:\ProgramData").join("demo")]),
        }
    }
}

#[test]
fn purge_removes_the_account_it_made() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let layout = Layout::new(&description, &system, None);
    let plan = uninstall(&description, &system, &layout, &installed(Os::Linux), true).unwrap();
    let commands = commands(&plan);
    assert_eq!(commands[0], "systemctl disable --now demo-agent");
    assert!(commands.contains(&"userdel demo-agent".to_string()));
    let mac = self::system(Os::MacOs, Some(Manager::Launchd));
    let layout = Layout::new(&description, &mac, None);
    let plan = uninstall(&description, &mac, &layout, &installed(Os::MacOs), true).unwrap();
    assert!(commands_of(&plan).contains(&"dscl . -delete /Users/_demo-agent".to_string()));
}

fn commands_of(plan: &Plan) -> Vec<String> {
    commands(plan)
}

#[test]
fn uninstalling_what_is_not_there_says_so() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let layout = Layout::new(&description, &system, None);
    let plan = uninstall(&description, &system, &layout, &fresh(Os::Linux), false).unwrap();
    assert!(plan.steps.is_empty());
    assert!(plan.notes[0].contains("not installed"));
}

#[test]
fn the_shown_plan_names_the_secret_but_never_holds_it() {
    let description = agent();
    let system = system(Os::Linux, Some(Manager::Systemd));
    let plan = plan_for(&description, &system, &fresh(Os::Linux), Some(&join())).unwrap();
    let shown = plan.to_string();
    assert!(shown.contains("run as demo-agent: /usr/local/bin/demo-agent join --url https://paapeos.example.org (with DEMO_TOKEN from this run, not shown)"), "{shown}");
}

#[test]
fn not_being_root_is_said_in_one_sentence() {
    let refusal = not_admin("demo-agent install", Os::Linux).to_string();
    assert_eq!(
        refusal,
        "`demo-agent install` must run as root (sudo demo-agent install); nothing was changed"
    );
    assert!(not_admin("demod install", Os::Windows)
        .to_string()
        .contains("administrator"));
}

#[test]
fn a_test_root_moves_every_unix_path_under_it() {
    let description = agent();
    let mut system = system(Os::Linux, Some(Manager::Systemd));
    system.root = PathBuf::from("/tmp/root");
    let layout = Layout::new(&description, &system, None);
    assert_eq!(
        layout.binary,
        Path::new("/tmp/root/usr/local/bin/demo-agent")
    );
    assert_eq!(layout.data, Path::new("/tmp/root/var/lib/demo-agent"));
    assert_eq!(
        layout.unit.as_deref(),
        Some(Path::new("/tmp/root/etc/systemd/system/demo-agent.service"))
    );
}

use super::*;
use crate::pool::RunnerKind;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn godot() -> Engine {
    Engine {
        id: "godot-4".into(),
        name: "Godot 4.8".into(),
        image: "docker.io/barichello/godot-ci:4.8".into(),
        program: Some("godot".into()),
        args: [
            "--headless",
            "--path",
            "{project}",
            "--export-release",
            "{preset}",
            "{output}",
        ]
        .map(String::from)
        .to_vec(),
        cpu_millis: 4000,
        memory_mb: 4096,
        disk_mb: 8192,
        timeout_minutes: 30,
    }
}

fn settings() -> GamesSettings {
    GamesSettings {
        profile: Some("studio".into()),
        engines: vec![godot()],
        projects: vec![Project {
            id: "space-rocks".into(),
            name: "Space Rocks".into(),
            engine: "godot-4".into(),
            repository: "https://git.example.org/games/space-rocks.git".into(),
            path: Some("game".into()),
            exports: vec![
                Export {
                    preset: "Linux".into(),
                    file: "space-rocks.x86_64".into(),
                },
                Export {
                    preset: "Web (HTML5)".into(),
                    file: "index.zip".into(),
                },
            ],
        }],
    }
}

fn build(export: &str) -> BuildRequest {
    BuildRequest {
        export: export.into(),
        commit: COMMIT.into(),
    }
}

#[test]
fn a_build_is_a_pool_task_with_the_engines_template_filled() {
    let settings = settings();
    assert!(settings.validate().is_ok(), "{:?}", settings.validate());
    let task = build_request(&settings, "space-rocks", &build("Web (HTML5)")).unwrap();
    assert!(task.validate().is_ok(), "{:?}", task.validate());
    let TaskSpec::Container(container) = &task.spec else {
        panic!("a container")
    };
    assert_eq!(container.command.as_deref(), Some("godot"));
    assert_eq!(
        container.args,
        [
            "--headless",
            "--path",
            "/work/project/game",
            "--export-release",
            "Web (HTML5)",
            "/work/out/index.zip"
        ]
    );
    assert_eq!(task.kind, TASK_KIND);
    assert_eq!(task.name, "build-space-rocks");
    assert_eq!(task.artifacts.as_deref(), Some("out"));
    assert!(
        matches!(&task.inputs[0], Input::Git { commit, path: Some(path), .. } if commit == COMMIT && path == "project")
    );
    assert_eq!(task.requirements.timeout_seconds, 30 * 60);
    assert!(task.requirements.labels.is_empty(), "no machine is named");
    let tasked = crate::pool::Task::new(
        crate::pool::TaskId(1),
        task.clone(),
        task.requirements.clone(),
        "op",
        1,
    );
    assert!(!RunnerKind::Cluster.takes(&tasked));
}

#[test]
fn only_what_the_project_lists_is_built() {
    let settings = settings();
    assert!(build_request(&settings, "space-rocks", &build("Windows"))
        .unwrap_err()
        .contains("export"));
    assert!(build_request(&settings, "other", &build("Linux"))
        .unwrap_err()
        .contains("project"));
    let mut short = build("Linux");
    short.commit = "main".into();
    assert!(build_request(&settings, "space-rocks", &short)
        .unwrap_err()
        .contains("full commit"));
    short.commit = "0123456".into();
    assert!(build_request(&settings, "space-rocks", &short).is_err());
    assert!(
        build_request(&GamesSettings::default(), "space-rocks", &build("Linux"))
            .unwrap_err()
            .contains("not configured")
    );
}

#[test]
fn engines_and_projects_are_checked() {
    let mut bad = settings();
    bad.engines[0].args.push("{secret}".into());
    assert!(bad.validate().unwrap_err().contains("placeholder"));
    bad = settings();
    bad.engines[0].args.retain(|arg| arg != "{output}");
    assert!(bad.validate().unwrap_err().contains("{output}"));
    bad = settings();
    bad.projects[0].exports[0].preset = "--script evil.gd".into();
    assert!(bad.validate().is_err());
    bad = settings();
    bad.projects[0].exports[0].file = "../escape".into();
    assert!(bad.validate().is_err());
    bad = settings();
    bad.projects[0].repository = "file:///etc".into();
    assert!(bad.validate().unwrap_err().contains("repository"));
    bad = settings();
    bad.projects[0].engine = "unity".into();
    assert!(bad.validate().unwrap_err().contains("engine"));
    bad = settings();
    bad.engines[0].program = Some("-c".into());
    assert!(bad.validate().is_err());
    assert!(!valid_preset("Linux/X11 (64)"));
    assert!(valid_preset("Linux X11 (64)"));
}

#[test]
fn another_engine_needs_only_configuration() {
    let mut settings = settings();
    settings.engines.push(Engine {
        id: "make-love".into(),
        name: "LÖVE".into(),
        image: "registry.example.org/love-build:11".into(),
        program: None,
        args: [
            "--source",
            "{project}",
            "--target",
            "{preset}",
            "--out",
            "{output}",
        ]
        .map(String::from)
        .to_vec(),
        cpu_millis: 1000,
        memory_mb: 512,
        disk_mb: 1024,
        timeout_minutes: 10,
    });
    settings.projects[0].engine = "make-love".into();
    assert!(settings.validate().is_ok());
    let task = build_request(&settings, "space-rocks", &build("Linux")).unwrap();
    let TaskSpec::Container(container) = &task.spec else {
        panic!("a container")
    };
    assert_eq!(container.command, None);
    assert_eq!(
        container.args.join(" "),
        "--source /work/project/game --target Linux --out /work/out/space-rocks.x86_64"
    );
}

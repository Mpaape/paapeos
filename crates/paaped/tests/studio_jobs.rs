//! The Studio's pool jobs end to end: the real `paaped` binary and the real
//! agent with a container runner whose engine is the test-only fake engine
//! (`examples/fake_container_engine.rs`). A video job goes from a preset to
//! a task the scheduler places, to the result kept as the task's artifact.

mod support;

use paapeos_client::ClientError;
use paapeos_core::pool::{Connectivity, TaskSpec, TaskState};
use paapeos_core::studio::videos::{Source, VideoRequest};
use sha2::{Digest as _, Sha256};
use std::time::Duration;
use support::{Lab, LabOptions, RealAgent};

const SOON: Duration = Duration::from_secs(30);
const IMAGE: &str = "registry.example.org/studio/ffmpeg:9.1";
const GODOT: &str = "registry.example.org/studio/godot:4.8";

/// A tar archive holding one file.
fn bundle(name: &str, content: &[u8]) -> Vec<u8> {
    let mut archive = tar::Builder::new(Vec::new());
    let mut header = tar::Header::new_gnu();
    header.set_size(content.len() as u64);
    header.set_mode(0o644);
    header.set_cksum();
    archive.append_data(&mut header, name, content).unwrap();
    archive.into_inner().unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn extra(git: &str) -> String {
    format!(
        r#"[pool.profiles.studio]
images = ["{IMAGE}", "{GODOT}"]
runners = ["container"]
max_disk_bytes = 1099511627776

[studio.videos]
image = "{IMAGE}"
profile = "studio"

[[studio.videos.presets]]
id = "web-720"
name = "Web, 720p"
kind = "transcode"
video = "h264"
quality = 23
max_height = 720
audio = "aac"
container = "mp4"
cpu_millis = 100
memory_mb = 64
disk_mb = 64

[[studio.videos.presets]]
id = "clip"
name = "Clip"
kind = "cut"
video = "copy"
audio = "copy"
container = "mkv"
cpu_millis = 100
memory_mb = 64
disk_mb = 64

[studio.games]
profile = "studio"

[[studio.games.engines]]
id = "godot-4"
name = "Godot 4.8"
image = "{GODOT}"
program = "godot"
args = ["--headless", "--path", "{{project}}", "--export-release", "{{preset}}", "{{output}}"]
cpu_millis = 100
memory_mb = 64
disk_mb = 64

[[studio.games.projects]]
id = "space-rocks"
name = "Space Rocks"
engine = "godot-4"
repository = "{git}/space-rocks.git"
exports = [{{ preset = "Linux", file = "space-rocks.x86_64" }}]
"#
    )
}

/// Runs git in `dir`.
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A Godot project in a bare repository served over HTTP as static files
/// (git's dumb protocol), and its commit.
async fn repository(dir: &std::path::Path) -> (String, String) {
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q"]);
    std::fs::write(work.join("project.godot"), "config_version=5\n").unwrap();
    git(&work, &["add", "project.godot"]);
    git(&work, &["commit", "-qm", "a game"]);
    let commit = git(&work, &["rev-parse", "HEAD"]);
    let bare = dir.join("space-rocks.git");
    git(
        dir,
        &[
            "clone",
            "-q",
            "--bare",
            work.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    git(&bare, &["update-server-info"]);
    let root = dir.to_path_buf();
    let app = axum::Router::new().route(
        "/{*path}",
        axum::routing::get(
            move |axum::extract::Path(path): axum::extract::Path<String>| {
                let root = root.clone();
                async move {
                    if path.split('/').any(|part| part == "..") {
                        return Err(axum::http::StatusCode::NOT_FOUND);
                    }
                    std::fs::read(root.join(path)).map_err(|_| axum::http::StatusCode::NOT_FOUND)
                }
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (url, commit)
}

async fn lab(git: &str) -> (Lab, RealAgent, String) {
    let lab = Lab::start_with(
        "studio-jobs",
        LabOptions {
            extra: extra(git),
            ..LabOptions::default()
        },
    )
    .await;
    let agent = RealAgent::join_with_fake_engine(&lab, "studio-machine").await;
    lab.until_machine(agent.machine(), "online", SOON, |view| {
        view.connectivity == Connectivity::Online
    })
    .await;
    let source = bundle("trip/day1.mov", b"moving pictures");
    let digest = sha256_hex(&source);
    std::fs::create_dir_all(agent.bundles()).unwrap();
    std::fs::write(agent.bundles().join(format!("sha256-{digest}.tar")), source).unwrap();
    (lab, agent, digest)
}

fn request(preset: &str, digest: &str) -> VideoRequest {
    VideoRequest {
        preset: preset.into(),
        source: Source {
            bundle: digest.into(),
            file: "trip/day1.mov".into(),
        },
        start_ms: None,
        end_ms: None,
        at_ms: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_video_job_runs_on_the_pool_and_leaves_its_result() {
    let (lab, agent, digest) = lab("http://127.0.0.1:9").await;
    let view = lab.viewer.studio_videos().await.unwrap();
    assert!(view.configured && view.pool);
    assert_eq!(view.presets.len(), 2);

    // Only an operator starts a job; a viewer is refused by the pool.
    let refused = lab
        .viewer
        .studio_video(&request("web-720", &digest))
        .await
        .unwrap_err();
    assert!(matches!(refused, ClientError::Forbidden(_)), "{refused}");
    // A source that tries to be an option is refused before the pool.
    let mut sneaky = request("web-720", &digest);
    sneaky.source.file = "-f lavfi".into();
    assert!(lab.operator.studio_video(&sneaky).await.is_err());

    let submitted = lab
        .operator
        .studio_video(&request("web-720", &digest))
        .await
        .unwrap();
    let id = submitted.task.id;
    let done = lab.until_state(id, TaskState::Succeeded, SOON).await;
    // A task of the pool: it named no machine, the scheduler chose one.
    assert_eq!(done.attempts[0].machine, agent.machine());
    assert_eq!(done.task.kind, "studio-video");
    assert_eq!(done.task.submitted_by, "operator");
    let TaskSpec::Container(container) = &done.task.spec else {
        panic!("a container")
    };
    assert_eq!(container.image, IMAGE);
    assert!(container
        .args
        .contains(&"/work/in/trip/day1.mov".to_string()));

    let artifacts = lab.viewer.task_artifacts(id).await.unwrap().artifacts;
    assert_eq!(artifacts.len(), 1);
    assert_eq!(artifacts[0].name, "day1-web-720.mp4");
    let bytes = lab
        .viewer
        .task_artifact(id, 1, "day1-web-720.mp4")
        .await
        .unwrap();
    assert_eq!(bytes, b"fake transcode of moving pictures");
    let output = lab.output(id).await;
    assert!(output.contains("out_time_us=1500000"), "{output}");

    // The Studio shows the job with its result, and who started it.
    let view = lab.viewer.studio_videos().await.unwrap();
    let paapeos_core::Section::Ready(jobs) = &view.jobs else {
        panic!("jobs: {:?}", view.jobs)
    };
    assert_eq!(jobs[0].task, id);
    assert_eq!(jobs[0].submitted_by, "operator");
    assert_eq!(jobs[0].artifacts[0].name, "day1-web-720.mp4");
    let screen = serde_json::to_string(&lab.viewer.studio_videos_screen().await.unwrap()).unwrap();
    assert!(screen.contains("day1-web-720.mp4"), "{screen}");
    let audit = lab.audit().await;
    assert!(audit
        .iter()
        .any(|event| event.action == "pool.task.submit" && event.actor == "operator"));

    // A cut takes its times; the result is the cut.
    let mut cut = request("clip", &digest);
    cut.start_ms = Some(1_000);
    cut.end_ms = Some(3_500);
    let id = lab.operator.studio_video(&cut).await.unwrap().task.id;
    lab.until_state(id, TaskState::Succeeded, SOON).await;
    let bytes = lab
        .viewer
        .task_artifact(id, 1, "day1-clip.mkv")
        .await
        .unwrap();
    assert_eq!(bytes, b"fake cut of moving pictures");
    agent.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_game_build_checks_out_its_commit_and_leaves_its_export() {
    let dir = support::TempDir::new("studio-git");
    let (url, commit) = repository(dir.path()).await;
    let (lab, agent, _) = lab(&url).await;
    let view = lab.viewer.studio_games().await.unwrap();
    assert!(view.configured && view.pool);
    assert_eq!(view.projects[0].exports, ["Linux"]);
    assert!(view.projects[0].builds.is_empty());

    let request = paapeos_core::studio::games::BuildRequest {
        export: "Linux".into(),
        commit: commit.clone(),
    };
    let refused = lab
        .viewer
        .studio_build("space-rocks", &request)
        .await
        .unwrap_err();
    assert!(matches!(refused, ClientError::Forbidden(_)), "{refused}");
    let mut other = request.clone();
    other.export = "--script evil.gd".into();
    assert!(lab
        .operator
        .studio_build("space-rocks", &other)
        .await
        .is_err());
    other = request.clone();
    other.commit = "main".into();
    assert!(lab
        .operator
        .studio_build("space-rocks", &other)
        .await
        .is_err());

    let id = lab
        .operator
        .studio_build("space-rocks", &request)
        .await
        .unwrap()
        .task
        .id;
    let done = lab.until_state(id, TaskState::Succeeded, SOON).await;
    assert_eq!(done.task.kind, "studio-build");
    let bytes = lab
        .viewer
        .task_artifact(id, 1, "space-rocks.x86_64")
        .await
        .unwrap();
    assert_eq!(bytes, b"fake export Linux");
    let output = lab.output(id).await;
    assert!(output.contains("Exporting preset \"Linux\""), "{output}");

    let view = lab.viewer.studio_games().await.unwrap();
    let build = &view.projects[0].builds[0];
    assert_eq!((build.task, build.state), (id, TaskState::Succeeded));
    assert_eq!(build.submitted_by, "operator");
    assert_eq!(build.artifacts[0].name, "space-rocks.x86_64");
    let screen = serde_json::to_string(&lab.viewer.studio_games_screen().await.unwrap()).unwrap();
    assert!(screen.contains("space-rocks.x86_64"), "{screen}");
    agent.stop().await.unwrap();
}

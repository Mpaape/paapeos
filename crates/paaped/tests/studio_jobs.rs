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

fn extra() -> String {
    format!(
        r#"[pool.profiles.studio]
images = ["{IMAGE}"]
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
"#
    )
}

async fn lab() -> (Lab, RealAgent, String) {
    let lab = Lab::start_with(
        "studio-jobs",
        LabOptions {
            extra: extra(),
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
    let (lab, agent, digest) = lab().await;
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

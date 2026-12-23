//! A task in a virtual machine, end to end (ADR 58): a real server, a real
//! agent and a real emulator, with the cloud image `.github/live/pool/vm.sh`
//! downloads. Without them the test says so and passes.

mod support;

use paapeos_agent::setup;
use paapeos_core::api::pool::BundlePiece;
use paapeos_core::pool::{
    Connectivity, Digest, EnvVar, Isolation, NetworkAccess, RunnerKind, TaskRequest, TaskSpec,
    TaskState, VmSpec, BUNDLE_PIECE_MAX_BYTES,
};
use std::path::PathBuf;
use std::time::Duration;
use support::{Lab, LabOptions, RealAgent};

/// What tasks run; nothing unless an agent runs it as a task.
#[test]
#[ignore = "the program of the pool's tasks, run by the agent"]
fn task_program() {
    support::task_program();
}

const SOON: Duration = Duration::from_secs(30);
/// A guest starts in ten seconds, or in minutes without the processor's
/// support.
const BOOTED: Duration = Duration::from_secs(400);
const SECRET: &str = "hunter22-value";

/// `script` in a virtual machine of `image`.
fn task(name: &str, image: &Digest, script: &str) -> TaskRequest {
    let mut spec = VmSpec::new(image.clone(), "sh");
    spec.args = vec!["-c".into(), script.into()];
    spec.env = vec![
        EnvVar::plain("WORDS", "two  words"),
        EnvVar::sensitive("TOKEN", SECRET),
    ];
    TaskRequest::new(name, "e2e", "machines", TaskSpec::VirtualMachine(spec))
}

/// The command lines of the processes whose own holds `text`.
fn processes(text: &str) -> Vec<String> {
    std::fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .map(|line| String::from_utf8_lossy(&line).replace('\0', " "))
        .filter(|line| line.contains(text))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn vm() {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(file), Some(digest)) = (var("PAAPEOS_LIVE_VM_IMAGE"), var("PAAPEOS_LIVE_VM_DIGEST"))
    else {
        assert!(
            var("PAAPEOS_LIVE_REQUIRED").is_none(),
            "PAAPEOS_LIVE_REQUIRED is set but PAAPEOS_LIVE_VM_IMAGE and _DIGEST are not"
        );
        eprintln!("skipped: no image to start a virtual machine from");
        return;
    };
    let image: Digest = digest.parse().unwrap();
    let lab = Lab::start_with(
        "vm",
        LabOptions {
            extra: format!(
                "[pool.profiles.machines]\nvm_images = [\"{image}\"]\nrunners = [\"vm\"]\n\
                 max_disk_bytes = 1073741824\n"
            ),
            ..LabOptions::default()
        },
    )
    .await;
    let executors = setup::executors(&[], true, Duration::from_secs(2)).await;
    assert!(
        executors.get(RunnerKind::VirtualMachine).is_some(),
        "the machine offers virtual machines"
    );
    let agent = RealAgent::join_as(&lab, "host", |agent| {
        agent.registration.runners = executors.runners();
        agent.executors = executors;
    })
    .await;
    lab.until_machine(agent.machine(), "online", SOON, |view| {
        view.connectivity == Connectivity::Online
    })
    .await;

    // The image is sent to the server once, and the machine fetches it.
    let bytes = std::fs::read(PathBuf::from(file)).unwrap();
    let mut offset = 0;
    while offset < bytes.len() {
        let end = bytes.len().min(offset + BUNDLE_PIECE_MAX_BYTES);
        let piece = BundlePiece {
            offset: offset as u64,
            last: end == bytes.len(),
        };
        lab.operator
            .pool_put_bundle(&image, &piece, bytes[offset..end].to_vec())
            .await
            .unwrap();
        offset = end;
    }
    drop(bytes);

    let other: Digest = format!("sha256:{}", "0".repeat(64)).parse().unwrap();
    let refused = lab
        .operator
        .submit_task(&task("other", &other, "true"))
        .await;
    assert!(refused.is_err(), "an image the profile does not name");

    // Every limit enforced, its output, its files and its code.
    let mut request = task(
        "build",
        &image,
        "echo \"$WORDS, $PAAPEOS_TASK in $PWD\"; echo \"token $TOKEN\"; echo aside >&2; \
         nproc; ip -o link | grep -vc ' lo:'; mkdir -p out/deep; echo done > out/deep/result; \
         ln -s /etc/passwd out/link; echo no > elsewhere",
    );
    request.artifacts = Some("out".into());
    request.requirements.cpu_millis = 1500;
    request.requirements.disk_bytes = 256 << 20;
    request.requirements.isolation = Isolation::Required;
    request.requirements.network = NetworkAccess::None;
    let id = lab.submit(&request).await;
    lab.until_state(id, TaskState::Succeeded, BOOTED).await;
    let output = lab.output(id).await;
    assert_eq!(
        output,
        format!("two  words, {id} in /work\ntoken [redacted]\naside\n2\n0\n"),
        "only what the task said"
    );
    let list = lab.viewer.task_artifacts(id).await.unwrap().artifacts;
    let names: Vec<&str> = list.iter().map(|kept| kept.name.as_str()).collect();
    assert_eq!(names, ["deep/result"]);
    let kept = lab.viewer.task_artifact(id, 1, "deep/result").await;
    assert_eq!(kept.unwrap(), b"done\n");
    let left = std::fs::read_dir(agent.paths.work_dir()).unwrap().count();
    assert_eq!(left, 0, "nothing of the attempt stays");

    // The task's own exit code, and the network when it may have one.
    let id = lab
        .submit(&task(
            "fails",
            &image,
            "ip -o link | grep -vc ' lo:'; exit 3",
        ))
        .await;
    let failed = lab.until_state(id, TaskState::Failed, BOOTED).await;
    assert_eq!(failed.attempts[0].exit_code, Some(3), "{failed:#?}");
    assert_eq!(lab.output(id).await, "1\n");

    // While one runs, its process shows no secret; cancelled, it is gone.
    let id = lab
        .submit(&task("long", &image, "echo begun; sleep 3600"))
        .await;
    let own = format!("-name paapeos-{id}-");
    support::eventually("the task's first output", BOOTED, || async {
        lab.output(id).await.contains("begun").then_some(())
    })
    .await;
    let lines = processes(&own);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(processes(SECRET).is_empty(), "{lines:?}");
    lab.operator.cancel_task(id).await.unwrap();
    lab.until_state(id, TaskState::Cancelled, SOON).await;
    assert_eq!(processes(&own), Vec::<String>::new());

    let mut request = task("late", &image, "echo begun; sleep 3600");
    request.requirements.timeout_seconds = 30;
    let id = lab.submit(&request).await;
    let late = lab
        .until_state(id, TaskState::Failed, Duration::from_secs(90))
        .await;
    let reason = late.attempts[0].reason.as_deref().unwrap_or_default();
    assert!(reason.contains("ran out of time"), "{late:#?}");
    let own = format!("-name paapeos-{id}-");
    assert_eq!(processes(&own), Vec::<String>::new());
    agent.stop().await.unwrap();
}

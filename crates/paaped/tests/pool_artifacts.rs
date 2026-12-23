//! Artifacts of the pool end to end (ADR 29): the real agent sends the
//! files a task left after it succeeded, the server checks and keeps them,
//! a viewer downloads them; and only the current attempt is heard.

mod support;

use paapeos_core::api::pool::{ArtifactPiece, PoolRefusalKind};
use paapeos_core::pool::{Connectivity, TaskState};
use paapeos_core::presentation::ui::{Block, Cell, Target};
use sha2::{Digest as _, Sha256};
use std::time::Duration;
use support::{pattern, refusal, Lab, Program, RealAgent, Scripted, VIEWER_TOKEN};

/// What tasks run; nothing unless an agent runs it as a task.
#[test]
#[ignore = "the program of the pool's tasks, run by the agent"]
fn task_program() {
    support::task_program();
}

const SOON: Duration = Duration::from_secs(30);

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_leaves_files_and_a_viewer_downloads_them() {
    let lab = Lab::start("artifacts").await;
    let agent = RealAgent::join(&lab, &lab.url(), "builder", |_| {}).await;
    lab.until_machine(agent.machine(), "online", SOON, |view| {
        view.connectivity == Connectivity::Online
    })
    .await;
    // Bigger than two pieces of 1 MiB, so it travels in three.
    let big = 2 * 1024 * 1024 + 4321;
    let mut request = Program {
        write: vec![
            ("out/game.pck".into(), big),
            ("out/web/index.html".into(), 10),
            ("elsewhere.txt".into(), 5),
        ],
        ..Program::default()
    }
    .task("export");
    request.artifacts = Some("out".into());
    let id = lab.submit(&request).await;
    lab.until_state(id, TaskState::Succeeded, SOON).await;

    let list = lab.viewer.task_artifacts(id).await.unwrap();
    let names: Vec<(&str, u64)> = list
        .artifacts
        .iter()
        .map(|artifact| (artifact.name.as_str(), artifact.bytes))
        .collect();
    assert_eq!(names, [("game.pck", big as u64), ("web/index.html", 10)]);
    assert_eq!(
        list.artifacts[0].sha256.as_deref(),
        Some(hex(&pattern(big)).as_str())
    );
    let bytes = lab.viewer.task_artifact(id, 1, "game.pck").await.unwrap();
    assert!(
        bytes == pattern(big),
        "the download is the file the task wrote"
    );
    let bytes = lab
        .viewer
        .task_artifact(id, 1, "web/index.html")
        .await
        .unwrap();
    assert_eq!(bytes, pattern(10));
    assert!(lab
        .viewer
        .task_artifact(id, 1, "../state.redb")
        .await
        .is_err());
    assert!(lab.viewer.task_artifact(id, 2, "game.pck").await.is_err());

    // The task's page lists them, each a link that downloads it.
    let screen = lab
        .viewer
        .open(&Target::Task { task: id })
        .await
        .unwrap()
        .screen;
    let link = screen
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Table { rows, .. } => rows.iter().flatten().find_map(|cell| match cell {
                Cell::Link { text, url } if text == "web/index.html" => Some(url.clone()),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no link to the file: {screen:?}"));
    let downloaded = reqwest::Client::new()
        .get(format!("{}{link}", lab.url()))
        .bearer_auth(VIEWER_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(downloaded.status(), 200);
    assert_eq!(downloaded.bytes().await.unwrap(), pattern(10));
    agent.stop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_current_attempt_of_a_task_that_keeps_artifacts_is_heard() {
    let lab = Lab::start("artifacts-fenced").await;
    let machine = Scripted::join(&lab, support::registration("scripted")).await;
    let _beating = machine.keep_beating();
    let mut request = Program::default().task("export");
    request.artifacts = Some("out".into());
    let id = lab.submit(&request).await;
    let work = machine.next_work(SOON).await;
    assert_eq!(work.attempt.task, id);
    assert_eq!(work.artifacts.as_deref(), Some("out"));
    assert!(machine.start(work.attempt).await.unwrap().run);
    let piece = |name: &str, incarnation: u64, sha256: Option<String>| ArtifactPiece {
        task: work.attempt.task.0,
        generation: work.attempt.generation,
        machine: work.attempt.machine.0,
        incarnation,
        name: name.into(),
        offset: 0,
        sha256,
    };
    // A start of the agent the server no longer hears is refused.
    let old = piece("a.bin", work.attempt.incarnation - 1, None);
    assert_eq!(
        refusal(
            machine
                .client
                .pool_put_artifact(&old, b"abc".to_vec())
                .await
        ),
        PoolRefusalKind::OldIncarnation
    );
    // A name that leaves the task's directory is refused.
    let escape = piece("../a.bin", work.attempt.incarnation, None);
    assert_eq!(
        refusal(
            machine
                .client
                .pool_put_artifact(&escape, b"abc".to_vec())
                .await
        ),
        PoolRefusalKind::Invalid
    );
    // A digest that does not match discards the file.
    let wrong = piece("a.bin", work.attempt.incarnation, Some("0".repeat(64)));
    assert_eq!(
        refusal(
            machine
                .client
                .pool_put_artifact(&wrong, b"abc".to_vec())
                .await
        ),
        PoolRefusalKind::Invalid
    );
    let good = piece("a.bin", work.attempt.incarnation, Some(hex(b"abc")));
    let answer = machine
        .client
        .pool_put_artifact(&good, b"abc".to_vec())
        .await
        .unwrap();
    assert_eq!(answer.artifact.unwrap().bytes, 3);
    // Another machine cannot write for it.
    let other = Scripted::join(&lab, support::registration("other")).await;
    assert_eq!(
        refusal(other.client.pool_put_artifact(&good, b"abc".to_vec()).await),
        PoolRefusalKind::NotCurrent
    );
    machine
        .report(work.attempt, support::success())
        .await
        .unwrap();
    // Once it ended, nothing more is taken.
    let late = piece("b.bin", work.attempt.incarnation, Some(hex(b"x")));
    assert_eq!(
        refusal(machine.client.pool_put_artifact(&late, b"x".to_vec()).await),
        PoolRefusalKind::NotCurrent
    );
    let list = lab.viewer.task_artifacts(id).await.unwrap();
    assert_eq!(list.artifacts.len(), 1);
    // A task that keeps no artifacts is refused its pieces.
    let id = lab.submit(&Program::default().task("plain")).await;
    let work = machine.next_work(SOON).await;
    assert_eq!(work.attempt.task, id);
    assert!(machine.start(work.attempt).await.unwrap().run);
    let piece = ArtifactPiece {
        task: work.attempt.task.0,
        generation: work.attempt.generation,
        machine: work.attempt.machine.0,
        incarnation: work.attempt.incarnation,
        name: "a.bin".into(),
        offset: 0,
        sha256: None,
    };
    assert_eq!(
        refusal(
            machine
                .client
                .pool_put_artifact(&piece, b"abc".to_vec())
                .await
        ),
        PoolRefusalKind::Invalid
    );
}

//! The ComfyUI adapter against a fake server answering as 0.49.2 does.

use super::*;
use axum::extract::{Path, Query};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const DONE: &str = "aaaaaaaa-1111-4111-8111-111111111111";
const FAILED: &str = "bbbbbbbb-2222-4222-8222-222222222222";
const RUNNING: &str = "cccccccc-3333-4333-8333-333333333333";
const WAITING: &str = "dddddddd-4444-4444-8444-444444444444";
const NEW: &str = "eeeeeeee-5555-4555-8555-555555555555";

fn tag() -> Value {
    json!({ "paapeos": { "by": "alice", "workflow": "portrait" } })
}

fn history() -> Value {
    json!({
        DONE: {
            "prompt": [3, DONE, {}, tag(), ["9"]],
            "outputs": {
                "9": { "images": [
                    { "filename": "out_00001_.png", "subfolder": "", "type": "output" },
                    { "filename": "preview.png", "subfolder": "", "type": "temp" }
                ] },
                "12": { "images": [ { "filename": "../../etc/passwd", "subfolder": "", "type": "output" } ] }
            },
            "status": { "status_str": "success", "completed": true, "messages": [
                ["execution_start", { "prompt_id": DONE, "timestamp": 1_800_000_000_000u64 }],
                ["execution_success", { "prompt_id": DONE, "timestamp": 1_800_000_009_000u64 }]
            ] },
            "meta": {}
        },
        FAILED: {
            "prompt": [4, FAILED, {}, {}, ["9"]],
            "outputs": {},
            "status": { "status_str": "error", "completed": false, "messages": [
                ["execution_start", { "timestamp": 1_800_000_010_000u64 }],
                ["execution_error", { "timestamp": 1_800_000_011_000u64, "exception_message": "CUDA out of memory\u{1b}[0m" }]
            ] }
        }
    })
}

#[derive(Default)]
struct Seen {
    submitted: Mutex<Vec<Value>>,
    views: Mutex<Vec<HashMap<String, String>>>,
}

async fn fake() -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let s = seen.clone();
    let v = seen.clone();
    let app = Router::new()
        .route(
            "/models/checkpoints",
            get(|| async { Json(json!(["sd15/v1-5.safetensors", "sdxl.safetensors"])) }),
        )
        .route(
            "/prompt",
            post(move |Json(body): Json<Value>| {
                let s = s.clone();
                async move {
                    if body["prompt"]["bad"].is_string() {
                        return (
                            StatusCode::BAD_REQUEST,
                            Json(json!({ "error": { "type": "prompt_outputs_failed_validation", "message": "Prompt outputs failed validation", "details": "" }, "node_errors": {} })),
                        )
                            .into_response();
                    }
                    s.submitted.lock().unwrap().push(body);
                    Json(json!({ "prompt_id": NEW, "number": 7, "node_errors": {} })).into_response()
                }
            }),
        )
        .route(
            "/queue",
            get(|| async {
                Json(json!({
                    "queue_running": [[5, RUNNING, {}, tag(), ["9"]]],
                    "queue_pending": [[9, "ffffffff-0000-4000-8000-000000000009", {}, {}, []], [6, WAITING, {}, tag(), ["9"]]]
                }))
            }),
        )
        .route("/history", get(|| async { Json(history()) }))
        .route(
            "/history/{id}",
            get(|Path(id): Path<String>| async move {
                let all = history();
                Json(match all.get(&id) {
                    Some(entry) => json!({ id: entry }),
                    None => json!({}),
                })
            }),
        )
        .route(
            "/view",
            get(move |Query(query): Query<HashMap<String, String>>| {
                let v = v.clone();
                async move {
                    v.views.lock().unwrap().push(query);
                    ([(header::CONTENT_TYPE, "image/png")], vec![0x89u8, b'P', b'N', b'G'])
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (url, seen)
}

#[tokio::test]
async fn models_and_a_submit_carry_the_tag() {
    let (url, seen) = fake().await;
    let comfy = ComfyUi::new(Client::new(), &url);
    assert_eq!(comfy.models().await.unwrap().len(), 2);
    let tag = JobTag {
        by: "alice".into(),
        workflow: "portrait".into(),
    };
    let id = comfy.submit(json!({ "6": {} }), &tag).await.unwrap();
    assert_eq!(id, NEW);
    let sent = seen.submitted.lock().unwrap()[0].clone();
    assert_eq!(sent["extra_data"]["paapeos"]["by"], "alice");
    assert_eq!(sent["client_id"], "paapeos");
    let error = comfy.submit(json!({ "bad": "x" }), &tag).await.unwrap_err();
    assert!(
        matches!(error, ProviderError::Invalid(ref m) if m.contains("failed validation")),
        "{error}"
    );
}

#[tokio::test]
async fn jobs_list_the_queue_in_order_then_the_history() {
    let (url, _) = fake().await;
    let jobs = ComfyUi::new(Client::new(), &url).jobs(10).await.unwrap();
    let states: Vec<(&str, JobState, Option<u32>)> = jobs
        .iter()
        .map(|j| (j.id.as_str(), j.state, j.position))
        .collect();
    assert_eq!(states[0], (RUNNING, JobState::Running, None));
    assert_eq!(states[1], (WAITING, JobState::Queued, Some(1)));
    assert_eq!(states[2].2, Some(2));
    let done = jobs.iter().find(|j| j.id == DONE).unwrap();
    assert_eq!(done.state, JobState::Succeeded);
    assert_eq!(
        done.images, 1,
        "a temp preview and an unsafe name are not results"
    );
    assert_eq!(done.tag.as_ref().unwrap().by, "alice");
    assert_eq!(done.finished_ms.unwrap() - done.started_ms.unwrap(), 9_000);
    let failed = jobs.iter().find(|j| j.id == FAILED).unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.error.as_deref(), Some("CUDA out of memory[0m"));
}

#[tokio::test]
async fn one_job_and_its_image_by_index_only() {
    let (url, seen) = fake().await;
    let comfy = ComfyUi::new(Client::new(), &url);
    assert_eq!(comfy.job(DONE).await.unwrap().state, JobState::Succeeded);
    assert_eq!(comfy.job(WAITING).await.unwrap().position, Some(1));
    assert!(matches!(
        comfy.job("../x").await,
        Err(ProviderError::NotFound(_))
    ));
    assert!(matches!(
        comfy.job("00000000-0000-4000-8000-000000000000").await,
        Err(ProviderError::NotFound(_))
    ));
    let image = comfy.image(DONE, 0).await.unwrap();
    assert_eq!(image.content_type, "image/png");
    let views = seen.views.lock().unwrap().clone();
    assert_eq!(views[0]["filename"], "out_00001_.png");
    assert_eq!(views[0]["type"], "output");
    assert!(matches!(
        comfy.image(DONE, 1).await,
        Err(ProviderError::NotFound(_))
    ));
}

/// A server whose job ends right after the first question about it.
async fn ending() -> String {
    let asked = Arc::new(Mutex::new(0u32));
    let first = move || {
        let mut asked = asked.lock().unwrap();
        *asked += 1;
        *asked == 1
    };
    let (queue, list, one) = (first.clone(), first.clone(), first);
    let entry = |running: bool| {
        Json(if running {
            json!({})
        } else {
            json!({ DONE: history()[DONE] })
        })
    };
    let app = Router::new()
        .route(
            "/queue",
            get(move || async move {
                let running = if queue() {
                    json!([[3, DONE, {}, tag(), ["9"]]])
                } else {
                    json!([])
                };
                Json(json!({ "queue_running": running, "queue_pending": [] }))
            }),
        )
        .route("/history", get(move || async move { entry(list()) }))
        .route("/history/{id}", get(move || async move { entry(one()) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    url
}

#[tokio::test]
async fn a_job_that_ends_meanwhile_is_found_and_listed_once() {
    let comfy = ComfyUi::new(Client::new(), &ending().await);
    assert_eq!(comfy.job(DONE).await.unwrap().state, JobState::Running);
    assert_eq!(comfy.job(DONE).await.unwrap().state, JobState::Succeeded);

    let comfy = ComfyUi::new(Client::new(), &ending().await);
    let jobs = comfy.jobs(10).await.unwrap();
    let states: Vec<(&str, JobState)> = jobs.iter().map(|j| (j.id.as_str(), j.state)).collect();
    assert_eq!(states, [(DONE, JobState::Succeeded)]);
}

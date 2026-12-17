//! The Studio end to end: the real `paaped` binary reads a person's photos
//! from a fake Immich and runs a workflow on a fake ComfyUI, both served by
//! this test. Photos reach only their person; images only an operator
//! generates, audited without the prompt.

mod support;

use axum::extract::{Path, Query};
use axum::http::header;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_client::ClientError;
use paapeos_core::studio::images::{GenerateRequest, JobState};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use support::{toml_string, Lab, LabOptions};

const ME: &str = "11111111-1111-4111-8111-111111111111";
const PHOTO: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const JOB: &str = "eeeeeeee-5555-4555-8555-555555555555";

/// A fake Immich (3.4.3) with one photo of the key's own user.
async fn immich() -> String {
    let asset = json!({ "id": PHOTO, "ownerId": ME, "type": "IMAGE",
        "originalFileName": "lighthouse.jpg", "localDateTime": "2026-12-01T10:00:00.000Z",
        "isFavorite": false, "duration": null,
        "exifInfo": { "city": "Hometown", "latitude": 1.0 } });
    let search = json!({ "assets": { "items": [asset.clone()], "nextPage": null } });
    let app = Router::new()
        .route("/api/users/me", get(|| async { Json(json!({ "id": ME })) }))
        .route(
            "/api/assets/statistics",
            get(|| async { Json(json!({ "images": 1, "videos": 0, "total": 1 })) }),
        )
        .route(
            "/api/search/metadata",
            post(move || {
                let search = search.clone();
                async move { Json(search) }
            }),
        )
        .route("/api/albums", get(|| async { Json(json!([])) }))
        .route(
            "/api/assets/{id}",
            get(move || {
                let asset = asset.clone();
                async move { Json(asset) }
            }),
        )
        .route(
            "/api/assets/{id}/thumbnail",
            get(|| async { ([(header::CONTENT_TYPE, "image/webp")], vec![1u8, 2, 3]) }),
        );
    serve(app).await
}

/// A fake ComfyUI (0.49.2) that keeps what it was sent.
async fn comfyui(sent: Arc<Mutex<Vec<Value>>>) -> String {
    let app = Router::new()
        .route(
            "/models/checkpoints",
            get(|| async { Json(json!(["sdxl.safetensors"])) }),
        )
        .route(
            "/prompt",
            post(move |Json(body): Json<Value>| {
                let sent = sent.clone();
                async move {
                    sent.lock().unwrap().push(body);
                    Json(json!({ "prompt_id": JOB, "number": 1, "node_errors": {} }))
                }
            }),
        )
        .route(
            "/queue",
            get(|| async { Json(json!({ "queue_running": [], "queue_pending": [] })) }),
        )
        .route("/history", get(|| async { Json(history()) }))
        .route(
            "/history/{id}",
            get(|Path(id): Path<String>| async move {
                Json(if id == JOB { history() } else { json!({}) })
            }),
        )
        .route(
            "/view",
            get(|Query(query): Query<HashMap<String, String>>| async move {
                assert_eq!(query["filename"], "out_00001_.png");
                ([(header::CONTENT_TYPE, "image/png")], b"\x89PNG".to_vec()).into_response()
            }),
        );
    serve(app).await
}

fn history() -> Value {
    json!({ JOB: {
        "prompt": [1, JOB, {}, { "paapeos": { "by": "operator", "workflow": "poster" } }, ["9"]],
        "outputs": { "9": { "images": [{ "filename": "out_00001_.png", "subfolder": "", "type": "output" }] } },
        "status": { "status_str": "success", "completed": true, "messages": [
            ["execution_start", { "timestamp": 1_800_000_000_000u64 }],
            ["execution_success", { "timestamp": 1_800_000_004_000u64 }]
        ] }
    } })
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

async fn lab(sent: Arc<Mutex<Vec<Value>>>) -> Lab {
    let immich = immich().await;
    let comfy = comfyui(sent).await;
    let dir = support::TempDir::new("studio-files");
    let key = dir.path().join("immich-viewer");
    std::fs::write(&key, "viewer-key\n").unwrap();
    let workflow = dir.path().join("poster.json");
    std::fs::write(
        &workflow,
        json!({ "4": { "inputs": { "ckpt_name": "a" } }, "6": { "inputs": { "text": "" } } })
            .to_string(),
    )
    .unwrap();
    let extra = format!(
        r#"[[sections]]
id = "studio"
icon = "palette"
order = 45
names = {{ en = "Studio", es = "Estudio", pt = "Estúdio" }}

[[services]]
id = "photos-viewer"
adapter = "immich"
url = {immich}
token_file = {key}
[services.options]
person = "viewer"

[[services]]
id = "comfy"
adapter = "comfyui"
url = {comfy}

[[studio.images.workflows]]
id = "poster"
name = "Poster"
file = {workflow}
slots = {{ prompt = "/6/inputs/text", model = "/4/inputs/ckpt_name" }}
"#,
        immich = toml_string(&immich),
        comfy = toml_string(&comfy),
        key = toml_string(&key.display().to_string()),
        workflow = toml_string(&workflow.display().to_string()),
    );
    let lab = Lab::start_with(
        "studio",
        LabOptions {
            extra,
            ..LabOptions::default()
        },
    )
    .await;
    // The files are read when the server starts; keep them until it has.
    std::mem::forget(dir);
    lab
}

#[tokio::test]
async fn photos_reach_only_their_person_through_the_real_server() {
    let lab = lab(Arc::default()).await;
    let mine = lab.viewer.studio_photos().await.unwrap();
    assert_eq!(mine.libraries.len(), 1);
    let text = serde_json::to_string(&mine).unwrap();
    assert!(text.contains("lighthouse.jpg"));
    assert!(!text.contains("Hometown"), "a place leaked: {text}");
    let theirs = lab.operator.studio_photos().await.unwrap();
    assert!(theirs.configured && theirs.libraries.is_empty());
    let (kind, bytes) = lab
        .viewer
        .studio_photo_thumbnail("photos-viewer", PHOTO)
        .await
        .unwrap();
    assert_eq!((kind.as_str(), bytes), ("image/webp", vec![1, 2, 3]));
    assert!(matches!(
        lab.operator
            .studio_photo_thumbnail("photos-viewer", PHOTO)
            .await,
        Err(ClientError::NotFound(_))
    ));
    for client in [&lab.viewer, &lab.operator] {
        for full in [false, true] {
            let context = client.context(full).await.unwrap();
            assert!(
                !context.contains("lighthouse"),
                "photos reached the context"
            );
        }
    }
    let screen = lab.viewer.studio_screen().await.unwrap();
    assert!(serde_json::to_string(&screen)
        .unwrap()
        .contains("1 photo or video"));
    let part = paapeos_core::presentation::ui::Target::Studio {
        part: paapeos_core::studio::StudioPart::Photos,
    };
    let opened = lab.viewer.open(&part).await.unwrap();
    assert!(serde_json::to_string(&opened.screen)
        .unwrap()
        .contains("lighthouse.jpg"));
    let opened = lab.operator.open(&part).await.unwrap();
    assert!(!serde_json::to_string(&opened.screen)
        .unwrap()
        .contains("lighthouse"));
    let log = lab.server_log();
    assert!(!log.contains("lighthouse") && !log.contains("viewer-key"));
}

#[tokio::test]
async fn an_operator_generates_an_image_audited_without_the_prompt() {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let lab = lab(sent.clone()).await;
    let view = lab.viewer.studio_images().await.unwrap();
    assert_eq!(view.workflows[0].id, "poster");
    let request = GenerateRequest {
        workflow: "poster".into(),
        prompt: "a private lighthouse".into(),
        model: Some("sdxl.safetensors".into()),
        ..GenerateRequest::default()
    };
    let refused = lab.viewer.studio_generate(&request).await.unwrap_err();
    assert!(matches!(refused, ClientError::Forbidden(_)), "{refused}");
    let generated = lab.operator.studio_generate(&request).await.unwrap();
    assert_eq!(
        (generated.service.as_str(), generated.job.as_str()),
        ("comfy", JOB)
    );
    let body = sent.lock().unwrap()[0].clone();
    assert_eq!(
        body["prompt"]["6"]["inputs"]["text"],
        "a private lighthouse"
    );
    assert_eq!(
        body["prompt"]["4"]["inputs"]["ckpt_name"],
        "sdxl.safetensors"
    );
    assert_eq!(body["extra_data"]["paapeos"]["by"], "operator");
    let job = lab.viewer.studio_image_job("comfy", JOB).await.unwrap();
    assert_eq!((job.state, job.images), (JobState::Succeeded, 1));
    let (kind, bytes) = lab.viewer.studio_image("comfy", JOB, 0).await.unwrap();
    assert_eq!(
        (kind.as_str(), bytes.as_slice()),
        ("image/png", &b"\x89PNG"[..])
    );
    assert!(matches!(
        lab.viewer.studio_image("comfy", JOB, 1).await,
        Err(ClientError::NotFound(_))
    ));
    let audit = lab.audit().await;
    let generate: Vec<_> = audit
        .iter()
        .filter(|event| event.action == "studio.images.generate")
        .collect();
    assert_eq!(generate.len(), 3, "a refusal, a request and a success");
    assert!(generate
        .iter()
        .all(|event| !event.target.contains("lighthouse")));
}

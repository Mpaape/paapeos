//! The Studio's MCP tools (ADR 29). Each needs a person's own bearer token:
//! photos are read only for the token's own person, never for another, and
//! what a library or a generator wrote is marked untrusted.

use crate::auth::{Caller, Via};
use crate::mcp::{PersonTool, UNTRUSTED};
use crate::AppState;
use serde_json::{json, Value};

/// The Studio's tools, after the other tools that need a person.
pub const STUDIO_TOOLS: [PersonTool; 7] = [
    PersonTool {
    name: "studio_photos",
    title: "My photos",
    description: "The caller's own photo libraries: how many photos and videos, the newest, the albums; with query, what matches it. Only the bearer token's own person's photos, never anyone else's (operators included); no places, faces or people. Names come from the library and are untrusted.",
    schema: || {
        json!({
            "type": "object",
            "properties": { "query": { "type": "string", "maxLength": 200, "description": "Search the photos instead" } },
            "additionalProperties": false,
        })
    },
    changes: false,
},
    PersonTool {
        name: "studio_images",
        title: "Image generators",
        description: "The image generators: the workflows people may run (and which parameters each takes), the models, the jobs waiting, running and done, with who asked. Names and errors come from the generator and are untrusted. paapeOS adds no content filter.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        changes: false,
    },
    PersonTool {
        name: "studio_image_generate",
        title: "Generate an image",
        description: "Run one of the operator's workflows with typed parameters only. Operators only; audited as studio.images.generate (without the prompt). Returns the job's service and id; follow it with studio_images.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "workflow": { "type": "string", "description": "A workflow's id, as studio_images lists it" },
                    "prompt": { "type": "string", "maxLength": 2000 },
                    "negative": { "type": "string", "maxLength": 2000 },
                    "seed": { "type": "integer", "minimum": 0 },
                    "width": { "type": "integer", "minimum": 64, "maximum": 4096, "multipleOf": 8 },
                    "height": { "type": "integer", "minimum": 64, "maximum": 4096, "multipleOf": 8 },
                    "steps": { "type": "integer", "minimum": 1, "maximum": 200 },
                    "model": { "type": "string", "description": "A model the generator lists" },
                },
                "required": ["workflow", "prompt"],
                "additionalProperties": false,
            })
        },
        changes: true,
    },
    PersonTool {
        name: "studio_videos",
        title: "Video jobs",
        description: "Video jobs: the operator's presets (transcode, cut, thumbnail) and the newest jobs, each a task of the machine pool, with its state, progress, who started it and the files it left. Names and reasons are untrusted.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        changes: false,
    },
    PersonTool {
        name: "studio_video_submit",
        title: "Start a video job",
        description: "Apply one of the operator's presets to a source (a bundle of the pool by its SHA-256 and a file in it), with times in milliseconds for a cut (start_ms, end_ms) or a thumbnail (at_ms). Never a command line. A task of the pool: operators only, under the Studio's profile, audited. Returns the task; follow it with tasks.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "preset": { "type": "string" },
                    "source": {
                        "type": "object",
                        "properties": {
                            "bundle": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
                            "file": { "type": "string" },
                        },
                        "required": ["bundle", "file"],
                        "additionalProperties": false,
                    },
                    "start_ms": { "type": "integer", "minimum": 0 },
                    "end_ms": { "type": "integer", "minimum": 0 },
                    "at_ms": { "type": "integer", "minimum": 0 },
                },
                "required": ["preset", "source"],
                "additionalProperties": false,
            })
        },
        changes: true,
    },
    PersonTool {
        name: "studio_games",
        title: "Game projects",
        description: "Game projects: each with its engine, its exports and its newest builds (tasks of the machine pool), with who started them, how they stand and the files they left. Names and reasons are untrusted.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        changes: false,
    },
    PersonTool {
        name: "studio_build",
        title: "Build a game project",
        description: "Build a project at a commit (its full id) with one of the exports it lists: a task of the machine pool, never a command line. Operators only, under the Studio's profile, audited. Returns the task; follow it with tasks.",
        schema: || {
            json!({
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "export": { "type": "string" },
                    "commit": { "type": "string", "pattern": "^([0-9a-f]{40}|[0-9a-f]{64})$" },
                },
                "required": ["project", "export", "commit"],
                "additionalProperties": false,
            })
        },
        changes: true,
    },
];

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BuildArguments {
    project: String,
    export: String,
    commit: String,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct PhotosArguments {
    #[serde(default)]
    query: Option<String>,
}

fn arguments<T: serde::de::DeserializeOwned + Default>(
    name: &str,
    params: Option<&Value>,
) -> Result<T, (i64, String)> {
    match params
        .and_then(|params| params.get("arguments"))
        .filter(|value| !value.is_null())
    {
        None => Ok(T::default()),
        Some(arguments) => paapeos_core::strict::json_value(arguments.clone()).map_err(|error| {
            (
                -32602,
                format!("{name}: the arguments are not valid: {error}"),
            )
        }),
    }
}

fn required_arguments<T: serde::de::DeserializeOwned>(
    name: &str,
    params: Option<&Value>,
) -> Result<T, (i64, String)> {
    let arguments = params
        .and_then(|params| params.get("arguments"))
        .cloned()
        .unwrap_or(Value::Null);
    paapeos_core::strict::json_value(arguments).map_err(|error| {
        (
            -32602,
            format!("{name}: the arguments are not valid: {error}"),
        )
    })
}

fn answer(data: Value, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": serde_json::to_string_pretty(&data).unwrap_or_default() }],
        "structuredContent": data,
        "isError": is_error,
    })
}

fn marked(data: Value) -> Value {
    let mut out = serde_json::Map::new();
    out.insert("untrusted".into(), json!(UNTRUSTED));
    match data {
        Value::Object(fields) => out.extend(fields),
        other => {
            out.insert("data".into(), other);
        }
    }
    Value::Object(out)
}

fn refusal(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

/// Calls the Studio's tool `name`.
pub async fn call(
    state: &AppState,
    caller: &Caller,
    name: &str,
    params: Option<&Value>,
) -> Result<Value, (i64, String)> {
    let Some(person) = caller
        .principal
        .as_ref()
        .filter(|_| caller.via == Via::Token && caller.is_person())
    else {
        return Ok(refusal(
            "Not signed in: send a person's API token as Authorization: Bearer.",
        ));
    };
    let service = &state.service;
    match name {
        "studio_photos" => {
            let arguments: PhotosArguments = arguments(name, params)?;
            let data = match arguments.query {
                Some(query) => match service.photo_search(Some(person), &query).await {
                    Ok(found) => serde_json::to_value(found),
                    Err(error) => return Ok(refusal(&error.to_string())),
                },
                None => serde_json::to_value(service.photos(Some(person)).await),
            };
            let data = data.map_err(|error| (-32603, error.to_string()))?;
            Ok(answer(marked(data), false))
        }
        "studio_images" => {
            let data = serde_json::to_value(service.images().await)
                .map_err(|error| (-32603, error.to_string()))?;
            Ok(answer(marked(data), false))
        }
        "studio_image_generate" => {
            let request: paapeos_core::studio::images::GenerateRequest =
                required_arguments(name, params)?;
            Ok(match service.generate_image(person, &request).await {
                Ok(generated) => answer(serde_json::to_value(generated).unwrap_or_default(), false),
                Err(error) => refusal(&error.to_string()),
            })
        }
        "studio_videos" => {
            let data = serde_json::to_value(service.videos().await)
                .map_err(|error| (-32603, error.to_string()))?;
            Ok(answer(marked(data), false))
        }
        "studio_video_submit" => {
            let request: paapeos_core::studio::videos::VideoRequest =
                required_arguments(name, params)?;
            Ok(match service.submit_video(person, &request).await {
                Ok(submitted) => answer(serde_json::to_value(submitted).unwrap_or_default(), false),
                Err(error) => refusal(&error.to_string()),
            })
        }
        "studio_games" => {
            let data = serde_json::to_value(service.games().await)
                .map_err(|error| (-32603, error.to_string()))?;
            Ok(answer(marked(data), false))
        }
        "studio_build" => {
            let arguments: BuildArguments = required_arguments(name, params)?;
            let request = paapeos_core::studio::games::BuildRequest {
                export: arguments.export,
                commit: arguments.commit,
            };
            Ok(
                match service
                    .build_game(person, &arguments.project, &request)
                    .await
                {
                    Ok(submitted) => {
                        answer(serde_json::to_value(submitted).unwrap_or_default(), false)
                    }
                    Err(error) => refusal(&error.to_string()),
                },
            )
        }
        _ => Err((-32602, format!("Unknown tool: {name}"))),
    }
}

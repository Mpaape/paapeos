//! The Studio's MCP tools (ADR 29). Each needs a person's own bearer token:
//! photos are read only for the token's own person, never for another, and
//! what a library or a generator wrote is marked untrusted.

use crate::auth::{Caller, Via};
use crate::mcp::{PersonTool, UNTRUSTED};
use crate::AppState;
use serde_json::{json, Value};

/// The Studio's tools, after the other tools that need a person.
pub const STUDIO_TOOLS: [PersonTool; 1] = [PersonTool {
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
}];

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
        _ => Err((-32602, format!("Unknown tool: {name}"))),
    }
}

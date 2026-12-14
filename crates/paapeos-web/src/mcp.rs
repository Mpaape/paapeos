//! Model Context Protocol server: lets an AI agent read the lab through
//! tools. Every tool is one use case, read-only, with no arguments.

use crate::{routes, AppState};
use serde_json::{json, Value};

/// Protocol revisions this server speaks, newest first.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
}

const fn tool(name: &'static str, title: &'static str, description: &'static str) -> Tool {
    Tool {
        name,
        title,
        description,
    }
}

pub const TOOLS: [Tool; 16] = [
    tool(
        "lab_context",
        "Lab context",
        "Start here. One Markdown document: the owner's rules and notes, then the live state of every module.",
    ),
    tool(
        "overview",
        "Overview",
        "Overall health and the list of what needs attention right now.",
    ),
    tool(
        "apps",
        "Apps",
        "Every web app with its URL and whether it answers.",
    ),
    tool(
        "agents",
        "Agents",
        "The AI agents running in the lab, each with its workload and health.",
    ),
    tool(
        "infra",
        "Infrastructure",
        "Machines with CPU, memory and disk; cluster nodes; workloads with ready and desired replicas.",
    ),
    tool(
        "storage",
        "Storage",
        "Filesystems with free space and replicated volumes with their health.",
    ),
    tool(
        "network",
        "Network",
        "Each DNS server and how it resolves every name that matters.",
    ),
    tool(
        "monitoring",
        "Monitoring",
        "Alerts firing now and every health check.",
    ),
    tool(
        "media",
        "Media",
        "Media libraries with their size and what is playing.",
    ),
    tool("code", "Code", "Repositories on the code host."),
    tool(
        "machine_learning",
        "Machine learning",
        "Models served and published.",
    ),
    tool(
        "vault",
        "Vault",
        "Whether the password vault answers. Never returns secrets.",
    ),
    tool(
        "services",
        "Service map",
        "Every registered service: its adapter, what it provides, the modules it feeds, where it runs and whether it answers.",
    ),
    tool(
        "inventory",
        "Inventory",
        "The machines and devices of the lab as the owner declared them: address, role, OS, hardware, what runs there and how to reach each.",
    ),
    tool(
        "adapters",
        "Adapters",
        "The kinds of service that can be registered, with the options each accepts.",
    ),
    tool(
        "routes",
        "Route catalog",
        "Every HTTP route this server answers, with what it returns.",
    ),
];

pub fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handles one JSON-RPC message. A notification gets no answer.
pub async fn handle(state: &AppState, message: &Value) -> Option<Value> {
    let id = match message.get("id") {
        Some(id) if !id.is_null() => id.clone(),
        _ => return None,
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        return Some(failure(id, -32600, "Invalid request"));
    };
    let params = message.get("params");
    let outcome = match method {
        "initialize" => Ok(initialize(state, params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(list_tools()),
        "tools/call" => call_tool(state, params).await,
        _ => Err((-32601, format!("Method not found: {method}"))),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => failure(id, code, &message),
    })
}

fn initialize(state: &AppState, params: Option<&Value>) -> Value {
    let requested = params
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::as_str);
    let version = PROTOCOL_VERSIONS
        .iter()
        .copied()
        .find(|supported| Some(*supported) == requested)
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "paapeos",
            "title": state.config.server.title,
            "version": state.version,
        },
        "instructions": "Read-only view of a homelab. Call lab_context first: it holds the owner's rules and the live state. The other tools return one module each as JSON, where every section is ready, not_configured or failed.",
    })
}

fn list_tools() -> Value {
    let tools: Vec<Value> = TOOLS
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "title": tool.title,
                "description": tool.description,
                "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false },
                "annotations": { "readOnlyHint": true, "openWorldHint": false },
            })
        })
        .collect();
    json!({ "tools": tools })
}

async fn call_tool(state: &AppState, params: Option<&Value>) -> Result<Value, (i64, String)> {
    let Some(name) = params
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
    else {
        return Err((-32602, "Missing tool name".to_string()));
    };
    let service = &state.service;
    let data = match name {
        "lab_context" => {
            let text = state.context_document().await;
            return Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": false }));
        }
        "overview" => serde_json::to_value(service.overview().await),
        "apps" => serde_json::to_value(service.apps().await),
        "agents" => serde_json::to_value(service.agents().await),
        "infra" => serde_json::to_value(service.infra().await),
        "storage" => serde_json::to_value(service.storage().await),
        "network" => serde_json::to_value(service.network().await),
        "monitoring" => serde_json::to_value(service.monitoring().await),
        "media" => serde_json::to_value(service.media().await),
        "code" => serde_json::to_value(service.code().await),
        "machine_learning" => serde_json::to_value(service.machine_learning().await),
        "vault" => serde_json::to_value(service.vault().await),
        "services" => serde_json::to_value(service.services().await)
            .map(|services| json!({ "services": services })),
        "inventory" => serde_json::to_value(&state.config.inventory)
            .map(|inventory| json!({ "inventory": inventory })),
        "adapters" => {
            serde_json::to_value(&state.adapters).map(|adapters| json!({ "adapters": adapters }))
        }
        "routes" => Ok(json!({ "routes": routes::as_json() })),
        _ => return Err((-32602, format!("Unknown tool: {name}"))),
    };
    let data = data.map_err(|error| (-32603, format!("Could not encode the answer: {error}")))?;
    let text = serde_json::to_string_pretty(&data).unwrap_or_default();
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": data,
        "isError": false,
    }))
}

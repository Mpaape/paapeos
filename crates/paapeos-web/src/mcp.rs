//! Model Context Protocol server: lets an AI agent read the lab through
//! tools, and act on it through one tool. Every read tool is one use case,
//! with no arguments. The action tool, `restart_workload`, is marked
//! destructive, needs an operator's bearer token and is audited.

use crate::auth::{Caller, Via};
use crate::controllers::actions::RestartRequest;
use crate::{routes, AppState};
use paapeos_core::api::pool::{MachineList, TaskList};
use paapeos_core::model::AuditOutcome;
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

pub const TOOLS: [Tool; 18] = [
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
        "Models served and published, and what each hub is downloading.",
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
    tool(
        "pool_machines",
        "Machine pool",
        "Machines that joined the pool to run tasks: architecture, OS, connectivity, live load and free capacity. {\"enabled\": false} when the pool is off.",
    ),
    tool(
        "tasks",
        "Tasks",
        "Tasks of the machine pool, newest first (at most 100): state, machine, why one waits. Sensitive values are never shown. {\"enabled\": false} when the pool is off.",
    ),
];

/// The one tool that changes something.
pub const RESTART_TOOL: &str = "restart_workload";

fn restart_tool() -> Value {
    json!({
        "name": RESTART_TOOL,
        "title": "Restart a workload",
        "description": "Rolling restart of a cluster workload: every replica is replaced, one at a time. Needs an operator token; only namespaces the owner allowed; every call is audited. Returns the audit event.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "namespace": { "type": "string", "description": "The workload's namespace" },
                "kind": { "type": "string", "enum": ["Deployment", "StatefulSet", "DaemonSet"] },
                "name": { "type": "string", "description": "The workload's name" },
            },
            "required": ["namespace", "kind", "name"],
            "additionalProperties": false,
        },
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": true,
            "idempotentHint": false,
            "openWorldHint": false,
        },
    })
}

fn tool_error(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}

pub fn failure(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handles one JSON-RPC message. A notification gets no answer.
pub async fn handle(state: &AppState, caller: &Caller, message: &Value) -> Option<Value> {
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
        "tools/call" => call_tool(state, caller, params).await,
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
            "title": state.server.title,
            "version": state.version,
        },
        "instructions": "A view of a homelab. Call lab_context first: it holds the owner's rules and the live state. The read tools return one module each as JSON, where every section is ready, not_configured or failed. restart_workload changes the lab: use it only when the owner asked, with an operator token; every call is audited.",
    })
}

fn list_tools() -> Value {
    let mut tools: Vec<Value> = TOOLS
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
    tools.push(restart_tool());
    json!({ "tools": tools })
}

async fn call_tool(
    state: &AppState,
    caller: &Caller,
    params: Option<&Value>,
) -> Result<Value, (i64, String)> {
    let Some(name) = params
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
    else {
        return Err((-32602, "Missing tool name".to_string()));
    };
    if name == RESTART_TOOL {
        return restart(state, caller, params).await;
    }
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
        "pool_machines" => match state.pool() {
            Some(pool) => match pool.machines().await {
                Ok(machines) => serde_json::to_value(machines),
                Err(error) => return Ok(tool_error(&error.to_string())),
            },
            None => serde_json::to_value(MachineList {
                enabled: false,
                machines: Vec::new(),
            }),
        },
        "tasks" => match state.pool() {
            Some(pool) => match pool.tasks(false, None, 100).await {
                Ok(tasks) => serde_json::to_value(tasks),
                Err(error) => return Ok(tool_error(&error.to_string())),
            },
            None => serde_json::to_value(TaskList {
                enabled: false,
                tasks: Vec::new(),
                next: None,
            }),
        },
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

/// `restart_workload`: only with a bearer token (a browser session cannot
/// prove the call is not forged); the use case checks the role and audits.
async fn restart(
    state: &AppState,
    caller: &Caller,
    params: Option<&Value>,
) -> Result<Value, (i64, String)> {
    let arguments = params
        .and_then(|params| params.get("arguments"))
        .cloned()
        .unwrap_or(Value::Null);
    let request: RestartRequest = serde_json::from_value(arguments).map_err(|error| {
        (
            -32602,
            format!("restart_workload takes namespace, kind and name: {error}"),
        )
    })?;
    let (kind, workload) = request.parts().map_err(|error| (-32602, error))?;
    let Some(principal) = caller
        .principal
        .as_ref()
        .filter(|_| caller.via == Via::Token)
    else {
        return Ok(tool_error(
            "Not signed in: send an operator's API token as Authorization: Bearer.",
        ));
    };
    match state.service.restart(principal, kind, workload).await {
        Ok(event) => {
            let data = serde_json::to_value(&event).unwrap_or(Value::Null);
            Ok(json!({
                "content": [{ "type": "text", "text": serde_json::to_string_pretty(&data).unwrap_or_default() }],
                "structuredContent": data,
                "isError": event.outcome != AuditOutcome::Succeeded,
            }))
        }
        Err(error) => Ok(tool_error(&error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFERENCE: &str = include_str!("../../../docs/reference/mcp.md");

    #[test]
    fn the_mcp_reference_lists_every_tool() {
        for name in TOOLS.iter().map(|tool| tool.name).chain([RESTART_TOOL]) {
            let row = format!("| `{name}` |");
            assert!(
                REFERENCE.contains(&row),
                "docs/reference/mcp.md has no row for the tool {name}"
            );
        }
    }

    #[test]
    fn the_mcp_reference_names_every_protocol_version() {
        for version in PROTOCOL_VERSIONS {
            assert!(
                REFERENCE.contains(version),
                "docs/reference/mcp.md does not name protocol {version}"
            );
        }
    }
}

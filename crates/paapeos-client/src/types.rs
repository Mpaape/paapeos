//! Answers of the API that have no type in `paapeos-core`.

use paapeos_core::model::AuditEvent;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `GET /api/v1/version`: the server's version, the contract's major
/// version, the oldest client it serves in full and its features (ADR 21).
pub use paapeos_core::contract::ApiVersion as Version;

/// `GET /api/v1/whoami`: who the server thinks the caller is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhoAmI {
    /// The access mode: `open` or `token`.
    pub mode: String,
    /// Whether the caller proved who they are.
    pub signed_in: bool,
    /// The token's or session's name.
    pub name: Option<String>,
    /// `member`, `viewer` or `operator`.
    pub role: Option<String>,
    /// What kind of caller: `person`, `agent`, `client`, `machine` or
    /// `app` (ADR 22); absent from a server before 0.10.
    #[serde(default)]
    pub kind: Option<String>,
    /// How the caller proved it: `token`, `session` or `nothing`.
    #[serde(default)]
    pub via: Option<String>,
    /// Whether the server takes a name and a password (ADR 89); `false`
    /// from a server older than that.
    #[serde(default)]
    pub password: bool,
}

/// One entry of the route catalog (`GET /api/v1/routes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteInfo {
    /// `GET` or `POST`.
    pub method: String,
    /// The path, with `{placeholders}`.
    pub path: String,
    /// `page`, `api`, `mcp` or `system`.
    pub kind: String,
    /// `public`, `read` or `act`.
    pub access: String,
    /// One sentence on what it returns.
    pub summary: String,
}

/// One tool of the MCP endpoint (`tools/list`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolInfo {
    /// The name to call it by.
    pub name: String,
    /// A human title.
    #[serde(default)]
    pub title: Option<String>,
    /// What it does.
    #[serde(default)]
    pub description: String,
    /// The JSON schema of its arguments.
    #[serde(default, rename = "inputSchema")]
    pub input_schema: Value,
    /// Hints such as `readOnlyHint` and `destructiveHint`.
    #[serde(default)]
    pub annotations: Value,
}

impl ToolInfo {
    /// Whether the server marks the tool as changing something.
    #[must_use]
    pub fn is_destructive(&self) -> bool {
        self.annotations
            .get("destructiveHint")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }
}

/// What an MCP tool returned (`tools/call`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolResult {
    /// The text parts of the answer, joined.
    pub text: String,
    /// The answer as data, when the tool gives one.
    pub structured: Option<Value>,
    /// Whether the tool reports a failure (a refused or failed action).
    pub is_error: bool,
}

/// What a restart request ended as (`POST /api/v1/actions/restart`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartOutcome {
    /// The HTTP status: 200 done, 202 requested, 403 refused, 502 failed.
    pub status: u16,
    /// The audit event the server recorded.
    pub event: AuditEvent,
}

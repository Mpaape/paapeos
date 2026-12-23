//! What can go wrong when talking to a paapeOS server.

use paapeos_core::api::apps::AppRefusal;
use paapeos_core::api::pool::{PoolRefusal, PoolRefusalKind};

/// An error from [`Client`](crate::Client).
///
/// Messages never include the token, and name the path rather than the full
/// URL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    /// The configuration cannot make a client: a bad server address, an
    /// unreadable or invalid CA file, a token that cannot go in a header.
    #[error("invalid client configuration: {0}")]
    Config(String),
    /// The server could not be reached: connection refused, DNS, TLS.
    #[error("cannot reach the server: {0}")]
    Unreachable(String),
    /// The server took longer than the configured time limit.
    #[error("the server did not answer in time ({0})")]
    Timeout(String),
    /// HTTP 401: no token, or a token the server does not accept.
    #[error("not signed in: {0}")]
    Unauthorized(String),
    /// HTTP 403: signed in, but not allowed.
    #[error("not allowed: {0}")]
    Forbidden(String),
    /// HTTP 404: no such route, module or service.
    #[error("not found: {0}")]
    NotFound(String),
    /// Any other status that is not a success.
    #[error("the server answered HTTP {status}: {message}")]
    Status {
        /// The HTTP status code.
        status: u16,
        /// The server's `error` field, or the path.
        message: String,
    },
    /// The answer is not what this client expects (a newer or older server).
    #[error("unexpected answer from {path}: {message}")]
    Decode {
        /// The path that was asked.
        path: String,
        /// What did not match.
        message: String,
    },
    /// Letting a device in was refused, with a word a client can act on and
    /// the server's reason.
    #[error("refused: {message}")]
    Device {
        /// The HTTP status code.
        status: u16,
        /// The word.
        code: paapeos_core::session::DeviceRefusal,
        /// The server's reason.
        message: String,
    },
    /// The pool refused the call, and said why as a word a client can act
    /// on (an attempt that is no longer current, an older start of the
    /// agent, a policy...). See [`ClientError::refusal`].
    #[error("refused ({}): {}", refusal_slug(refusal.kind), refusal.message)]
    Refused {
        /// The HTTP status code.
        status: u16,
        /// The server's refusal.
        refusal: PoolRefusal,
    },
    /// A call about apps, sections, events or notifications was refused,
    /// with a word a client can act on and the field at fault.
    #[error("refused ({}): {}", refusal.kind.slug(), refusal.message)]
    AppRefused {
        /// The HTTP status code.
        status: u16,
        /// The server's refusal.
        refusal: AppRefusal,
    },
    /// A call about the communications layer was refused, with a word a
    /// client can act on.
    #[error("refused ({:?}): {}", refusal.kind, refusal.message)]
    CommsRefused {
        /// The HTTP status code.
        status: u16,
        /// The server's refusal.
        refusal: paapeos_core::api::comms::CommsRefusal,
    },
    /// The action catalog refused the call, with its error envelope
    /// (`kind`, `message`, `hint`, `retry_after`, `needs`, `docs`).
    #[error("{}: {}", body.kind.slug(), body.message)]
    Action {
        /// The HTTP status code.
        status: u16,
        /// The envelope.
        body: Box<paapeos_core::api::actions::ErrorBody>,
    },
    /// The server speaks another major version of the contract, serves
    /// only newer clients, or lacks a feature this call needs (ADR 21).
    /// Upgrade the client, or the server, as the reason says.
    #[error("incompatible with the server: {reason}")]
    Incompatible {
        /// The server's version, as it announced it.
        server: String,
        /// What does not match, as a sentence.
        reason: String,
    },
    /// The MCP endpoint answered with a JSON-RPC error.
    #[error("MCP error {code}: {message}")]
    Mcp {
        /// The JSON-RPC error code.
        code: i64,
        /// The server's message.
        message: String,
    },
}

impl ClientError {
    /// A short, stable name for the kind of error, for `--json` output and
    /// exit codes: `config`, `unreachable`, `timeout`, `unauthorized`,
    /// `forbidden`, `not_found`, `status`, `decode`, `refused`,
    /// `incompatible` or `mcp`.
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            ClientError::Config(_) => "config",
            ClientError::Unreachable(_) => "unreachable",
            ClientError::Timeout(_) => "timeout",
            ClientError::Unauthorized(_) => "unauthorized",
            ClientError::Forbidden(_) => "forbidden",
            ClientError::NotFound(_) => "not_found",
            ClientError::Device { status: 403, .. } => "forbidden",
            ClientError::Device { status: 404, .. } => "not_found",
            ClientError::Status { .. } | ClientError::Device { .. } => "status",
            ClientError::Decode { .. } => "decode",
            ClientError::Refused { .. }
            | ClientError::AppRefused { .. }
            | ClientError::CommsRefused { .. } => "refused",
            ClientError::Action { .. } => "action",
            ClientError::Incompatible { .. } => "incompatible",
            ClientError::Mcp { .. } => "mcp",
        }
    }

    /// Whether the connection failed only because nobody this client trusts
    /// signed the server's certificate, which trusting its authority
    /// ([`ClientConfig::extra_ca_pem`](crate::ClientConfig::extra_ca_pem))
    /// repairs. A certificate that expired, or is for another name, does not
    /// count. Nor does a signature that does not match: an authority made
    /// again under the same name gives it, but so does a server that does
    /// not hold its certificate's key, where trusting more repairs nothing.
    #[must_use]
    pub fn untrusted_authority(&self) -> bool {
        // The TLS library's own words are all the HTTP client passes on.
        matches!(self, ClientError::Unreachable(reason)
            if reason.ends_with("invalid peer certificate: UnknownIssuer"))
    }

    /// The action catalog's error envelope, when the call was one of its.
    #[must_use]
    pub fn envelope(&self) -> Option<&paapeos_core::api::actions::ErrorBody> {
        match self {
            ClientError::Action { body, .. } => Some(body),
            _ => None,
        }
    }

    /// Why the pool refused the call, when it did.
    #[must_use]
    pub fn refusal(&self) -> Option<PoolRefusalKind> {
        match self {
            ClientError::Refused { refusal, .. } => Some(refusal.kind),
            _ => None,
        }
    }

    /// The error for a status that is not a success, with the server's
    /// message when its body carried one. A body that is a pool refusal
    /// (`{"kind": ..., "message": ...}`) gives [`ClientError::Refused`]
    /// whatever the status, because its kind says more than the status.
    pub(crate) fn from_status(status: u16, path: &str, body: &str) -> ClientError {
        let about_actions = path.contains("api/v1/operations/")
            || (path.contains("api/v1/actions") && !path.ends_with("actions/restart"));
        if about_actions {
            if let Ok(body) = serde_json::from_str::<paapeos_core::api::actions::ErrorBody>(body) {
                return ClientError::Action {
                    status,
                    body: Box::new(body),
                };
            }
        }
        if path.contains("api/v1/device/") {
            if let Ok(refusal) =
                serde_json::from_str::<paapeos_core::session::DeviceRefusalBody>(body)
            {
                return ClientError::Device {
                    status,
                    code: refusal.error,
                    message: if refusal.error_description.is_empty() {
                        refusal.error.slug().to_string()
                    } else {
                        refusal.error_description
                    },
                };
            }
        }
        if path.contains("/comms/") {
            if let Ok(refusal) =
                serde_json::from_str::<paapeos_core::api::comms::CommsRefusal>(body)
            {
                return ClientError::CommsRefused { status, refusal };
            }
        }
        if path.contains("/messages") {
            if let Ok(refusal) =
                serde_json::from_str::<paapeos_core::messages::MessagesRefusal>(body)
            {
                return ClientError::Status {
                    status,
                    message: refusal.message,
                };
            }
        }
        if path.contains("/files") {
            if let Ok(refusal) = serde_json::from_str::<paapeos_core::files::FilesRefusal>(body) {
                return match status {
                    404 => ClientError::NotFound(refusal.message),
                    _ => ClientError::Status {
                        status,
                        message: refusal.message,
                    },
                };
            }
        }
        if path.contains("/study") {
            if let Ok(refusal) = serde_json::from_str::<paapeos_core::study::StudyRefusal>(body) {
                return ClientError::Status {
                    status,
                    message: refusal.message,
                };
            }
        }
        let about_apps = ["/apps/", "/apps?", "/sections", "/events", "/notifications"]
            .iter()
            .any(|part| path.contains(part));
        if about_apps {
            if let Ok(refusal) = serde_json::from_str::<AppRefusal>(body) {
                return ClientError::AppRefused { status, refusal };
            }
        }
        if let Ok(refusal) = serde_json::from_str::<PoolRefusal>(body) {
            return ClientError::Refused { status, refusal };
        }
        let message = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|value| {
                value
                    .get("error")
                    .and_then(|error| error.as_str().map(str::to_string))
            })
            .unwrap_or_else(|| path.to_string());
        match status {
            401 => ClientError::Unauthorized(message),
            403 => ClientError::Forbidden(message),
            404 => ClientError::NotFound(message),
            408 | 504 => ClientError::Timeout(message),
            _ => ClientError::Status { status, message },
        }
    }
}

/// A refusal's kind as the API names it (`not_current`...).
fn refusal_slug(kind: PoolRefusalKind) -> String {
    serde_json::to_value(kind)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_status_takes_the_server_message_when_there_is_one() {
        let error = ClientError::from_status(401, "/api/v1/whoami", r#"{"error":"sign in"}"#);
        assert_eq!(error, ClientError::Unauthorized("sign in".into()));
        let error = ClientError::from_status(404, "/api/v1/history/x", "");
        assert_eq!(error, ClientError::NotFound("/api/v1/history/x".into()));
        let error = ClientError::from_status(500, "/x", "oops");
        assert_eq!(error.kind(), "status");
    }

    // The words themselves are held to a real TLS server in
    // crates/paapeos-android/tests/house_authority.rs.
    #[test]
    fn only_an_unknown_signer_is_an_untrusted_authority() {
        let failed = |why: &str| ClientError::Unreachable(format!("connection failed: {why}"));
        assert!(failed("invalid peer certificate: UnknownIssuer").untrusted_authority());
        assert!(!failed("invalid peer certificate: BadSignature").untrusted_authority());
        assert!(!failed("invalid peer certificate: NotValidForName").untrusted_authority());
        assert!(!failed("connection refused").untrusted_authority());
        assert!(!ClientError::Timeout("/UnknownIssuer".into()).untrusted_authority());
    }

    #[test]
    fn a_pool_refusal_keeps_its_kind_whatever_the_status() {
        let body = r#"{"kind": "not_current", "message": "attempt 3/1 is not current"}"#;
        let error = ClientError::from_status(409, "/api/v1/pool/attempts/report", body);
        assert_eq!(error.kind(), "refused");
        assert_eq!(error.refusal(), Some(PoolRefusalKind::NotCurrent));
        assert_eq!(
            error.to_string(),
            "refused (not_current): attempt 3/1 is not current"
        );
        let newer = ClientError::from_status(429, "/x", r#"{"kind": "slow_down", "message": "m"}"#);
        assert_eq!(newer.refusal(), Some(PoolRefusalKind::Unknown));
        assert_eq!(ClientError::Unauthorized("x".into()).refusal(), None);
    }

    #[test]
    fn a_refusal_of_the_catalog_keeps_its_envelope() {
        let body = r#"{"kind": "too_many", "message": "slow down", "hint": "wait", "retry_after": 30, "error": "slow down"}"#;
        let error = ClientError::from_status(429, "api/v1/actions/restart_workload", body);
        let envelope = error.envelope().expect("an envelope");
        assert_eq!(envelope.retry_after, Some(30));
        assert_eq!(error.kind(), "action");
        assert_eq!(error.to_string(), "too_many: slow down");
        let legacy = ClientError::from_status(403, "api/v1/actions/restart", r#"{"error":"no"}"#);
        assert_eq!(legacy, ClientError::Forbidden("no".into()));
    }

    #[test]
    fn an_app_refusal_keeps_its_kind_and_field() {
        let body = r#"{"error": "e", "kind": "invalid", "message": "manifest field app.section is wrong", "field": "app.section"}"#;
        let error = ClientError::from_status(400, "api/v1/apps/installed", body);
        let ClientError::AppRefused { refusal, .. } = &error else {
            panic!("{error:?}")
        };
        assert_eq!(refusal.field.as_deref(), Some("app.section"));
        assert_eq!(error.kind(), "refused");
        assert_eq!(
            error.to_string(),
            "refused (invalid): manifest field app.section is wrong"
        );
    }
}

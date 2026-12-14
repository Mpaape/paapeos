//! The Model Context Protocol endpoint, over HTTP: one JSON-RPC message per
//! POST, one JSON answer. The protocol itself is in `crate::mcp`.

use crate::{mcp, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::Value;

pub(crate) async fn post(State(state): State<Shared>, headers: HeaderMap, body: Bytes) -> Response {
    if !same_origin(&headers) {
        return (StatusCode::FORBIDDEN, "cross-origin request refused").into_response();
    }
    let message: Value = match serde_json::from_slice(&body) {
        Ok(message) => message,
        Err(_) => {
            let answer = mcp::failure(Value::Null, -32700, "Parse error");
            return (StatusCode::BAD_REQUEST, Json(answer)).into_response();
        }
    };
    if !message.is_object() {
        let answer = mcp::failure(Value::Null, -32600, "Send one JSON-RPC message per request");
        return (StatusCode::BAD_REQUEST, Json(answer)).into_response();
    }
    match mcp::handle(&state, &message).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// A page on another site must not drive this endpoint through the browser.
/// Clients that are not browsers send no `Origin` and pass.
fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    origin
        .split_once("://")
        .is_some_and(|(_, origin_host)| !host.is_empty() && origin_host.eq_ignore_ascii_case(host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(
                header::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        headers
    }

    #[test]
    fn only_the_same_site_or_a_non_browser_client_may_call() {
        assert!(same_origin(&headers(&[("host", "lab.test")])));
        assert!(same_origin(&headers(&[
            ("host", "lab.test"),
            ("origin", "https://LAB.test")
        ])));
        assert!(!same_origin(&headers(&[
            ("host", "lab.test"),
            ("origin", "https://evil.test")
        ])));
        assert!(!same_origin(&headers(&[
            ("host", "lab.test"),
            ("origin", "null")
        ])));
    }
}

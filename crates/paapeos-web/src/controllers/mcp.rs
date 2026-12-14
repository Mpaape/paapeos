//! The Model Context Protocol endpoint, over HTTP: one JSON-RPC message per
//! POST, one JSON answer. The protocol itself is in `crate::mcp`.

use crate::auth::Caller;
use crate::{mcp, same_origin, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde_json::Value;

pub(crate) async fn post(
    State(state): State<Shared>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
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
    match mcp::handle(&state, &caller, &message).await {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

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

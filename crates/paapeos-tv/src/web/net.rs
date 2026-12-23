//! Asking the paapeOS server by browser fetch or a dedicated TLS worker.

mod playback;

use super::{js, tr};
pub(super) use playback::{playback_stream, uses_tls_worker, PlaybackStream};
use serde::de::DeserializeOwned;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Request, RequestInit, RequestMode, Response};

/// How long an answer is waited for.
pub(super) const PATIENCE_MS: i32 = 12_000;

/// A disposable worker keeps synchronous socket calls off the UI thread.
/// Terminate on timeout as well as on success, including cancellation.
async fn private_request(data: String, patience_ms: i32) -> Result<(u16, String), Failure> {
    struct Exchange(web_sys::Worker);
    impl Drop for Exchange {
        fn drop(&mut self) {
            self.0.terminate();
        }
    }
    let exchange = Exchange(
        web_sys::Worker::new("paapeos_tv_tls.js")
            .map_err(|e| Failure::NoAnswer(js::describe(&e)))?,
    );
    let work = js::answered(|ok, fail| {
        exchange.0.set_onmessage(Some(ok));
        exchange.0.set_onerror(Some(fail));
        exchange
            .0
            .post_message(&JsValue::from_str(&data))
            .map_err(|e| js::describe(&e))
    });
    let event = js::within(patience_ms, work)
        .await
        .ok_or_else(|| Failure::NoAnswer("TLS worker timed out".into()))?
        .map_err(Failure::NoAnswer)?;
    let data =
        js::text(&event, "data").ok_or_else(|| Failure::Unreadable("empty worker reply".into()))?;
    let (status, text) = serde_json::from_str(&data)
        .map_err(|_| Failure::Unreadable("invalid worker reply".into()))?;
    if status == 0 {
        Err(Failure::NoAnswer(text))
    } else {
        Ok((status, text))
    }
}

/// Why a request gave nothing to show.
pub(super) enum Failure {
    /// No answer the page may read: the server is unreachable, its
    /// certificate is not trusted, or the browser refused a cross-origin
    /// answer. The browser tells a page no more than this.
    NoAnswer(String),
    /// The server answered with a status that is not a success, and this
    /// body, which is shown under Details alone.
    Status(u16, String),
    /// The answer is not what this build reads.
    Unreadable(String),
}

impl Failure {
    /// What the machine said, shown under Details. What a person reads
    /// first is [`crate::failure`].
    pub(super) fn said(&self) -> String {
        match self {
            Failure::NoAnswer(why) => format!("{} ({why})", tr().no_answer_detail),
            Failure::Status(status, body) => {
                let answered = tr()
                    .server_answered
                    .replace("{status}", &status.to_string());
                format!("{answered} {}", crate::diagnosis::shortened(body, 200))
            }
            Failure::Unreadable(why) => why.clone(),
        }
    }
}

/// Sends a request and reads the answer's status and text. `token` is
/// the device credential collected at sign-in, sent as a bearer token;
/// `content_type` is what a body is, JSON unless the device flow's form
/// is asked for.
pub(super) async fn text(
    method: &str,
    url: &str,
    body: Option<&str>,
    token: Option<&str>,
    content_type: Option<&str>,
) -> Result<(u16, String), Failure> {
    patient(method, url, body, token, content_type, PATIENCE_MS).await
}

/// The same, waiting `patience_ms` for the answer: for what the server only
/// answers once a slow device did it.
pub(super) async fn patient(
    method: &str,
    url: &str,
    body: Option<&str>,
    token: Option<&str>,
    content_type: Option<&str>,
    patience_ms: i32,
) -> Result<(u16, String), Failure> {
    let unsent = |error: JsValue| Failure::NoAnswer(js::describe(&error));
    if uses_tls_worker() {
        return private_request(
            serde_json::json!({
                "method":method, "url":url, "token":token, "body":body,
                "content_type":content_type, "language":tr().code
            })
            .to_string(),
            patience_ms,
        )
        .await;
    }
    let init = RequestInit::new();
    init.set_method(method);
    if let Some(body) = body {
        init.set_body(&JsValue::from_str(body));
    }
    let request = Request::new_with_str_and_init(url, &init).map_err(unsent)?;
    request
        .headers()
        .set("Accept", "application/json")
        .map_err(unsent)?;
    // What the server draws comes in the language the application speaks.
    request
        .headers()
        .set("Accept-Language", tr().code)
        .map_err(unsent)?;
    if let Some(token) = token {
        request
            .headers()
            .set("Authorization", &format!("Bearer {token}"))
            .map_err(unsent)?;
    }
    if body.is_some() {
        request
            .headers()
            .set("Content-Type", content_type.unwrap_or("application/json"))
            .map_err(unsent)?;
    }
    let window = web_sys::window().ok_or_else(|| Failure::NoAnswer("no window".to_owned()))?;
    let exchange = async {
        let response: Response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .map_err(unsent)?
            .dyn_into()
            .map_err(unsent)?;
        let text = JsFuture::from(response.text().map_err(unsent)?)
            .await
            .map_err(unsent)?;
        Ok((response.status(), text.as_string().unwrap_or_default()))
    };
    js::within(patience_ms, exchange).await.unwrap_or_else(|| {
        Err(Failure::NoAnswer(format!(
            "nothing after {} s",
            patience_ms / 1000
        )))
    })
}

/// Sends a request and reads the answer as JSON, whatever its status: the
/// server answers a place that is refused or missing with a screen too.
pub(super) async fn json<T: DeserializeOwned>(
    method: &str,
    url: &str,
    body: Option<&str>,
    token: Option<&str>,
) -> Result<T, Failure> {
    let (status, text) = text(method, url, body, token, None).await?;
    match serde_json::from_str(&text) {
        Ok(value) => Ok(value),
        Err(_) if !(200..300).contains(&status) => Err(Failure::Status(status, text)),
        Err(problem) => Err(Failure::Unreadable(problem.to_string())),
    }
}

/// Whether anything at all answers at `url`, asked in the mode that hides
/// the answer from the page (`no-cors`) and so needs no permission from the
/// server. It tells "the server is there but does not allow this origin"
/// from "nothing answers, or its certificate is refused".
pub(super) async fn reaches(url: &str) -> bool {
    let init = RequestInit::new();
    init.set_mode(RequestMode::NoCors);
    let (Some(window), Ok(request)) = (
        web_sys::window(),
        Request::new_with_str_and_init(url, &init),
    ) else {
        return false;
    };
    matches!(
        js::within(
            PATIENCE_MS,
            JsFuture::from(window.fetch_with_request(&request))
        )
        .await,
        Some(Ok(_))
    )
}

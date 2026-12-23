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
async fn private_request(data: String) -> Result<(u16, String), Failure> {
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
    let event = js::within(PATIENCE_MS, work)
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
    /// body, which no household is shown.
    Status(u16, #[allow(dead_code)] String),
    /// The answer is not what this build reads.
    Unreadable(String),
}

impl Failure {
    /// The failure as a sentence for the household and, when there is
    /// something to do about it, a second one. What went wrong underneath is
    /// the diagnosis page's to say.
    pub(super) fn words(&self) -> (String, Option<String>) {
        let (sentence, what_to_do) = match self {
            Failure::NoAnswer(_) => (
                tr(
                    "The house is not answering.",
                    "A casa não está respondendo.",
                ),
                Some(tr(
                    "See whether this television is on the network. If paapeOS does not open \
                     on a phone either, tell whoever looks after the house.",
                    "Veja se esta TV está conectada à rede. Se o paapeOS também não abre no \
                     celular, avise quem cuida da casa.",
                )),
            ),
            Failure::Status(401, _) => (
                tr(
                    "This television is not signed in.",
                    "Esta TV não está conectada a uma pessoa.",
                ),
                None,
            ),
            Failure::Status(403, _) => (
                tr(
                    "This is not open to you.",
                    "Isto não está aberto para você.",
                ),
                Some(tr(
                    "Whoever looks after the house can change that in the settings of \
                     paapeOS, on a phone or a computer.",
                    "Quem cuida da casa pode mudar isso nos ajustes do paapeOS, em um celular \
                     ou computador.",
                )),
            ),
            Failure::Status(..) => (
                tr(
                    "The house could not do this now.",
                    "A casa não conseguiu fazer isto agora.",
                ),
                Some(tr("Try again in a moment.", "Tente de novo daqui a pouco.")),
            ),
            Failure::Unreadable(_) => (
                tr(
                    "This television and the house do not understand each other.",
                    "Esta TV e a casa não estão se entendendo.",
                ),
                Some(tr(
                    "paapeOS may need an update, here or in the house.",
                    "O paapeOS pode precisar de uma atualização, aqui ou na casa.",
                )),
            ),
        };
        (sentence.to_owned(), what_to_do.map(str::to_owned))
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
    let unsent = |error: JsValue| Failure::NoAnswer(js::describe(&error));
    if uses_tls_worker() {
        return private_request(
            serde_json::json!({
                "method":method, "url":url, "token":token, "body":body, "content_type":content_type
            })
            .to_string(),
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
    js::within(PATIENCE_MS, exchange).await.unwrap_or_else(|| {
        Err(Failure::NoAnswer(format!(
            "nothing after {} s",
            PATIENCE_MS / 1000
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

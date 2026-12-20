//! Owns an optional loopback stream for `AVPlay`'s native HTTP client.
use super::super::js;
use js_sys::Promise;
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{ErrorEvent, MessageEvent, Worker};

const READY_MS: i32 = 12_000;

/// Whether the operator explicitly packaged a private root certificate.
pub(in crate::web) fn private_ca() -> bool {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|doc| {
            doc.query_selector("meta[name=\"paapeos-private-ca\"]")
                .ok()
                .flatten()
        })
        .and_then(|element| element.get_attribute("content"))
        .is_some_and(|value| value == "true")
}

struct Relay(Worker);

impl Drop for Relay {
    fn drop(&mut self) {
        self.0.terminate();
    }
}

/// Address and scoped cookie for the current playback. Drop this value to
/// terminate its local listener, when one is needed.
pub(in crate::web) struct PlaybackStream {
    pub url: String,
    pub cookie: String,
    _relay: Option<Relay>,
}

fn local_secret() -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    web_sys::window()
        .ok_or_else(|| "No window for playback.".to_owned())?
        .crypto()
        .and_then(|crypto| crypto.get_random_values_with_u8_array(&mut bytes))
        .map_err(|_| "Could not create a local playback authorization.".to_owned())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Use native HTTPS when the system trust store is sufficient. With an
/// explicit private CA, give `AVPlay` a loopback-only listener whose worker
/// validates TLS and owns the upstream playback authorization.
pub(in crate::web) async fn playback_stream(
    server: &str,
    path: &str,
    cookie: &str,
) -> Result<PlaybackStream, String> {
    let url = format!("{server}{path}");
    if !super::private_ca() {
        return Ok(PlaybackStream {
            url,
            cookie: cookie.to_owned(),
            _relay: None,
        });
    }
    let local = local_secret()?;
    let worker = Relay(
        Worker::new("paapeos_tv_tls.js")
            .map_err(|_| "The private-CA playback worker could not start.".to_owned())?,
    );
    let mut message = None;
    let mut error = None;
    let promise = Promise::new(&mut |resolve, reject| {
        let resolve = resolve.clone();
        let reject_message = reject.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(text) = event.data().as_string() {
                // Ignore unrelated worker messages, and never surface a
                // worker's error text (it may include stream metadata).
                match serde_json::from_str::<(u16, String)>(&text) {
                    Ok((port, status)) if port > 0 && status == "ready" => {
                        let _ = resolve.call1(&JsValue::NULL, &port.into());
                    }
                    Ok((0, _)) => {
                        let _ = reject_message.call0(&JsValue::NULL);
                    }
                    _ => {}
                }
            }
        });
        let reject = reject.clone();
        let on_error = Closure::<dyn FnMut(ErrorEvent)>::new(move |_| {
            let _ = reject.call0(&JsValue::NULL);
        });
        worker
            .0
            .set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        worker
            .0
            .set_onerror(Some(on_error.as_ref().unchecked_ref()));
        message = Some(on_message);
        error = Some(on_error);
    });
    let request = serde_json::json!({"relay": true, "url": url, "cookie": cookie, "local": local})
        .to_string();
    let result = match worker.0.post_message(&request.into()) {
        Ok(()) => js::within(READY_MS, JsFuture::from(promise)).await,
        Err(_) => None,
    };
    worker.0.set_onmessage(None);
    worker.0.set_onerror(None);
    drop(message);
    drop(error);
    let port = result
        .and_then(Result::ok)
        .and_then(|port| port.as_f64())
        .map(|port| port as u16)
        .filter(|port| *port > 0)
        .ok_or_else(|| "The private-CA playback relay could not start.".to_owned())?;
    Ok(PlaybackStream {
        url: format!("http://127.0.0.1:{port}/stream"),
        cookie: format!("relay={local}"),
        _relay: Some(worker),
    })
}

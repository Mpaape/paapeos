//! Reaching what a television adds to a browser (`tizen`, `webapis`) by
//! name, at run time. Nothing is bound when the module is built, so a
//! browser without them answers "not on this device" and nothing breaks.

use js_sys::{Array, Function, Promise, Reflect};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

/// A value of the page by its path from the global object, such as
/// `["webapis", "avplay"]`; `None` when any step is missing.
pub(super) fn global(path: &[&str]) -> Option<JsValue> {
    let mut value: JsValue = js_sys::global().into();
    for name in path {
        value = member(&value, name)?;
    }
    Some(value)
}

/// The Android host's bridge, when the module runs inside the Android TV
/// application: the activity puts `paapeosAndroid` on the page (exit,
/// opening another application or address, and the player). A browser and
/// a Tizen television have none.
pub(super) fn android_bridge() -> Option<JsValue> {
    global(&["paapeosAndroid"])
}

/// A member of an object; `None` when it is missing, undefined or null.
pub(super) fn member(object: &JsValue, name: &str) -> Option<JsValue> {
    Reflect::get(object, &JsValue::from_str(name))
        .ok()
        .filter(|value| !value.is_undefined() && !value.is_null())
}

/// A member as text, whatever it is (a string as it is, a number printed).
pub(super) fn text(object: &JsValue, name: &str) -> Option<String> {
    let value = member(object, name)?;
    value
        .as_string()
        .or_else(|| value.as_f64().map(|number| number.to_string()))
}

/// Calls a method by name. An exception is the error, described.
pub(super) fn call(
    object: &JsValue,
    method: &str,
    arguments: &[JsValue],
) -> Result<JsValue, String> {
    let function = member(object, method)
        .and_then(|value| value.dyn_into::<Function>().ok())
        .ok_or_else(|| format!("{method}() is not there"))?;
    let list = Array::new();
    for argument in arguments {
        list.push(argument);
    }
    Reflect::apply(&function, object, &list).map_err(|error| describe(&error))
}

/// An error of the page in words: its name and message when it has them.
pub(super) fn describe(error: &JsValue) -> String {
    if let Some(text) = error.as_string() {
        return text;
    }
    match (text(error, "name"), text(error, "message")) {
        (Some(name), Some(message)) if !message.is_empty() => format!("{name}: {message}"),
        (Some(name), _) => name,
        (None, Some(message)) => message,
        (None, None) => js_sys::JSON::stringify(error)
            .ok()
            .and_then(|json| json.as_string())
            .unwrap_or_else(|| "an error with no description".to_owned()),
    }
}

/// Waits for an interface that answers through two callbacks, one for
/// success and one for failure, as the television's do.
pub(super) async fn answered(
    start: impl FnOnce(&Function, &Function) -> Result<(), String>,
) -> Result<JsValue, String> {
    let mut start = Some(start);
    let mut refused = None;
    let promise = Promise::new(&mut |resolve, reject| {
        if let Some(start) = start.take() {
            if let Err(why) = start(&resolve, &reject) {
                refused = Some(why);
                let _ = resolve.call0(&JsValue::NULL);
            }
        }
    });
    let answer = JsFuture::from(promise)
        .await
        .map_err(|error| describe(&error));
    match refused {
        Some(why) => Err(why),
        None => answer,
    }
}

/// Waits some milliseconds.
pub(super) async fn sleep(ms: i32) {
    let promise = Promise::new(&mut |resolve, _| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// The first answer of two: the work, or `None` after `ms` milliseconds.
pub(super) async fn within<T>(ms: i32, work: impl std::future::Future<Output = T>) -> Option<T> {
    use std::future::Future;
    use std::pin::pin;
    use std::task::Poll;
    let mut work = pin!(work);
    let mut limit = pin!(sleep(ms));
    std::future::poll_fn(|context| {
        if let Poll::Ready(value) = work.as_mut().poll(context) {
            return Poll::Ready(Some(value));
        }
        limit.as_mut().poll(context).map(|()| None)
    })
    .await
}

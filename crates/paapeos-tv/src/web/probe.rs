//! The checks of the diagnosis page that need the device: each one tries
//! the real thing and reports what came back, in words.

use super::{js, net};
use crate::diagnosis::{duration, shortened, track_lines, Check, Engine, Probe, State, Track};
use crate::settings::Settings;
use js_sys::{Array, Reflect, Uint8Array, WebAssembly};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};

/// How long the player may take to prepare a file.
const PREPARE_MS: i32 = 30_000;
/// How long the player plays before its position is read.
const PLAY_MS: i32 = 3_000;
/// Where an opened application is remembered, to say so when this one is
/// back on screen.
const LAUNCHED: &str = "paapeos-tv-launched";

fn check(probe: Probe, state: State, value: impl Into<String>, details: Vec<String>) -> Check {
    Check {
        probe,
        state,
        value: value.into(),
        details,
    }
}

fn present(path: &[&str]) -> &'static str {
    if js::global(path).is_some() {
        "present"
    } else {
        "absent"
    }
}

/// A module of one function that takes one value of `kind`: valid only on
/// an engine that knows the kind.
fn accepts(kind: u8) -> &'static str {
    let module = [
        0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 0x60, 1, kind, 0, 3, 2, 1, 0, 10, 4, 1, 2, 0, 0x0b,
    ];
    match WebAssembly::validate(&Uint8Array::from(&module[..]).into()) {
        Ok(true) => "yes",
        Ok(false) => "no",
        Err(_) => "unknown",
    }
}

/// The web engine and the screen, as the browser itself says them.
pub(super) fn engine() -> Check {
    let window = web_sys::window();
    let user_agent = window
        .as_ref()
        .and_then(|window| window.navigator().user_agent().ok())
        .unwrap_or_default();
    let engine = Engine::from_user_agent(&user_agent);
    let value = match (&engine.chromium, &engine.tizen) {
        (Some(chromium), Some(tizen)) => format!("Chromium {chromium}, Tizen {tizen}"),
        (Some(chromium), None) => format!("Chromium {chromium}, not Tizen"),
        (None, Some(tizen)) => format!("Tizen {tizen}, engine not said"),
        (None, None) => "the browser does not say".to_owned(),
    };
    let size = |object: Option<JsValue>, width: &str, height: &str| {
        object
            .and_then(|object| Some((js::text(&object, width)?, js::text(&object, height)?)))
            .map_or_else(|| "unknown".to_owned(), |(w, h)| format!("{w}x{h}"))
    };
    let page = js::global(&[]);
    let ratio = page
        .as_ref()
        .and_then(|page| js::text(page, "devicePixelRatio"))
        .unwrap_or_else(|| "unknown".to_owned());
    check(
        Probe::Engine,
        State::Passed,
        value,
        vec![
            format!(
                "page {} at pixel ratio {ratio}, screen {}",
                size(page, "innerWidth", "innerHeight"),
                size(js::global(&["screen"]), "width", "height"),
            ),
            format!(
                "WebAssembly accepts: reference types {}, SIMD {}",
                accepts(0x6f),
                accepts(0x7b)
            ),
            format!(
                "tizen {}, webapis {}, avplay {}",
                present(&["tizen"]),
                present(&["webapis"]),
                present(&["webapis", "avplay"])
            ),
            format!(
                "android {}, bridge {}",
                engine.android.as_deref().unwrap_or("not said"),
                present(&["paapeosAndroid"])
            ),
            shortened(&user_agent, 130),
        ],
    )
}

/// How long the application took to start, from the page's own clock.
pub(super) fn load(running_ms: f64, first_screen_ms: f64) -> Check {
    check(
        Probe::Load,
        State::Passed,
        format!("first screen at {}", duration(first_screen_ms)),
        vec![format!(
            "the module was running at {}, counted from the start of the page",
            duration(running_ms)
        )],
    )
}

/// Whether the paapeOS server answers, and over what.
pub(super) async fn server(settings: &Settings) -> Check {
    let Some(server) = &settings.server else {
        return check(
            Probe::Server,
            State::NotAsked,
            settings
                .server_error
                .clone()
                .unwrap_or_else(|| "this package has no server's address".to_owned()),
            vec!["make the package with --server https://...".to_owned()],
        );
    };
    let scheme = if server.starts_with("https://") {
        "https"
    } else {
        "http"
    };
    let url = format!("{server}/api/v1/version");
    let started = super::now();
    match net::text("GET", &url, None, None, None).await {
        Ok((status, body)) => {
            let took = duration(super::now() - started);
            let mut details = vec![server.clone()];
            if let Ok(answer) = serde_json::from_str::<serde_json::Value>(&body) {
                let said = ["version", "api"]
                    .iter()
                    .filter_map(|key| Some(format!("{key} {}", plain(answer.get(key)?))))
                    .collect::<Vec<_>>();
                if !said.is_empty() {
                    details.push(format!("the server says: {}", said.join(", ")));
                }
            }
            let ok = (200..300).contains(&status);
            let (state, value) = match (ok, scheme) {
                (true, "https") => (
                    State::Passed,
                    format!("answers over https, {status} in {took}"),
                ),
                (true, _) => (
                    State::Failed,
                    format!("answers, but over http, not https ({status} in {took})"),
                ),
                (false, _) => (
                    State::Failed,
                    format!("answered {status} over {scheme} in {took}"),
                ),
            };
            check(Probe::Server, state, value, details)
        }
        Err(failure) => {
            let mut details = vec![server.clone()];
            if net::uses_tls_worker() {
                if let net::Failure::NoAnswer(why) = &failure {
                    details.push(shortened(why, 160));
                }
                return check(
                    Probe::Server,
                    State::Failed,
                    "TV HTTPS request failed",
                    details,
                );
            }
            let value = if net::reaches(&url).await {
                details.push(if scheme == "https" {
                    "It is reachable and its certificate is accepted, but it sends no \
                     Access-Control-Allow-Origin for this page."
                        .to_owned()
                } else {
                    "It is reachable, but it sends no Access-Control-Allow-Origin for this page."
                        .to_owned()
                });
                format!("there over {scheme}, but its answer is closed to this page")
            } else {
                details.push(if scheme == "https" {
                    "Unreachable, or its certificate is not trusted by this device: a page is \
                     told no more than that."
                        .to_owned()
                } else {
                    "Unreachable, or this page may not ask over http.".to_owned()
                });
                format!("no answer over {scheme}")
            };
            if let net::Failure::NoAnswer(why) = &failure {
                details.push(shortened(why, 160));
            }
            check(Probe::Server, State::Failed, value, details)
        }
    }
}

fn plain(value: &serde_json::Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

/// Whether the television's own player opens the address given, what
/// tracks it finds there, and whether it plays and changes track.
pub(super) async fn player(settings: &Settings) -> Check {
    let Some(url) = &settings.probe_media else {
        return check(
            Probe::Player,
            State::NotAsked,
            "no media address was given",
            vec!["make the package with --probe-media <url>".to_owned()],
        );
    };
    let Some(avplay) = js::global(&["webapis", "avplay"]) else {
        if let Some(bridge) = js::android_bridge() {
            let mut details = vec![shortened(url, 110)];
            return match android_player(&bridge, url, &mut details).await {
                Ok(value) => check(Probe::Player, State::Passed, value, details),
                Err(why) => check(Probe::Player, State::Failed, why, details),
            };
        }
        return check(
            Probe::Player,
            State::Absent,
            "webapis.avplay is not here",
            vec![shortened(url, 110)],
        );
    };
    let mut details = vec![shortened(url, 110)];
    let result = play(&avplay, url, &mut details).await;
    // Whatever happened, the player is given back.
    let _ = js::call(&avplay, "stop", &[]);
    let _ = js::call(&avplay, "close", &[]);
    match result {
        Ok(value) => check(Probe::Player, State::Passed, value, details),
        Err(why) => check(Probe::Player, State::Failed, why, details),
    }
}

/// Whether the Android host's `method` answered yes for `argument`. The
/// bridge returns a boolean, or the text `"true"` from older hosts.
pub(super) fn bridge_bool(bridge: &JsValue, method: &str, argument: &str) -> bool {
    js::call(bridge, method, &[argument.into()])
        .map(|value| {
            value
                .as_bool()
                .unwrap_or_else(|| value.as_string().as_deref() == Some("true"))
        })
        .unwrap_or(false)
}

/// Android TV has no `AVPlay`: the host activity owns a player activity
/// (a `MediaPlayer` over the address), plays for a few seconds, changes
/// track when it can, and answers through `window.paapeosAndroidPlayer`
/// with the details as lines of text, the first one the summary.
async fn android_player(
    bridge: &JsValue,
    url: &str,
    details: &mut Vec<String>,
) -> Result<String, String> {
    let asked = js::answered(|resolved, refused| {
        let window = js::global(&[]).ok_or_else(|| "no window".to_owned())?;
        let resolved = resolved.clone();
        let refused = refused.clone();
        let callback: Closure<dyn FnMut(JsValue, JsValue)> =
            Closure::new(move |result: JsValue, ok: JsValue| {
                let target = if ok.as_bool().unwrap_or(false) {
                    &resolved
                } else {
                    &refused
                };
                let _ = target.call1(&JsValue::NULL, &result);
            });
        Reflect::set(
            &window,
            &JsValue::from_str("paapeosAndroidPlayer"),
            callback.as_ref(),
        )
        .map_err(|error| js::describe(&error))?;
        // The host calls back at most once, when the player activity ends;
        // the closure is forgotten on purpose, as the page's listeners are.
        callback.forget();
        js::call(bridge, "play", &[url.into()]).map(|_| ())
    });
    let answer = js::within(PREPARE_MS + PLAY_MS + 15_000, asked)
        .await
        .ok_or_else(|| "the Android player: nothing after the wait".to_owned())?
        .map_err(|why| format!("the Android player: {why}"))?;
    let text = answer.as_string().unwrap_or_default();
    let mut lines = text.lines();
    let summary = lines.next().unwrap_or("played").to_owned();
    details.extend(lines.map(|line| shortened(line, 110)));
    Ok(summary)
}

async fn play(avplay: &JsValue, url: &str, details: &mut Vec<String>) -> Result<String, String> {
    let step = |name: &str, arguments: &[JsValue]| {
        js::call(avplay, name, arguments).map_err(|why| format!("{name}: {why}"))
    };
    step("open", &[url.into()])?;
    // The player draws behind the page, in a 1920x1080 space.
    if let Err(why) = step(
        "setDisplayRect",
        &[0.into(), 0.into(), 1920.into(), 1080.into()],
    ) {
        details.push(why);
    }
    let started = super::now();
    js::within(
        PREPARE_MS,
        js::answered(|prepared, failed| {
            step(
                "prepareAsync",
                &[prepared.clone().into(), failed.clone().into()],
            )
            .map(drop)
        }),
    )
    .await
    .ok_or_else(|| format!("prepareAsync: nothing after {} s", PREPARE_MS / 1000))?
    .map_err(|why| format!("prepareAsync: {why}"))?;
    details.push(format!("prepared in {}", duration(super::now() - started)));

    match step("getDuration", &[]).map(|value| value.as_f64()) {
        Ok(Some(ms)) => details.push(format!("length {:.0} s", ms / 1000.0)),
        Ok(None) => {}
        Err(why) => details.push(why),
    }
    match step("getCurrentStreamInfo", &[]) {
        Ok(streams) => details.extend(
            tracks(&streams)
                .iter()
                .filter(|stream| stream.kind == "VIDEO")
                .map(|stream| format!("VIDEO now {}", shortened(&stream.info, 110))),
        ),
        Err(why) => details.push(why),
    }
    let found = match step("getTotalTrackInfo", &[]) {
        Ok(list) => tracks(&list),
        Err(why) => {
            details.push(why);
            Vec::new()
        }
    };
    details.extend(track_lines(&found));
    let count = |kind: &str| found.iter().filter(|track| track.kind == kind).count();
    let value = format!(
        "opened: {} audio, {} subtitle tracks",
        count("AUDIO"),
        count("TEXT")
    );

    match step("play", &[]) {
        Ok(_) => {
            js::sleep(PLAY_MS).await;
            match step("getCurrentTime", &[]).map(|value| value.as_f64()) {
                Ok(Some(ms)) => details.push(format!(
                    "after {} s of play the position is {ms:.0} ms",
                    PLAY_MS / 1000
                )),
                Ok(None) => details.push("getCurrentTime: no number".to_owned()),
                Err(why) => details.push(why),
            }
            // The second audio track and the first subtitle, when there are.
            let other_audio = found.iter().filter(|track| track.kind == "AUDIO").nth(1);
            let subtitle = found.iter().find(|track| track.kind == "TEXT");
            for track in other_audio.into_iter().chain(subtitle) {
                let index = f64::from(i32::try_from(track.index).unwrap_or(0));
                details.push(
                    match step(
                        "setSelectTrack",
                        &[track.kind.as_str().into(), index.into()],
                    ) {
                        Ok(_) => format!("changing to {} {}: accepted", track.kind, track.index),
                        Err(why) => format!("changing to {} {}: {why}", track.kind, track.index),
                    },
                );
            }
        }
        Err(why) => details.push(why),
    }
    Ok(value)
}

/// The tracks in a list the player answered: objects with `index`, `type`
/// and `extra_info`.
fn tracks(list: &JsValue) -> Vec<Track> {
    let Some(list) = list.dyn_ref::<Array>() else {
        return Vec::new();
    };
    list.iter()
        .map(|entry| Track {
            kind: js::text(&entry, "type").unwrap_or_else(|| "?".to_owned()),
            // An index is a small whole number.
            index: js::member(&entry, "index")
                .and_then(|index| index.as_f64())
                .map_or(-1, |index| index as i64),
            info: js::text(&entry, "extra_info").unwrap_or_default(),
        })
        .collect()
}

/// Whether the other application is installed, without opening it: opening
/// leaves this one, so it waits for the centre key.
pub(super) fn launch_info(settings: &Settings) -> Check {
    let Some(id) = &settings.probe_app else {
        return check(
            Probe::Launch,
            State::NotAsked,
            "no application id was given",
            vec!["make the package with --probe-app <id>".to_owned()],
        );
    };
    let Some(application) = js::global(&["tizen", "application"]) else {
        if let Some(bridge) = js::android_bridge() {
            let mut details = vec![id.clone(), "Android bridge".to_owned()];
            if remembered().as_deref() == Some(id.as_str()) {
                details.push(
                    "It was opened from here before, and this application came back.".to_owned(),
                );
            }
            let value = if bridge_bool(&bridge, "isInstalled", id) {
                format!("{id} is installed: press the centre key here to open it")
            } else {
                "not seen as installed: press the centre key here to try opening it".to_owned()
            };
            return check(Probe::Launch, State::Waiting, value, details);
        }
        return check(
            Probe::Launch,
            State::Absent,
            "tizen.application is not here",
            vec![id.clone()],
        );
    };
    let mut details = vec![id.clone()];
    if remembered().as_deref() == Some(id.as_str()) {
        details.push("It was opened from here before, and this application came back.".to_owned());
    }
    let value = match js::call(&application, "getAppInfo", &[id.as_str().into()]) {
        Ok(info) => {
            let name = js::text(&info, "name").unwrap_or_else(|| id.clone());
            let version = js::text(&info, "version").unwrap_or_default();
            format!("{name} {version} is installed: press the centre key here to open it")
        }
        Err(why) => {
            details.push(format!("getAppInfo: {why}"));
            "not seen as installed: press the centre key here to try opening it".to_owned()
        }
    };
    check(Probe::Launch, State::Waiting, value, details)
}

/// Opens the other application by its id.
pub(super) async fn launch(settings: &Settings) -> Check {
    let (Some(id), Some(application)) =
        (&settings.probe_app, js::global(&["tizen", "application"]))
    else {
        if let (Some(id), Some(bridge)) = (&settings.probe_app, js::android_bridge()) {
            remember(id);
            return if bridge_bool(&bridge, "launchApp", id) {
                check(
                    Probe::Launch,
                    State::Passed,
                    "the television accepted opening it",
                    vec![id.clone()],
                )
            } else {
                check(
                    Probe::Launch,
                    State::Failed,
                    "launch: the Android host could not open it",
                    vec![id.clone()],
                )
            };
        }
        return launch_info(settings);
    };
    remember(id);
    let asked = js::answered(|opened, refused| {
        js::call(
            &application,
            "launch",
            &[
                id.as_str().into(),
                opened.clone().into(),
                refused.clone().into(),
            ],
        )
        .map(drop)
    })
    .await;
    match asked {
        Ok(_) => check(
            Probe::Launch,
            State::Passed,
            "the television accepted opening it",
            vec![id.clone()],
        ),
        Err(why) => check(
            Probe::Launch,
            State::Failed,
            format!("launch: {why}"),
            vec![id.clone()],
        ),
    }
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

fn remembered() -> Option<String> {
    storage()?.get_item(LAUNCHED).ok().flatten()
}

fn remember(id: &str) {
    if let Some(storage) = storage() {
        let _ = storage.set_item(LAUNCHED, id);
    }
}

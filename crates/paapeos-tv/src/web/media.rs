//! Fetches catalogue pages and plays an authorized stream through `AVPlay`.
use super::{js, net, tr};
use crate::draw::Band;
use crate::media::{Catalog, Control, Items, Target, Ticket};
use crate::page::{Item, Leads, Part, Row, Shape};
use js_sys::{Array, Object, Reflect};
use std::cell::{Cell, RefCell};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::spawn_local;

fn row(title: String, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title,
        note: None,
        shape: Shape::Poster,
        items,
    }))
}

fn link(title: String, leads: Leads) -> Item {
    Item {
        title,
        leads,
        ..Item::default()
    }
}

fn segment(value: &str) -> String {
    js_sys::encode_uri_component(value)
        .as_string()
        .unwrap_or_default()
}

pub(super) async fn browse(
    server: &str,
    target: &Target,
    token: Option<&str>,
) -> Result<Vec<Band>, net::Failure> {
    let base = format!("{server}/api/v1/media/catalog");
    match target {
        Target::Catalog => {
            let catalog = net::json::<Catalog>("GET", &base, None, token).await?;
            let mut bands = Vec::new();
            for source in catalog.sources {
                if let Some(error) = source.error {
                    bands.push(super::message(&source.name, &error, None, true));
                }
                if !source.libraries.is_empty() {
                    bands.push(row(
                        source.name,
                        source
                            .libraries
                            .into_iter()
                            .map(|library| {
                                let mut item = link(
                                    library.title.clone(),
                                    Leads::Media(Target::Library {
                                        source: source.id.clone(),
                                        library: library.id,
                                        title: library.title,
                                        offset: 0,
                                    }),
                                );
                                item.subtitle = Some(match library.kind.as_str() {
                                    "movie" => tr("Films", "Filmes").into(),
                                    "show" => tr("TV", "Séries").into(),
                                    _ => library.kind,
                                });
                                item
                            })
                            .collect(),
                    ));
                }
            }
            Ok(bands)
        }
        Target::Library {
            source,
            library,
            title,
            offset,
        } => {
            let url = format!(
                "{base}/{}/{}?offset={offset}&limit=30",
                segment(source),
                segment(library)
            );
            let page = net::json::<Items>("GET", &url, None, token).await?;
            let mut films: Vec<_> = page
                .items
                .into_iter()
                .map(|film| {
                    let mut tile = link(
                        film.title.clone(),
                        Leads::Media(Target::Film {
                            source: source.clone(),
                            library: library.clone(),
                            item: film.id,
                            title: film.title,
                        }),
                    );
                    tile.eyebrow = film.year.map(|v| v.to_string());
                    tile.footer = film.minutes.map(|v| format!("{v} min"));
                    tile.lines.extend(film.summary);
                    tile
                })
                .collect();
            if let Some(next_offset) = page.next_offset.filter(|next| next > offset) {
                films.push(link(
                    tr("Next page", "Próxima página").into(),
                    Leads::Media(Target::Library {
                        source: source.clone(),
                        library: library.clone(),
                        title: title.clone(),
                        offset: next_offset,
                    }),
                ));
            }
            Ok(if films.is_empty() {
                Vec::new()
            } else {
                films
                    .chunks(7)
                    .enumerate()
                    .map(|(i, chunk)| {
                        row(
                            if i == 0 { title.clone() } else { String::new() },
                            chunk.to_vec(),
                        )
                    })
                    .collect()
            })
        }
        Target::Film { .. } => Ok(Vec::new()),
    }
}

/// Offer only server-backed play targets. A missing catalogue on older
/// servers leaves the signed, read-only package as a browsing fallback.
pub(super) async fn home(server: &str, token: Option<&str>) -> Vec<Band> {
    let Ok(mut bands) = browse(server, &Target::Catalog, token).await else {
        return Vec::new();
    };
    let first = bands
        .iter()
        .filter_map(|b| match b {
            Band::Part(Part::Row(r)) => Some(r),
            _ => None,
        })
        .flat_map(|r| &r.items)
        .find_map(|item| match &item.leads {
            Leads::Media(target @ Target::Library { .. })
                if item.subtitle.as_deref() == Some(tr("Films", "Filmes")) =>
            {
                Some(target.clone())
            }
            _ => None,
        });
    if let Some(target) = first {
        if let Ok(rows) = browse(server, &target, token).await {
            bands.extend(rows.into_iter().take(1));
        }
    }
    if bands.iter().any(|band| band.length() > 0) {
        bands
    } else {
        Vec::new()
    }
}

pub(super) async fn ticket(
    server: &str,
    target: &Target,
    token: Option<&str>,
) -> Result<Ticket, net::Failure> {
    let Target::Film {
        source,
        library,
        item,
        ..
    } = target
    else {
        return Err(net::Failure::Unreadable("Select a film first.".into()));
    };
    if !server.starts_with("https://") {
        return Err(net::Failure::Unreadable(
            "An HTTPS server is required for playback.".into(),
        ));
    }
    let url = format!("{server}/api/v1/media/catalog/{}/play", segment(source));
    let browser = avplay().is_err()
        && web_sys::window()
            .and_then(|w| w.location().origin().ok())
            .as_deref()
            == Some(server);
    let body = serde_json::json!({"library": library, "item": item,"browser":browser}).to_string();
    let ticket: Ticket = net::json("POST", &url, Some(&body), token).await?;
    if !ticket.valid(browser) {
        return Err(net::Failure::Unreadable(
            "The server returned an invalid playback ticket.".into(),
        ));
    }
    Ok(ticket)
}

fn avplay() -> Result<JsValue, String> {
    js::global(&["webapis", "avplay"])
        .ok_or_else(|| "AVPlay is unavailable on this device.".to_owned())
}

struct Listener {
    _completed: Closure<dyn FnMut()>,
    _error: Closure<dyn FnMut()>,
    _subtitle: Closure<dyn FnMut(JsValue, JsValue)>,
}

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
    static STREAM: RefCell<Option<net::PlaybackStream>> = const { RefCell::new(None) };
    static SUBTITLE_SERIAL: Cell<u32> = const { Cell::new(0) };
}

fn clear_subtitle() {
    SUBTITLE_SERIAL.with(|serial| serial.set(serial.get().wrapping_add(1)));
    super::with(|app| {
        if let Some(element) = app.element("subtitle") {
            element.set_text_content(None);
        }
    });
}

fn listen(player: &JsValue, shown: u32) -> Result<(), String> {
    let completed = Closure::<dyn FnMut()>::new(|| {
        if let Ok(player) = avplay() {
            let _ = js::call(&player, "stop", &[]);
        }
        STREAM.with(|stream| stream.borrow_mut().take());
        clear_subtitle();
        super::with(|app| app.say("Playback finished. Return goes back to the library."));
    });
    let error = Closure::<dyn FnMut()>::new(|| {
        STREAM.with(|stream| stream.borrow_mut().take());
        clear_subtitle();
        super::with(|app| app.say("Playback failed. Return goes back to the library."));
    });
    let subtitle =
        Closure::<dyn FnMut(JsValue, JsValue)>::new(move |duration: JsValue, text: JsValue| {
            let active = super::with(|app| app.shown == shown).unwrap_or(false);
            if !active {
                return;
            }
            let serial = SUBTITLE_SERIAL.with(|serial| {
                let next = serial.get().wrapping_add(1);
                serial.set(next);
                next
            });
            let text = text.as_string().unwrap_or_default();
            super::with(|app| {
                if let Some(element) = app.element("subtitle") {
                    element.set_text_content(Some(&text));
                }
            });
            let duration = duration.as_f64().unwrap_or(0.0).clamp(0.0, 60_000.0) as i32;
            spawn_local(async move {
                js::sleep(duration).await;
                if SUBTITLE_SERIAL.with(|current| current.get()) == serial {
                    clear_subtitle();
                }
            });
        });
    let callbacks = Object::new();
    for (name, callback) in [
        ("onstreamcompleted", completed.as_ref()),
        ("onerror", error.as_ref()),
        ("onsubtitlechange", subtitle.as_ref()),
    ] {
        Reflect::set(&callbacks, &name.into(), callback)
            .map_err(|_| "Cannot register player callbacks.".to_owned())?;
    }
    js::call(player, "setListener", &[callbacks.into()])
        .map_err(|_| "Cannot register player callbacks.".to_owned())?;
    LISTENER.with(|listener| {
        *listener.borrow_mut() = Some(Listener {
            _completed: completed,
            _error: error,
            _subtitle: subtitle,
        })
    });
    Ok(())
}

/// Stop a stream, including one still being prepared.
pub(super) fn stop() {
    if let Some(video) = video_element() {
        let _ = video.pause();
        let _ = video.remove_attribute("src");
        video.load();
        video.set_hidden(true);
    }
    if let Ok(player) = avplay() {
        let _ = js::call(&player, "setListener", &[Object::new().into()]);
        let _ = js::call(&player, "stop", &[]);
        let _ = js::call(&player, "close", &[]);
    }
    LISTENER.with(|listener| listener.borrow_mut().take());
    STREAM.with(|stream| stream.borrow_mut().take());
    clear_subtitle();
}

fn video_element() -> Option<web_sys::HtmlVideoElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("browser-video")?
        .dyn_into()
        .ok()
}

async fn browser_play(ticket: &Ticket, shown: u32) -> Result<Vec<Band>, String> {
    let video = video_element().ok_or_else(|| "Missing video surface.".to_owned())?;
    video.set_hidden(false);
    video.set_src(&ticket.path);
    let failed = || {
        tr(
            "This browser cannot play the original file.",
            "Este navegador não consegue reproduzir o arquivo original.",
        )
        .to_owned()
    };
    let promise = video.play().map_err(|_| failed())?;
    let result = js::within(20_000, wasm_bindgen_futures::JsFuture::from(promise)).await;
    if !super::with(|app| app.shown == shown).unwrap_or(false) {
        return Err("Playback cancelled.".into());
    }
    if !matches!(result, Some(Ok(_))) {
        stop();
        return Err(failed());
    }
    Ok(vec![row(
        tr("Playback", "Reprodução").into(),
        vec![link(
            tr("Pause / resume", "Pausar / continuar").into(),
            Leads::Playback(Control::Toggle),
        )],
    )])
}

pub(super) async fn start(server: &str, ticket: Ticket, shown: u32) -> Result<Vec<Band>, String> {
    if ticket.cookie.is_empty() {
        return browser_play(&ticket, shown).await;
    }
    let player = avplay()?;
    let stream = net::playback_stream(server, &ticket.path, &ticket.cookie).await?;
    if !super::with(|app| app.shown == shown).unwrap_or(false) {
        return Err("Playback cancelled.".to_owned());
    }
    let url = stream.url.clone();
    let cookie = stream.cookie.clone();
    STREAM.with(|slot| *slot.borrow_mut() = Some(stream));
    let result = async {
        js::call(&player, "open", &[url.into()])
            .map_err(|_| "The player could not open the stream.".to_owned())?;
        listen(&player, shown)?;
        js::call(
            &player,
            "setStreamingProperty",
            &["COOKIE".into(), cookie.into()],
        )
        .map_err(|_| "The player could not accept the playback credential.".to_owned())?;
        js::call(
            &player,
            "setDisplayRect",
            &[0.into(), 0.into(), 1920.into(), 750.into()],
        )?;
        js::within(
            20_000,
            js::answered(|ok, fail| {
                js::call(
                    &player,
                    "prepareAsync",
                    &[ok.clone().into(), fail.clone().into()],
                )
                .map(drop)
            }),
        )
        .await
        .ok_or_else(|| "The player did not prepare the stream in time.".to_owned())?
        .map_err(|_| "The player could not prepare the stream.".to_owned())?;
        if !super::with(|app| app.shown == shown).unwrap_or(false) {
            return Err("Playback cancelled.".to_owned());
        }
        js::call(&player, "play", &[])
            .map_err(|_| "The player could not start playback.".to_owned())?;
        let mut bands = vec![row(
            tr("Playback", "Reprodução").into(),
            vec![link(
                tr("Pause / resume", "Pausar / continuar").into(),
                Leads::Playback(Control::Toggle),
            )],
        )];
        let mut audio = Vec::new();
        let mut subtitles = vec![link(
            tr("Off", "Desativar").into(),
            Leads::Playback(Control::NoSubtitles),
        )];
        if let Ok(tracks) = js::call(&player, "getTotalTrackInfo", &[]) {
            if let Some(tracks) = tracks.dyn_ref::<Array>() {
                for track in tracks.iter() {
                    let Some(index) = js::member(&track, "index")
                        .and_then(|v| v.as_f64())
                        .filter(|v| *v >= 0.0 && *v <= f64::from(i32::MAX))
                    else {
                        continue;
                    };
                    let index = index as i32;
                    let kind = js::text(&track, "type").unwrap_or_default();
                    let info = js::text(&track, "extra_info")
                        .and_then(|info| serde_json::from_str::<serde_json::Value>(&info).ok());
                    let lang = info
                        .as_ref()
                        .and_then(|v| v.get("language").or_else(|| v.get("track_lang")))
                        .and_then(|v| v.as_str())
                        .filter(|v| !v.is_empty());
                    let label = lang.map_or_else(
                        || format!("Track {}", index + 1),
                        |lang| format!("{lang} ({})", index + 1),
                    );
                    match kind.as_str() {
                        "AUDIO" => audio.push(link(label, Leads::Playback(Control::Audio(index)))),
                        "TEXT" => {
                            subtitles.push(link(label, Leads::Playback(Control::Subtitle(index))))
                        }
                        _ => {}
                    }
                }
            }
        }
        if !audio.is_empty() {
            bands.push(row("Audio".into(), audio));
        }
        if subtitles.len() > 1 {
            bands.push(row(tr("Subtitles", "Legendas").into(), subtitles));
        }
        Ok(bands)
    }
    .await;
    if result.is_err() && super::with(|app| app.shown == shown).unwrap_or(false) {
        stop();
    }
    result
}

pub(super) fn control(control: Control) -> Result<(), String> {
    if let Some(video) = video_element().filter(|v| !v.hidden()) {
        if video.paused() {
            let _promise = video.play().map_err(|e| js::describe(&e))?;
        } else {
            video.pause().map_err(|e| js::describe(&e))?;
        }
        return Ok(());
    }
    let player = avplay()?;
    match control {
        Control::Toggle => {
            let state = js::call(&player, "getState", &[])?.as_string();
            let method = if state.as_deref() == Some("PLAYING") {
                "pause"
            } else {
                "play"
            };
            js::call(&player, method, &[])?;
        }
        Control::Audio(index) => {
            js::call(&player, "setSelectTrack", &["AUDIO".into(), index.into()])?;
        }
        Control::Subtitle(index) => {
            js::call(&player, "setSilentSubtitle", &[false.into()])?;
            js::call(&player, "setSelectTrack", &["TEXT".into(), index.into()])?;
        }
        Control::NoSubtitles => {
            js::call(&player, "setSilentSubtitle", &[true.into()])?;
            clear_subtitle();
        }
    }
    Ok(())
}

//! Fetches catalogue pages and plays an authorized stream through `AVPlay`.
use super::{js, net, tr};
use crate::catalog::{self, TitlePage};
use crate::draw::Band;
use crate::focus::Position;
use crate::media::{Catalog, Control, Items, Target, Ticket};
use crate::page::{Item, Leads, Part, Row, Shape};
use crate::player;
use js_sys::{Array, Function, Object, Reflect};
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

pub(super) fn segment(value: &str) -> String {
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
            // Films and series with their pictures, from a server that has
            // them; else the flat list every server has.
            let url = format!(
                "{base}/{}/titles/{}?offset={offset}&limit=30",
                segment(source),
                segment(library)
            );
            match net::json::<TitlePage>("GET", &url, None, token).await {
                Ok(page) => return Ok(catalog::library(&page, target, tr)),
                Err(net::Failure::Status(404 | 422, _)) => {}
                Err(failure) => return Err(failure),
            }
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
        Target::Film { .. } | Target::Here { .. } => Ok(Vec::new()),
    }
}

/// Offer only server-backed play targets. A missing catalogue on older
/// servers leaves the signed, read-only package as a browsing fallback.
pub(super) async fn home(server: &str, token: Option<&str>) -> Result<Vec<Band>, net::Failure> {
    let mut bands = browse(server, &Target::Catalog, token).await?;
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
    Ok(if bands.iter().any(|band| band.length() > 0) {
        bands
    } else {
        Vec::new()
    })
}

pub(super) async fn ticket(
    server: &str,
    target: &Target,
    token: Option<&str>,
) -> Result<Ticket, net::Failure> {
    let Target::Here {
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

/// Leaves a film that ended by itself, for the page it was opened from. The
/// player says so from inside its own listener, which leaving takes down, so
/// this waits for that call to return.
fn ended(shown: u32, why: Option<&'static str>) {
    spawn_local(async move {
        js::sleep(0).await;
        if super::with(|app| app.shown == shown).unwrap_or(false) {
            super::back();
            if let Some(why) = why {
                super::with(|app| app.say(why));
            }
        }
    });
}

fn listen(player: &JsValue, shown: u32) -> Result<(), String> {
    let completed = Closure::<dyn FnMut()>::new(move || ended(shown, None));
    let error = Closure::<dyn FnMut()>::new(move || {
        ended(
            shown,
            Some(tr(
                "The film stopped: the television's player reported an error.",
                "O filme parou: o player da TV informou um erro.",
            )),
        );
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
            let text = player::words(&text.as_string().unwrap_or_default());
            super::with(|app| {
                if let Some(element) = app.element("subtitle") {
                    element.set_text_content(Some(&text));
                }
            });
            // The player says how long as a number or as text.
            let said = duration
                .as_f64()
                .or_else(|| duration.as_string()?.trim().parse().ok());
            let duration = player::reading_ms(said, &text);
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

/// Where a film is, in milliseconds, how long it is, and whether it waits.
struct Moment {
    at: f64,
    length: f64,
    paused: bool,
}

fn moment() -> Option<Moment> {
    if let Some(video) = video_element().filter(|video| !video.hidden()) {
        return Some(Moment {
            at: video.current_time() * 1000.0,
            length: video.duration() * 1000.0,
            paused: video.paused(),
        });
    }
    let player = avplay().ok()?;
    let read = |method| {
        js::call(&player, method, &[])
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(0.0)
    };
    let state = js::call(&player, "getState", &[]).ok()?.as_string()?;
    matches!(state.as_str(), "PLAYING" | "PAUSED").then(|| Moment {
        at: read("getCurrentTime"),
        length: read("getDuration"),
        paused: state == "PAUSED",
    })
}

/// Whether the film waits for somebody to go on.
pub(super) fn paused() -> bool {
    moment().is_some_and(|moment| moment.paused)
}

/// Says where the film is, and shows or hides what is over it.
pub(super) fn tell() {
    let Some(moment) = moment() else {
        return;
    };
    super::with(|app| {
        for (id, ms) in [("film-at", moment.at), ("film-length", moment.length)] {
            if let Some(element) = app.element(id) {
                element.set_text_content(Some(&player::clock(ms)));
            }
        }
        if let Some(done) = app.element("film-done") {
            let share = player::share(moment.at, moment.length);
            let _ = done.style().set_property("width", &format!("{share:.2}%"));
        }
        let visible = app.controls.visible(super::now(), moment.paused);
        app.mark("quiet", !visible);
        app.mark("paused", moment.paused);
    });
}

/// Keeps what is over the film true for as long as it is on the screen.
pub(super) fn follow(shown: u32) {
    spawn_local(async move {
        while super::with(|app| app.shown == shown).unwrap_or(false) {
            tell();
            js::sleep(500).await;
        }
    });
}

fn shaped(title: String, shape: Shape, items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title,
        note: None,
        shape,
        items,
    }))
}

/// Where focus is when the controls come: on the one that pauses.
pub(super) const PAUSE: Position = Position { row: 0, column: 1 };

/// The controls of a film with these `tracks` to choose from.
fn controls(tracks: Vec<Band>) -> Vec<Band> {
    let mut items: Vec<Item> = [
        (
            tr("Back 10 s", "Voltar 10 s"),
            Control::Jump(-player::BACK_MS),
        ),
        (tr("Pause / resume", "Pausar / continuar"), Control::Toggle),
        (tr("On 30 s", "Avançar 30 s"), Control::Jump(player::ON_MS)),
    ]
    .into_iter()
    .map(|(label, control)| link(label.to_owned(), Leads::Playback(control)))
    .collect();
    if !tracks.is_empty() {
        items.push(link(
            tr("Sound and subtitles", "Áudio e legendas").to_owned(),
            Leads::Playback(Control::Choose),
        ));
    }
    let mut bands = vec![shaped(String::new(), Shape::Control, items)];
    bands.extend(tracks);
    bands
}

/// Marks the sound and the subtitles the player uses now.
pub(super) fn mark_current() {
    let Ok(player) = avplay() else {
        return;
    };
    let Ok(current) = js::call(&player, "getCurrentStreamInfo", &[]) else {
        return;
    };
    let current: Vec<(String, i32)> = current
        .dyn_ref::<Array>()
        .into_iter()
        .flat_map(Array::iter)
        .filter_map(|track| {
            let index = js::member(&track, "index")?.as_f64()? as i32;
            Some((js::text(&track, "type")?, index))
        })
        .collect();
    super::with(|app| {
        let used = |kind: &str, index: i32| current.iter().any(|(k, i)| k == kind && *i == index);
        let chosen: Vec<Position> = app
            .bands
            .iter()
            .enumerate()
            .filter_map(|(row, band)| match band {
                Band::Part(Part::Row(part)) => Some((row, part)),
                _ => None,
            })
            .flat_map(|(row, part)| {
                part.items
                    .iter()
                    .enumerate()
                    .map(move |(column, item)| (Position { row, column }, &item.leads))
            })
            .filter(|(_, leads)| match leads {
                Leads::Playback(Control::Audio(index)) => used("AUDIO", *index),
                Leads::Playback(Control::Subtitle(index)) => used("TEXT", *index),
                Leads::Playback(Control::NoSubtitles) => {
                    !current.iter().any(|(kind, _)| kind == "TEXT")
                }
                _ => false,
            })
            .map(|(at, _)| at)
            .collect();
        for at in chosen {
            app.choose(at);
        }
    });
}

/// A language as the viewer calls it, from the code a file carries (`eng`,
/// `pt-BR`); `None` when the file does not say, or says something no
/// language has.
fn language(code: &str) -> Option<String> {
    if code.is_empty() || matches!(code, "und" | "mis" | "mul" | "zxx") {
        return None;
    }
    let names = js::global(&["Intl", "DisplayNames"])?
        .dyn_into::<Function>()
        .ok()?;
    let options = Object::new();
    Reflect::set(&options, &"type".into(), &"language".into()).ok()?;
    let arguments = Array::of2(&tr("en", "pt-BR").into(), &options);
    let names = Reflect::construct(&names, &arguments).ok()?;
    let name = js::call(&names, "of", &[code.into()]).ok()?.as_string()?;
    let mut letters = name.chars();
    let first = letters.next()?;
    (name != code).then(|| first.to_uppercase().chain(letters).collect())
}

/// What the player found in the file besides the picture, as controls.
fn tracks(player: &JsValue) -> Vec<Band> {
    let mut audio = Vec::new();
    let mut subtitles = Vec::new();
    let found = js::call(player, "getTotalTrackInfo", &[]).ok();
    for track in found
        .as_ref()
        .and_then(|found| found.dyn_ref::<Array>())
        .into_iter()
        .flat_map(Array::iter)
    {
        let Some(index) = js::member(&track, "index")
            .and_then(|v| v.as_f64())
            .filter(|v| *v >= 0.0 && *v <= f64::from(i32::MAX))
        else {
            continue;
        };
        let index = index as i32;
        let info = js::text(&track, "extra_info")
            .and_then(|info| serde_json::from_str::<serde_json::Value>(&info).ok())
            .unwrap_or_default();
        let spoken = ["language", "track_lang"]
            .into_iter()
            .find_map(|key| language(info.get(key)?.as_str()?.trim()));
        match js::text(&track, "type").as_deref() {
            Some("AUDIO") => {
                let channels = info.get("channels").and_then(|v| match v {
                    serde_json::Value::String(text) => text.parse().ok(),
                    number => number.as_u64().and_then(|n| u32::try_from(n).ok()),
                });
                let otherwise = format!("{} {}", tr("Track", "Faixa"), audio.len() + 1);
                audio.push(link(
                    player::sound(spoken.as_deref(), channels, &otherwise),
                    Leads::Playback(Control::Audio(index)),
                ));
            }
            Some("TEXT") => {
                let otherwise = format!("{} {}", tr("Track", "Faixa"), subtitles.len() + 1);
                subtitles.push(link(
                    spoken.unwrap_or(otherwise),
                    Leads::Playback(Control::Subtitle(index)),
                ));
            }
            _ => {}
        }
    }
    let mut bands = Vec::new();
    // One sound is no choice.
    if audio.len() > 1 {
        bands.push(shaped(tr("Sound", "Áudio").into(), Shape::Track, audio));
    }
    if !subtitles.is_empty() {
        subtitles.insert(
            0,
            link(
                tr("Off", "Desativar").into(),
                Leads::Playback(Control::NoSubtitles),
            ),
        );
        bands.push(shaped(
            tr("Subtitles", "Legendas").into(),
            Shape::Track,
            subtitles,
        ));
    }
    bands
}

fn cancelled() -> String {
    tr("Playback was cancelled.", "Reprodução cancelada.").to_owned()
}

async fn browser_play(ticket: &Ticket, shown: u32) -> Result<Vec<Band>, String> {
    let video = video_element().ok_or_else(|| "Missing video surface.".to_owned())?;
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
        return Err(cancelled());
    }
    if !matches!(result, Some(Ok(_))) {
        stop();
        return Err(failed());
    }
    video.set_hidden(false);
    Ok(controls(Vec::new()))
}

/// Opens a film and gives its controls once it moves: until then the page it
/// was chosen from stays on the screen, so there is no black in between.
pub(super) async fn start(server: &str, ticket: Ticket, shown: u32) -> Result<Vec<Band>, String> {
    if ticket.cookie.is_empty() {
        return browser_play(&ticket, shown).await;
    }
    let here = || super::with(|app| app.shown == shown).unwrap_or(false);
    let player = avplay()?;
    let stream = net::playback_stream(server, &ticket.path, &ticket.cookie).await?;
    if !here() {
        return Err(cancelled());
    }
    let url = stream.url.clone();
    let cookie = stream.cookie.clone();
    STREAM.with(|slot| *slot.borrow_mut() = Some(stream));
    let result = async {
        js::call(&player, "open", &[url.into()]).map_err(|_| {
            tr(
                "The player could not open the film.",
                "O player não conseguiu abrir o filme.",
            )
            .to_owned()
        })?;
        listen(&player, shown)?;
        js::call(
            &player,
            "setStreamingProperty",
            &["COOKIE".into(), cookie.into()],
        )
        .map_err(|_| "The player could not accept the playback credential.".to_owned())?;
        // The whole screen, with the picture in its own shape: without a
        // method the player stretches it to the rectangle.
        js::call(
            &player,
            "setDisplayRect",
            &player::WHOLE_SCREEN.map(JsValue::from),
        )?;
        js::call(
            &player,
            "setDisplayMethod",
            &["PLAYER_DISPLAY_MODE_LETTER_BOX".into()],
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
        .ok_or_else(|| {
            tr(
                "The player did not get the film ready in time.",
                "O player não preparou o filme a tempo.",
            )
            .to_owned()
        })?
        .map_err(|_| {
            tr(
                "The player could not get the film ready.",
                "O player não conseguiu preparar o filme.",
            )
            .to_owned()
        })?;
        if !here() {
            return Err(cancelled());
        }
        js::call(&player, "play", &[]).map_err(|_| {
            tr(
                "The player could not start the film.",
                "O player não conseguiu iniciar o filme.",
            )
            .to_owned()
        })?;
        // The picture comes a moment after the call.
        for _ in 0..50 {
            if moment().is_some_and(|moment| moment.at > 0.0) || !here() {
                break;
            }
            js::sleep(100).await;
        }
        if !here() {
            return Err(cancelled());
        }
        Ok(controls(tracks(&player)))
    }
    .await;
    if result.is_err() && here() {
        stop();
    }
    result
}

/// Moves in the film. Past either end the player refuses, and the film goes
/// on where it is.
fn jump(player: JsValue, by: i32) {
    let method = if by < 0 {
        "jumpBackward"
    } else {
        "jumpForward"
    };
    spawn_local(async move {
        let there = js::answered(|ok, fail| {
            js::call(
                &player,
                method,
                &[
                    by.unsigned_abs().into(),
                    ok.clone().into(),
                    fail.clone().into(),
                ],
            )
            .map(drop)
        });
        let _ = js::within(10_000, there).await;
        tell();
    });
}

pub(super) fn control(control: Control) -> Result<(), String> {
    if let Some(video) = video_element().filter(|v| !v.hidden()) {
        let play = match control {
            Control::Toggle => video.paused(),
            Control::Resume => true,
            Control::Pause => false,
            Control::Jump(by) => {
                let at = video.current_time() + f64::from(by) / 1000.0;
                video.set_current_time(at.max(0.0));
                return Ok(());
            }
            Control::Audio(_) | Control::Subtitle(_) | Control::NoSubtitles | Control::Choose => {
                return Ok(())
            }
        };
        if play {
            let _promise = video.play().map_err(|e| js::describe(&e))?;
        } else {
            video.pause().map_err(|e| js::describe(&e))?;
        }
        return Ok(());
    }
    let player = avplay()?;
    match control {
        Control::Toggle | Control::Pause | Control::Resume => {
            let playing =
                js::call(&player, "getState", &[])?.as_string().as_deref() == Some("PLAYING");
            match (&control, playing) {
                (Control::Pause, false) | (Control::Resume, true) => {}
                (_, true) => drop(js::call(&player, "pause", &[])?),
                (_, false) => drop(js::call(&player, "play", &[])?),
            }
        }
        Control::Jump(by) => jump(player, by),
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
        // Only moves focus, which is the application's.
        Control::Choose => {}
    }
    Ok(())
}

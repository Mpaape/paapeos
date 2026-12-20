//! Fetches catalogue pages and plays an authorized stream through `AVPlay`.
use super::{js, net};
use crate::draw::Band;
use crate::media::{Catalog, Control, Items, Target, Ticket};
use crate::page::{Item, Leads, Part, Row, Shape};
use js_sys::Array;
use wasm_bindgen::{JsCast, JsValue};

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
                                item.subtitle = Some(library.kind);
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
                    link(
                        film.title.clone(),
                        Leads::Media(Target::Film {
                            source: source.clone(),
                            library: library.clone(),
                            item: film.id,
                            title: film.title,
                        }),
                    )
                })
                .collect();
            if let Some(next_offset) = page.next_offset.filter(|next| next > offset) {
                films.push(link(
                    "Next page".into(),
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
                vec![row(title.clone(), films)]
            })
        }
        Target::Film { .. } => Ok(Vec::new()),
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
    let body = serde_json::json!({"library": library, "item": item}).to_string();
    let ticket: Ticket = net::json("POST", &url, Some(&body), token).await?;
    if !ticket.valid() {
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

/// Stop a stream, including one still being prepared.
pub(super) fn stop() {
    if let Ok(player) = avplay() {
        let _ = js::call(&player, "stop", &[]);
        let _ = js::call(&player, "close", &[]);
    }
}

pub(super) async fn start(server: &str, ticket: Ticket, shown: u32) -> Result<Vec<Band>, String> {
    let player = avplay()?;
    let result = async {
        js::call(
            &player,
            "open",
            &[format!("{server}{}", ticket.path).into()],
        )
        .map_err(|_| "The player could not open the stream.".to_owned())?;
        js::call(
            &player,
            "setStreamingProperty",
            &["COOKIE".into(), ticket.cookie.into()],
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
            "Playback".into(),
            vec![link(
                "Pause / resume".into(),
                Leads::Playback(Control::Toggle),
            )],
        )];
        let mut audio = Vec::new();
        let mut subtitles = vec![link("Off".into(), Leads::Playback(Control::NoSubtitles))];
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
            bands.push(row("Subtitles".into(), subtitles));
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
        }
    }
    Ok(())
}

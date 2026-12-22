//! TV title search, film details and explicit acquisition confirmation.
use super::{message, net, show, tr, with, App, Band, Leads, MediaTarget, Part, Place, Position};
use crate::nav::Entry;
use crate::page::{Item, Page, Row, Shape};
use serde::Deserialize;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::HtmlInputElement;

fn action(title: &str, leads: Leads) -> Item {
    Item {
        title: title.into(),
        leads,
        ..Item::default()
    }
}
fn buttons(items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title: String::new(),
        note: None,
        shape: Shape::Panel,
        items,
    }))
}

/// Keep operational queues out of the living room unless Activity was opened.
pub(super) fn home_shelves(page: &mut Page) {
    let mut shelves = Vec::new();
    for part in &page.parts {
        if let Part::Row(row) = part {
            if row.shape == Shape::Poster {
                shelves.push(Part::Row(row.clone()));
            }
        }
    }
    let first = shelves
        .iter()
        .filter_map(|part| {
            if let Part::Row(r) = part {
                Some(r)
            } else {
                None
            }
        })
        .flat_map(|r| &r.items)
        .filter_map(|item| {
            if let Leads::Group(group) = &item.leads {
                Some(group)
            } else {
                None
            }
        })
        .max_by_key(|g| g.items.len())
        .cloned();
    if let Some(mut shelf) = first {
        shelf.items.truncate(7);
        shelf.note = None;
        shelves.push(Part::Row(shelf));
    }
    if !shelves.is_empty() {
        page.parts = shelves;
    }
}

pub(super) fn details(app: &mut App, item: Item) {
    app.title = tr("Details", "Detalhes").to_owned();
    let mut meta = Vec::new();
    meta.extend(item.eyebrow);
    meta.extend(item.footer);
    meta.extend(item.subtitle);
    meta.extend(item.status.map(|(_, label)| label));
    let mut actions = Vec::new();
    let mut description = item.lines.join(" · ");
    match &item.leads {
        Leads::Media(MediaTarget::Film { .. }) => {
            actions.push(action(tr("▶  Play", "▶  Assistir"), item.leads))
        }
        Leads::Request { kind, .. } => {
            let label = if kind == "tv" {
                tr("Request all seasons", "Pedir todas as temporadas")
            } else {
                tr("Request film", "Pedir filme")
            };
            actions.push(action(tr("Cancel", "Cancelar"), Leads::Back));
            actions.push(action(label, item.leads));
        }
        _ => {}
    }
    if actions.is_empty() {
        if description.is_empty() && meta.is_empty() {
            description = tr("No more information.", "Sem outros detalhes.").into();
        }
        actions.push(action(tr("Back", "Voltar"), Leads::Back));
    }
    app.say("");
    app.put(
        vec![
            message(
                &item.title,
                &meta.join("    /    "),
                Some(description),
                false,
            ),
            buttons(actions),
        ],
        true,
        true,
    );
}

pub(super) fn input(app: &mut App) {
    app.title = tr("Requests", "Pedidos").into();
    app.say(tr(
        "Use the onscreen keyboard or type a title.",
        "Use o teclado da TV para buscar por nome.",
    ));
    app.put(
        vec![
            message(
                tr("Find a film or series", "Buscar filme ou série"),
                "",
                None,
                false,
            ),
            buttons(vec![
                action(tr("Search", "Buscar"), Leads::Search),
                action(tr("Back", "Voltar"), Leads::Back),
            ]),
        ],
        true,
        true,
    );
    let Some(host) = app.element("band-0") else {
        return;
    };
    let Ok(field) = app.document.create_element("input") else {
        return;
    };
    let _ = field.set_attribute("id", "request-query");
    let _ = field.set_attribute("type", "search");
    let _ = field.set_attribute("maxlength", "100");
    let _ = field.set_attribute("aria-label", tr("Title", "Título"));
    let _ = field.set_attribute(
        "placeholder",
        tr("Enter a title", "Digite o nome do título"),
    );
    let _ = host.append_child(&field);
    if let Ok(input) = field.dyn_into::<HtmlInputElement>() {
        input.set_value(&app.query);
        let _ = input.focus();
    }
}
pub(super) fn submit_search() {
    let opened = with(|app| {
        let Some(field) = app
            .element("request-query")
            .and_then(|f| f.dyn_into::<HtmlInputElement>().ok())
        else {
            return false;
        };
        let query = field.value().trim().to_owned();
        if !(2..=100).contains(&query.chars().count()) {
            app.say(tr(
                "Type at least two characters.",
                "Digite ao menos duas letras.",
            ));
            let _ = field.focus();
            return false;
        }
        app.query = query.clone();
        app.history.open(Place::Results(query), Position::default());
        true
    });
    if opened == Some(true) {
        show();
    }
}

#[derive(Deserialize)]
struct Search {
    can_request: bool,
    sources: Vec<Source>,
}
#[derive(Deserialize)]
struct Source {
    id: String,
    name: String,
    error: Option<String>,
    items: Vec<Found>,
}
#[derive(Deserialize)]
struct Found {
    id: u64,
    kind: String,
    title: String,
    year: String,
    summary: String,
    state: String,
}

fn results(data: Search) -> Vec<Band> {
    let mut bands = Vec::new();
    for source in data.sources {
        if let Some(error) = source.error {
            bands.push(message(&source.name, &error, None, true));
            continue;
        }
        let items: Vec<_> = source
            .items
            .into_iter()
            .map(|entry| {
                let can = data.can_request
                    && entry.state == "missing"
                    && matches!(entry.kind.as_str(), "movie" | "tv");
                let label = match entry.state.as_str() {
                    "available" => tr("In library", "Na biblioteca"),
                    "requested" => tr("Already requested", "Já solicitado"),
                    "partial" => tr("Partially available", "Disponível em parte"),
                    "missing" if can => tr("Request", "Pedir"),
                    "missing" => tr("Permission required", "Sem permissão para pedir"),
                    _ => tr("Unavailable", "Indisponível"),
                };
                let kind = if entry.kind == "tv" {
                    tr("Series", "Série")
                } else {
                    tr("Film", "Filme")
                };
                Item {
                    title: entry.title,
                    eyebrow: Some(entry.year),
                    subtitle: Some(format!("{kind} · {label}")),
                    lines: vec![entry.summary],
                    leads: if can {
                        Leads::Request {
                            source: source.id.clone(),
                            id: entry.id,
                            kind: entry.kind,
                        }
                    } else {
                        Leads::Nowhere
                    },
                    ..Item::default()
                }
            })
            .collect();
        if !items.is_empty() {
            bands.push(Band::Part(Part::Row(Row {
                title: source.name,
                note: None,
                shape: Shape::Line,
                items,
            })));
        }
    }
    if bands.is_empty() {
        bands.push(message(
            tr("No results", "Sem resultados"),
            tr(
                "Check the title or request service.",
                "Confira o nome ou o serviço de pedidos.",
            ),
            None,
            false,
        ));
    }
    bands
}

pub(super) async fn search(shown: u32, server: String, query: String, token: Option<String>) {
    let encoded = js_sys::encode_uri_component(&query)
        .as_string()
        .unwrap_or_default();
    let url = format!("{server}/api/v1/media/requests/search?q={encoded}");
    let reply = net::json::<Search>("GET", &url, None, token.as_deref()).await;
    with(|app| {
        if app.shown != shown {
            return;
        }
        if matches!(reply, Err(net::Failure::Status(403, _))) {
            app.account.refuse(Entry::Request);
        }
        let bands = match reply {
            Ok(data) => results(data),
            Err(net::Failure::Status(404, _)) => vec![message(
                "Seerr",
                tr(
                    "Update the server to enable requests.",
                    "Atualize o servidor para habilitar pedidos.",
                ),
                None,
                true,
            )],
            Err(error) => vec![message("Seerr", &error.words().0, None, true)],
        };
        app.say(tr(
            "Select a result to see its details.",
            "Selecione um título para ver os detalhes.",
        ));
        app.put(bands, true, true);
    });
}

pub(super) fn submit(request: Leads) {
    let Leads::Request { source, kind, id } = request else {
        return;
    };
    let Some(Some((shown, server, token))) = with(|app| {
        let server = app.settings.server.clone()?;
        let token = app.settings.credential.clone()?;
        if !server.starts_with("https://") {
            return None;
        }
        app.shown += 1;
        app.put(
            vec![message(
                "Seerr",
                tr("Sending request…", "Enviando pedido…"),
                None,
                false,
            )],
            true,
            true,
        );
        Some((app.shown, server, token))
    }) else {
        with(|app| {
            app.say(tr(
                "Approve this device on HTTPS first.",
                "Autorize o dispositivo em HTTPS para pedir.",
            ))
        });
        return;
    };
    spawn_local(async move {
        let source = js_sys::encode_uri_component(&source)
            .as_string()
            .unwrap_or_default();
        let url = format!("{server}/api/v1/media/requests/{source}");
        let body = serde_json::json!({"id":id,"kind":kind,"confirm":true,"all_seasons":kind=="tv"})
            .to_string();
        let answer = net::text("POST", &url, Some(&body), Some(&token), None).await;
        with(|app| {
            if app.shown != shown {
                return;
            }
            let state = match answer {
                Ok((200..=299, text)) => serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|v| v.get("state")?.as_str().map(str::to_owned)),
                _ => None,
            };
            let label = match state.as_deref() {
                Some("requested") => tr("Requested", "Pedido registrado"),
                Some("available") => tr("Already in library", "Já está na biblioteca"),
                Some("partial") => tr("Partially available", "Disponível em parte"),
                _ => tr(
                    "Request not confirmed. Check its status before retrying.",
                    "Pedido sem confirmação. Consulte o estado antes de tentar de novo.",
                ),
            };
            app.put(
                vec![
                    message("Seerr", label, None, state.is_none()),
                    buttons(vec![action(tr("Back", "Voltar"), Leads::Back)]),
                ],
                true,
                true,
            );
        });
    });
}

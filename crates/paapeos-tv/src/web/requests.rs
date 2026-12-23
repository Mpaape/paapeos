//! TV title search, film details and explicit acquisition confirmation.
use super::{
    games, message, net, no_house, show as show_again, sign_out, tr, with, App, Ask, Band, Leads,
    MediaTarget, Part, Place, Position,
};
use crate::draw;
use crate::focus::Key;
use crate::nav::{Entry, Whoami};
use crate::page::{Item, PictureRef, Row, Shape};
use crate::search::{self as rules, Asking, Everywhere};
use crate::watch::insecure;
use std::cell::{Cell, RefCell};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::spawn_local;
use web_sys::{HtmlElement, HtmlInputElement};

thread_local! {
    /// The answers on the screen: they stay until others come.
    static FOUND: RefCell<Vec<Band>> = const { RefCell::new(Vec::new()) };
    /// Counts what was searched, so that an earlier answer is dropped.
    static TURN: Cell<u32> = const { Cell::new(0) };
    /// The letter focus left for the answers.
    static LEFT_AT: Cell<Option<Position>> = const { Cell::new(None) };
}

pub(super) fn action(title: &str, leads: Leads) -> Item {
    Item {
        title: title.into(),
        leads,
        ..Item::default()
    }
}
pub(super) fn buttons(items: Vec<Item>) -> Band {
    Band::Part(Part::Row(Row {
        title: String::new(),
        note: None,
        shape: Shape::Panel,
        items,
    }))
}

pub(super) fn details(app: &mut App, item: Item) {
    let mut meta = Vec::new();
    meta.extend(item.eyebrow);
    meta.extend(item.footer);
    meta.extend(item.subtitle);
    meta.extend(item.status.map(|(_, label)| label));
    app.title.clone_from(&item.title);
    let mut actions = Vec::new();
    let mut description = item.lines.join(" · ");
    match &item.leads {
        Leads::Media(MediaTarget::Film { .. }) => actions.push(action(tr().play_glyph, item.leads)),
        // Asking always fails there: who can change that is said instead.
        Leads::Request { .. } if !app.settings.server.as_deref().is_some_and(rules::may_ask) => {
            description = insecure(tr()).to_owned();
        }
        Leads::Request { kind, .. } => {
            let label = if kind == "tv" {
                tr().request_all_seasons
            } else {
                tr().request_film
            };
            actions.push(action(tr().cancel, Leads::Back));
            actions.push(action(label, item.leads));
        }
        _ => {}
    }
    if actions.is_empty() {
        if description.is_empty() && meta.is_empty() {
            description = tr().no_more_information.into();
        }
        actions.push(action(tr().back, Leads::Back));
    }
    app.say("");
    let mut bands = vec![
        message(
            &item.title,
            &meta.join("    /    "),
            Some(description),
            false,
        ),
        buttons(actions),
    ];
    // The poster, whatever picture the tile had.
    bands.extend(item.picture.map(|picture| Band::Portrait {
        title: item.title,
        picture: PictureRef {
            kind: "poster",
            width: 320,
            ..picture
        },
    }));
    app.put(bands, true, true);
    // Under the bar of places.
    if let Some(words) = app.element("band-1") {
        let _ = words.class_list().add_1("synopsis");
    }
}

/// What one person searched for is not the next one's to see.
pub(super) fn forget() {
    next_turn();
    FOUND.with_borrow_mut(Vec::clear);
    LEFT_AT.set(None);
}

/// Draws the search: the field and the letters, with the answers beside.
pub(super) fn show(app: &mut App) -> Option<Ask> {
    // Only somebody signed in may search: that comes before any letter.
    let nobody = app.account.who().is_some_and(Whoami::nobody);
    if let Some(server) = app.settings.server.clone().filter(|_| nobody) {
        if app.settings.credential.is_none() {
            sign_out(app, &server);
            return Some(Ask::Work(Box::pin(async { show_again() })));
        }
    }
    app.title = tr().search.into();
    app.say("");
    if app.query.chars().count() < 2 {
        FOUND.with_borrow_mut(Vec::clear);
    }
    let fresh = app.restore.is_none();
    draw_search(app, true);
    if fresh {
        // The first letter.
        if let Some(row) = first(app, Shape::Letters) {
            app.focus.go(Position { row, column: 0 });
            app.show_focus();
        }
    }
    // Asked again: what was requested meanwhile says so.
    let (server, turn) = (app.settings.server.clone()?, next_turn());
    let query = app.query.trim().to_owned();
    let token = app.settings.credential.clone();
    (query.chars().count() >= 2).then(|| {
        let work = search(app.shown, server, query, token, turn, false);
        Ask::Work(Box::pin(work))
    })
}

fn next_turn() -> u32 {
    TURN.set(TURN.get().wrapping_add(1));
    TURN.get()
}

/// The first row of a shape.
pub(super) fn first(app: &App, shape: Shape) -> Option<usize> {
    app.bands
        .iter()
        .position(|band| matches!(band, Band::Part(Part::Row(row)) if row.shape == shape))
}

pub(super) fn field(app: &App) -> Option<HtmlInputElement> {
    app.element("request-query")?.dyn_into().ok()
}

/// The first row of the answers, beside the letters.
fn beside(app: &App) -> Option<usize> {
    [Shape::Cover, Shape::Game, Shape::Best]
        .into_iter()
        .find_map(|shape| first(app, shape))
}

fn draw_search(app: &mut App, fresh: bool) {
    let mut bands = rules::keyboard(tr());
    let tops = FOUND.with_borrow(|found| {
        bands.extend(found.iter().cloned());
        rules::tops(found)
    });
    app.put(bands, fresh, true);
    // The answers stand beside the letters, each where the one before ends.
    let above = app.bands.len() - tops.len();
    for (row, top) in (above..).zip(tops) {
        let band = app.element(&draw::band_id(row));
        if let Some(band) = band.and_then(|band| band.dyn_into::<HtmlElement>().ok()) {
            let _ = band.style().set_property("top", &format!("{top}rem"));
        }
    }
    app.show_focus();
    put_field(app, "search", tr().title, tr().type_a_title, &app.query);
}

/// Puts a field to write in where the first thing of the shape is. It is a
/// real one, so that the television's keyboard, and a telephone's, write in
/// it too.
pub(super) fn put_field(app: &App, kind: &str, label: &str, placeholder: &str, value: &str) {
    let host = first(app, Shape::Field)
        .and_then(|row| app.element(&draw::item_id(Position { row, column: 0 })));
    let (Some(host), Ok(input)) = (host, app.document.create_element("input")) else {
        return;
    };
    let _ = input.set_attribute("id", "request-query");
    let _ = input.set_attribute("type", kind);
    let longest = if kind == "search" { "100" } else { "270" };
    let _ = input.set_attribute("maxlength", longest);
    let _ = input.set_attribute("aria-label", label);
    let _ = input.set_attribute("placeholder", placeholder);
    let _ = host.append_child(&input);
    if let Ok(input) = input.dyn_into::<HtmlInputElement>() {
        input.set_value(value);
    }
}

/// Opens the field to be written in.
pub(super) fn edit() {
    with(|app| {
        if let Some(field) = field(app) {
            let _ = field.focus();
        }
    });
}

/// What was written in the field is searched for.
pub(super) fn submit_search() {
    with(|app| {
        let Some(input) = field(app) else { return };
        let query = input.value().trim().to_owned();
        app.query = query.clone();
        if !(2..=100).contains(&query.chars().count()) {
            app.say(tr().type_at_least_two_characters);
            return;
        }
        let _ = input.blur();
        send(app, query);
    });
}

/// The key that searches was chosen.
pub(super) fn see_results() {
    with(|app| {
        let query = app.query.trim().to_owned();
        if query.chars().count() < 2 {
            app.say(tr().type_at_least_two_characters);
            return;
        }
        app.say("");
        send(app, query);
    });
}

/// A key of the search's own letters was chosen: it only writes.
pub(super) fn write(key: &Leads) {
    with(|app| {
        let Some(query) = rules::typed(&app.query, key) else {
            return;
        };
        app.query = query;
        app.say("");
        // The answers of a search still under way are for other letters: they
        // would take the focus from the keys.
        next_turn();
        if app.query.trim().chars().count() < 2 {
            FOUND.with_borrow_mut(Vec::clear);
        }
        draw_search(app, false);
    });
}

/// Searches, and gives the answers the focus when they come.
fn send(app: &mut App, query: String) {
    let Some(server) = app.settings.server.clone() else {
        app.put(vec![no_house()], true, true);
        return;
    };
    let (shown, turn) = (app.shown, next_turn());
    let token = app.settings.credential.clone();
    spawn_local(search(shown, server, query, token, turn, true));
}

async fn search(
    shown: u32,
    server: String,
    query: String,
    token: Option<String>,
    turn: u32,
    take: bool,
) {
    let encoded = js_sys::encode_uri_component(&query)
        .as_string()
        .unwrap_or_default();
    let [everywhere, asking] = rules::routes(&server, &encoded);
    let mut reply = net::json::<Everywhere>("GET", &everywhere, None, token.as_deref()).await;
    if matches!(reply, Err(net::Failure::Status(status, _)) if rules::falls_back(status)) {
        reply = net::json::<Asking>("GET", &asking, None, token.as_deref())
            .await
            .map(|ask| Everywhere {
                house: Vec::new(),
                ask,
            });
    }
    let games = games::find(&server, &encoded, token.as_deref()).await;
    let sign_in = with(|app| {
        if app.shown != shown || TURN.get() != turn {
            return false;
        }
        // Whoever may only look for games still finds them.
        if matches!(reply, Err(net::Failure::Status(403, _))) && games.is_none() {
            app.account.refuse(Entry::Request);
        }
        if matches!(reply, Err(net::Failure::Status(401, _))) {
            sign_out(app, &server);
            return true;
        }
        let bands = match reply {
            Ok(data) => rules::answers(&data, games, tr()),
            Err(net::Failure::Status(403 | 404, _)) if games.is_some() => {
                rules::answers(&Everywhere::default(), games, tr())
            }
            Err(net::Failure::Status(404, _)) => vec![rules::no_asking(tr())],
            // Beside the letters, which stay to be written with.
            Err(error) => {
                let said = super::failure::line("search", &error);
                let mut bands = games
                    .filter(|games| *games != crate::games::Found::default())
                    .map(|games| rules::answers(&Everywhere::default(), Some(games), tr()))
                    .unwrap_or_default();
                bands.push(message("", &said, None, true));
                bands
            }
        };
        FOUND.set(bands);
        // While the field is written in, it is not drawn anew.
        let writing = app
            .document
            .active_element()
            .is_some_and(|element| element.id() == "request-query");
        if !writing {
            draw_search(app, false);
            if let Some(row) = beside(app).filter(|_| take) {
                app.focus.go(Position { row, column: 0 });
                app.show_focus();
            }
        }
        false
    });
    if sign_in == Some(true) {
        show_again();
    }
}

/// The arrows between the letters, at the left, and the answers beside them:
/// `false` for a key that moves as anywhere else.
pub(super) fn across(app: &mut App, key: Key) -> bool {
    if *app.history.current() != Place::Search {
        return false;
    }
    let (Some(at), Some(side)) = (app.focus.position(), beside(app)) else {
        return false;
    };
    let keys = first(app, Shape::Field);
    let to = match key {
        Key::Right
            if keys.is_some_and(|top| at.row >= top)
                && at.row < side
                && at.column + 1 == app.bands[at.row].length() =>
        {
            LEFT_AT.set(Some(at));
            Position {
                row: side,
                column: 0,
            }
        }
        Key::Left if at.row >= side && at.column == 0 => {
            let left = LEFT_AT.get().filter(|left| left.row < side);
            let Some(left) = left.or_else(|| keys.map(|row| Position { row, column: 0 })) else {
                return false;
            };
            left
        }
        // Over the answers there is only the bar.
        Key::Up if at.row == side => Position {
            row: 0,
            column: app.bands.first().map_or(0, Band::start),
        },
        _ => return false,
    };
    if app.focus.go(to) {
        app.show_focus();
    }
    true
}

pub(super) fn submit(request: Leads) {
    let Leads::Request { source, kind, id } = request else {
        return;
    };
    let Some(Some((shown, server, token))) = with(|app| {
        let server = app
            .settings
            .server
            .clone()
            .filter(|at| rules::may_ask(at))?;
        let token = app.settings.credential.clone()?;
        app.shown += 1;
        app.put(
            vec![message(tr().requests, tr().sending_request, None, false)],
            true,
            true,
        );
        Some((app.shown, server, token))
    }) else {
        with(|app| app.say(tr().sign_in_to_ask));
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
        let sign_in = with(|app| {
            if app.shown != shown {
                return false;
            }
            if matches!(answer, Ok((401, _))) {
                sign_out(app, &server);
                return true;
            }
            let (status, state) = match answer {
                Ok((status @ 200..=299, text)) => (
                    Some(status),
                    serde_json::from_str::<serde_json::Value>(&text)
                        .ok()
                        .and_then(|v| v.get("state")?.as_str().map(str::to_owned)),
                ),
                Ok((status, _)) => (Some(status), None),
                Err(_) => (None, None),
            };
            let label = match state.as_deref() {
                Some("requested") => tr().requested,
                Some("available") => tr().already_in_library,
                Some("partial") => tr().partially_available,
                _ => rules::refusal(status, tr()),
            };
            app.put(
                vec![
                    message(tr().requests, label, None, state.is_none()),
                    buttons(vec![action(tr().back, Leads::Back)]),
                ],
                true,
                true,
            );
            false
        });
        if sign_in == Some(true) {
            show_again();
        }
    });
}

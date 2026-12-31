//! A house to walk through: what its server answers about its media, with
//! invented titles and pictures drawn for them. The pictures are the files
//! beside this one, named after the item and the kind.

use base64::Engine as _;
use serde_json::{json, Value};
use std::path::Path;

/// The answer to a path of the API; `None` for a route there is not.
pub fn answer(path: &str) -> Option<String> {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let route = route.strip_prefix("/api/v1/media/")?;
    let answer = match route {
        "home" => home(&episodes(2)[4]),
        "catalog/films/titles/series" => json!({"items": series(), "next_offset": null}),
        "catalog/films/titles/movies" if query.contains("offset=0&") => {
            json!({"items": films(), "next_offset": 30})
        }
        "catalog/films/titles/movies" => {
            json!({"items": [film("farol", "Baía Escura", 2019, 97)], "next_offset": null})
        }
        "catalog/films/title/km94" => json!({"title": films()[0], "children": []}),
        "catalog/films/title/luas" => json!({
            "title": series()[0],
            "next": episodes(2)[4],
            "children": [season(1, 10, 0), season(2, 8, 4)],
        }),
        "catalog/films/title/luas-1" => {
            json!({"title": season(1, 10, 0), "children": episodes(1)})
        }
        "catalog/films/title/luas-2" => {
            json!({"title": season(2, 8, 4), "next": episodes(2)[4], "children": episodes(2)})
        }
        "catalog/films/pictures" => pictures(query, str::to_owned),
        "catalog/asks/pictures" => pictures(query, manager_file),
        _ => return None,
    };
    Some(answer.to_string())
}

/// The person's menu of the house: Games before the media, both on.
pub fn menu() -> String {
    json!({"groups": [{"id": "media", "name": "Media", "places": [
        {"key": "s:games", "name": "Games", "on": true, "stands_for": ["games"]},
        {"key": "m:media", "name": "Media", "on": true, "stands_for": ["media"]},
    ]}]})
    .to_string()
}

/// The same menu with the media module turned off.
pub fn menu_without_media() -> String {
    json!({"groups": [{"id": "media", "name": "Media", "places": [
        {"key": "s:games", "name": "Games", "on": true, "stands_for": ["games"]},
        {"key": "m:media", "name": "Media", "on": false, "stands_for": ["media"]},
    ]}]})
    .to_string()
}

/// The home of the house with a film that was begun presented large.
pub fn home_with_a_film() -> String {
    home(&films()[0]).to_string()
}

fn home(hero: &Value) -> Value {
    let begun = |id: &str, series: &str, season: u32, episode: u32, minutes: u64, left: u64| {
        json!({"id": id, "kind": "episode", "title": "", "library": "series", "series": series,
               "series_id": id, "season": season, "episode": episode, "minutes": minutes,
               "position_secs": (minutes - left) * 60, "pictures": ["poster", "still"]})
    };
    let mut next = begun("vale-4-1", "Vale do Eco", 4, 1, 45, 0);
    next["position_secs"] = Value::Null;
    json!({
        "hero": {"source": "films", "title": hero},
        "shelves": [
            {"id": "continue", "kind": "continue", "source": "films", "title": null,
             "library": null, "more": false, "items": [
                begun("raposa-1-7", "A Raposa e o Relógio", 1, 7, 24, 11),
                films()[0],
                begun("trem-1-3", "Relâmpago em Agosto", 1, 3, 47, 40),
                next,
                episodes(2)[4]]},
            {"id": "films/series", "kind": "library", "source": "films", "title": "Series",
             "library": "series", "library_kind": "show", "items": series(), "more": false},
            {"id": "films/movies", "kind": "library", "source": "films", "title": "Films",
             "library": "movies", "library_kind": "movie", "items": films(), "more": true},
        ],
        "sources": [{"id": "films", "name": "Living room", "error": null}],
    })
}

fn film(id: &str, title: &str, year: u32, minutes: u32) -> Value {
    json!({"id": id, "kind": "film", "title": title, "library": "movies", "year": year,
           "minutes": minutes, "watched": false, "pictures": ["poster"]})
}

fn films() -> Vec<Value> {
    let mut road = film("km94", "Quilômetro 94", 2021, 114);
    road["position_secs"] = json!(66 * 60);
    road["pictures"] = json!(["poster", "backdrop"]);
    road["summary"] = json!("A lorry, a night, and a sign that was not there yesterday.");
    let mut dish = film("satelite", "Satélite 12", 2026, 102);
    dish["watched"] = json!(true);
    vec![road, dish]
}

fn series() -> Vec<Value> {
    let one = |id: &str, title: &str, year: u32, unwatched: u32| {
        json!({"id": id, "kind": "series", "title": title, "library": "series", "year": year,
               "unwatched": unwatched, "pictures": ["poster"]})
    };
    let mut moons = one("luas", "Três Luas de Vidro", 2025, 4);
    moons["pictures"] = json!(["poster", "backdrop"]);
    moons["summary"] = json!(
        "A mapmaker goes back to the village she grew up in and finds, on the wall of the \
         house, the map of a sea that is gone."
    );
    vec![
        moons,
        one("raposa", "A Raposa e o Relógio", 2024, 6),
        one("trem", "Relâmpago em Agosto", 2023, 5),
        one("vale", "Vale do Eco", 2020, 0),
        one("nuvens", "O Correio das Nuvens", 2026, 12),
    ]
}

fn season(number: u32, children: u32, unwatched: u32) -> Value {
    json!({"id": format!("luas-{number}"), "kind": "season", "title": format!("Season {number}"),
           "series": "Três Luas de Vidro", "series_id": "luas", "library": "series",
           "season": number, "children": children, "unwatched": unwatched,
           "pictures": ["poster"]})
}

fn episodes(season: u32) -> Vec<Value> {
    let first = [
        "Sand",
        "The ferry",
        "Salt",
        "Low tide",
        "A letter",
        "Glass",
        "Fog",
        "The key",
        "North",
        "Home",
    ];
    let second = [
        "The return",
        "Ink",
        "A door in the dunes",
        "The six o'clock train",
        "The map on the wall",
        "Who lights the lighthouse",
        "The camp",
        "A signal from far away",
    ];
    let (names, watched): (&[&str], usize) = if season == 1 {
        (&first, 10)
    } else {
        (&second, 4)
    };
    let lengths = [52, 49, 50, 47, 48, 51, 46, 58, 50, 61];
    names
        .iter()
        .zip(lengths)
        .enumerate()
        .map(|(at, (name, minutes))| {
            let number = at + 1;
            let mut episode = json!({
                "id": format!("luas-{season}-{number}"), "kind": "episode", "title": name,
                "library": "series", "series": "Três Luas de Vidro", "series_id": "luas",
                "season": season, "episode": number, "minutes": minutes,
                "watched": at < watched, "pictures": ["still"]});
            if (season, number) == (2, 5) {
                episode["position_secs"] = json!(25 * 60);
            }
            episode
        })
        .collect()
}

/// What was asked for, followed: the film comes down, then it is there.
pub fn followed(arrived: bool) -> String {
    let asked = |id: &str, title: &str, state: &str| {
        json!({"id": format!("asks/{id}"), "source": "asks", "kind": "movie", "title": title,
               "year": "2021", "state": state, "percent": null, "eta_secs": null,
               "reason": null, "detail": null, "asked_by": "ana",
               "asked_at": "2026-12-20T18:00:00Z", "tmdb": null, "tvdb": null, "open": null,
               "picture": wanted(&format!("movie-{id}"))})
    };
    let mut film = asked("1", "Quilômetro 94", "downloading");
    if arrived {
        film["state"] = json!("available");
        film["open"] = json!({"source": "films", "item": "km94"});
    } else {
        film["percent"] = json!(37);
        film["eta_secs"] = json!(1260);
    }
    let mut stuck = asked("2", "Baía Escura", "stuck");
    stuck["reason"] = json!("stalled");
    stuck["detail"] = json!("The download has no peers.");
    let searching = asked("3", "O Correio das Nuvens", "searching");
    json!({"can_request": true, "items": [film, stuck, searching], "errors": []}).to_string()
}

/// The page of the episode to watch next, with the ids of its series.
pub fn episode() -> String {
    let mut title = episodes(2)[4].clone();
    title["ids"] = json!({"tvdb": 12345});
    json!({"title": title, "children": []}).to_string()
}

/// What the subtitle manager says of that episode: without Portuguese until
/// it was asked for.
pub fn subtitles(found: bool) -> String {
    let language =
        |code: &str, name: &str| json!({"code": code, "name": name, "forced": false, "hi": false});
    let asks = if found {
        json!([{"code": "pt", "state": "found"}])
    } else {
        json!([])
    };
    json!({"sources": [{"id": "subs", "name": "Subtitles", "known": true,
        "has": [language("en", "English")], "missing": [language("pt", "Portuguese")],
        "asks": asks, "can_ask": true, "error": null}]})
    .to_string()
}

/// What one search over the whole house answers: what it has, and what can
/// be asked for.
pub fn everywhere() -> String {
    let ask: Value = serde_json::from_str(&search()).expect("what can be asked for");
    json!({"house": [{"source": "films", "name": "Films", "items": series(), "error": null}],
           "ask": ask})
    .to_string()
}

/// The same, of a server that tells one title before it is asked for.
pub fn everywhere_told() -> String {
    let mut found: Value = serde_json::from_str(&everywhere()).expect("what was found");
    found["ask"]["sources"][0]["tells_titles"] = json!(true);
    found.to_string()
}

/// One series before it is asked for: two seasons of it are missing.
pub fn askable() -> String {
    let season = |number: u32, state: &str| json!({"number": number, "episodes": 8, "date": "2026-02-04", "state": state});
    json!({"id": 1, "kind": "tv", "title": "O Correio das Nuvens", "year": "2026",
        "summary": "Letters that fall from the sky, and somebody who delivers them.",
        "state": "partial", "date": "2099-01-14", "can_request": true,
        "seasons": [season(1, "available"), season(2, "requested"), season(3, "missing"),
            season(4, "missing")],
        "subtitles": [{"code": "pt", "name": "Portuguese"}, {"code": "es", "name": "Spanish"}]})
    .to_string()
}

/// What was asked for there, until it is taken back.
pub fn asked_for(cancelled: bool) -> String {
    let asked = |id: &str, kind: &str, title: &str, state: &str| {
        json!({"id": format!("asks/{id}"), "source": "asks", "kind": kind, "title": title,
               "year": "2026", "state": state, "asked_by": "ana", "open": null})
    };
    let mut series = asked("1", "tv", "O Correio das Nuvens", "downloading");
    series["percent"] = json!(12);
    series["seasons"] = json!([3]);
    series["date"] = json!("2099-01-14");
    series["subtitle"] = json!({"code": "pt", "state": "waiting"});
    series["can_cancel"] = json!(true);
    // A film of the same name, a part of which cannot be: another request.
    let film = asked("2", "movie", "O Correio das Nuvens", "searching");
    let mut part = asked("3", "tv", "Três Luas de Vidro", "partial");
    part["open"] = json!({"source": "films", "item": "luas"});
    let items = if cancelled {
        vec![film, part]
    } else {
        vec![series, film, part]
    };
    json!({"can_request": true, "items": items, "errors": []}).to_string()
}

/// Where the server serves the poster of a title the house does not have.
fn wanted(item: &str) -> String {
    format!("/api/v1/media/requests/asks/picture/{item}?kind=poster&width=320")
}

/// The file of a title of the request manager. The best answer and the title
/// that is stuck have theirs; of `tv-3` the manager serves none.
fn manager_file(item: &str) -> String {
    match item {
        "movie-1" => "km94",
        "movie-2" => "farol",
        "movie-3" | "tv-1" => "nuvens",
        "tv-2" => "luas",
        "tv-4" => "raposa",
        "tv-5" => "trem",
        "tv-6" => "satelite",
        _ => "none",
    }
    .to_owned()
}

/// What a search for a title to ask for answers.
pub fn search() -> String {
    let entry = |id: u64, title: &str, state: &str| {
        json!({"id": id, "kind": "tv", "title": title, "year": "2026", "state": state,
               "picture": wanted(&format!("tv-{id}")),
               "open": null,
               "summary": "Letters that fall from the sky, and somebody who delivers them."})
    };
    let mut here = entry(2, "Três Luas de Vidro", "available");
    here["open"] = json!({"source": "films", "item": "luas"});
    json!({"can_request": true, "sources": [{"id": "asks", "name": "Requests", "url": null,
    "error": null, "items": [
        entry(1, "O Correio das Nuvens", "missing"),
        here,
        entry(3, "Vale do Eco", "available"),
        entry(4, "A Raposa e o Relógio", "requested"),
        entry(5, "Relâmpago em Agosto", "partial"),
        entry(6, "Satélite 12", "missing"),
    ]}]})
    .to_string()
}

/// The pictures asked for, as the server gives them: together, as text.
/// `file` names the file of an item.
fn pictures(query: &str, file: impl Fn(&str) -> String) -> Value {
    let value = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .unwrap_or_default()
    };
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/house");
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for item in value("items").split(',') {
        match std::fs::read(here.join(format!("{}.{}.webp", file(item), value("kind")))) {
            Ok(bytes) => found.push(json!({
                "item": item,
                "type": "image/webp",
                "data": base64::engine::general_purpose::STANDARD.encode(bytes),
            })),
            Err(_) => missing.push(item),
        }
    }
    json!({"pictures": found, "missing": missing})
}

/// The covers of the games, by their number in the library: the drawings of
/// the house's films.
const COVERS: [(&str, &str); 4] = [
    ("1", "satelite"),
    ("2", "nuvens"),
    ("3", "farol"),
    ("4", "trem"),
];

/// A game as a poster of the server's screens, with its cover.
fn game(title: &str, id: u32) -> Value {
    json!({"title": title, "eyebrow": "Game Boy", "lines": [], "meters": [],
           "url": format!("https://games.example.org/rom/{id}"),
           "image": format!("/api/v1/games/library/{id}/cover")})
}

fn shelf(games: &[Value]) -> Value {
    json!({"module": "apps", "title": "Game library", "blocks": [
        {"type": "cards", "title": "", "style": "poster", "cards": games}
    ]})
}

/// One row of the table of gaming computers, as the server writes it.
fn computer(id: &str, name: &str, health: &str, state: &str, wake: bool) -> Value {
    let wake = if wake {
        json!({"type": "command", "label": "Wake", "command":
               {"action": "call", "id": "gaming_wake", "arguments": {"computer": id}}})
    } else {
        json!({"type": "empty"})
    };
    json!([
        {"type": "text", "text": name},
        {"type": "status", "health": health, "label": state},
        {"type": "link", "text": "Play", "url": format!("/games/computers/{id}/play")},
        wake,
    ])
}

/// What the server of a house with games answers about them, its
/// computers and the applications' screen; `None` for the rest.
pub fn games(path: &str) -> Option<String> {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let answer = match route.strip_prefix("/api/v1/")? {
        "games/ui" => json!({"module": "apps", "title": "Games", "blocks": [
            {"type": "cards", "title": "Added lately", "style": "poster",
             "cards": [game("Echo Dungeon", 4)]},
            {"type": "table", "title": "Gaming computers",
             "columns": [{"label": "Computer", "numeric": false}], "rows": [
                computer("tower", "Living room computer", "unknown", "Off", true),
                computer("attic", "Attic computer", "unknown", "Off", false),
                computer("den", "Game server", "up", "Free", false),
                computer("cellar", "Cellar computer", "degraded", "Waking", false),
            ]},
        ]}),
        "games/library/ui" if query.starts_with("favourites=true") => {
            shelf(&[game("Glass Castle", 1)])
        }
        "games/library/ui" => shelf(&[
            game("Glass Castle", 1),
            game("Super Yard", 2),
            game("Orbit 7", 3),
            game("Echo Dungeon", 4),
        ]),
        "games/library/covers" => {
            let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/house");
            let asked = query.strip_prefix("ids=").unwrap_or_default();
            let found: Vec<Value> = asked
                .split(',')
                .filter_map(|id| {
                    let (_, drawing) = COVERS.iter().find(|(known, _)| *known == id)?;
                    let bytes = std::fs::read(here.join(format!("{drawing}.poster.webp"))).ok()?;
                    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                    Some(json!({"item": id, "type": "image/webp", "data": data}))
                })
                .collect();
            json!({"pictures": found, "missing": []})
        }
        "games/computers" => json!({"computers": [{
            "id": "tower", "name": "Living room computer", "address": "192.0.2.40:47989",
            "program": "Client", "apps": [], "may_wake": true, "waking": false,
            "state": {"state": "ready", "data": {"status": "free", "client_id": "host-1"}},
        }, {
            "id": "cellar", "name": "Cellar computer", "address": "192.0.2.41:47989",
            "program": "Client", "apps": [], "may_wake": false, "waking": true,
            "state": {"state": "ready", "data": {"status": "off", "client_id": null}},
        }]}),
        "actions/gaming_wake" => json!({"operation": operation("running"), "replayed": false}),
        "operations/op-0000000000000001" => operation("succeeded"),
        "services" => json!([{"id": "videos", "name": "Videos", "adapter": "videos",
            "capabilities": ["video-links"], "modules": ["media"], "url": null,
            "runs_on": null, "health": "unknown"}]),
        "ui/apps" => json!({"module": "apps", "title": "Apps", "blocks": [
            {"type": "cards", "title": "Followed", "style": "panel", "cards": [
                {"title": "A talk", "lines": [], "meters": [],
                 "url": "https://videos.example.org/watch/1"},
            ]},
        ]}),
        _ => return None,
    };
    Some(answer.to_string())
}

/// Two gaming computers, one in use and one asleep, that have one game, and
/// another game of the second alone.
#[derive(Default)]
pub struct Choice {
    /// The game runs on the second for this television.
    playing: bool,
    /// The second was woken.
    awake: bool,
}

impl Choice {
    /// What the server answers of it; `None` for the rest of the house.
    pub fn answer(&mut self, path: &str, sent: &str) -> Option<String> {
        let answer = match path.split('?').next()?.strip_prefix("/api/v1/")? {
            "games/ui" => {
                let mut screen: Value = serde_json::from_str(&games("/api/v1/games/ui")?).ok()?;
                let card = |id: &str, name: &str, text: &str| {
                    json!({"title": name, "subtitle": text, "lines": [], "meters": [],
                           "target": {"kind": "game_play", "game": id}})
                };
                let row = json!({"type": "cards", "title": "On your gaming computers",
                "style": "poster", "cards": [
                    card("rally", "Rally", self.sentence()),
                    card("chess", "Chess", self.sentence()),
                ]});
                screen["blocks"].as_array_mut()?.insert(0, row);
                screen
            }
            "games/play" => {
                let attic = |app: u32| {
                    json!({"id": "attic", "name": "Attic computer", "app": app,
                           "reason": self.reason(), "text": self.sentence(),
                           "may_release": self.playing})
                };
                let tile = |id: &str, name: &str, computers: Value| {
                    json!({"id": id, "name": name, "cover": null, "computers": computers,
                           "computer": "attic", "reason": self.reason(), "text": self.sentence()})
                };
                let tower = json!({"id": "tower", "name": "Living room computer", "app": 1,
                    "reason": "busy", "text": IN_USE, "may_release": false});
                json!({"games": [
                    tile("chess", "Chess", json!([attic(1)])),
                    tile("rally", "Rally", json!([tower, attic(0)])),
                ]})
            }
            "actions/gaming_play" if sent.contains("tower") => {
                json!({"kind": "conflict", "message": IN_USE, "needs": "computer"})
            }
            "actions/gaming_play" => {
                let state = if self.awake { "succeeded" } else { "running" };
                (self.awake, self.playing) = (true, true);
                json!({"operation": operation(state), "replayed": false})
            }
            "actions/gaming_release" => {
                self.playing = false;
                json!({"operation": operation("succeeded"), "replayed": false})
            }
            "games/computers" => json!({"computers": [{
                "id": "attic", "name": "Attic computer", "address": "192.0.2.41:47989",
                "program": "Client", "apps": ["Rally", "Chess"], "may_wake": true,
                "waking": false, "state": {"state": "ready",
                    "data": {"status": "busy", "client_id": "host-2"}},
            }]}),
            _ => return None,
        };
        Some(answer.to_string())
    }

    fn reason(&self) -> &'static str {
        match (self.playing, self.awake) {
            (true, _) => "yours",
            (false, true) => "free",
            (false, false) => "off",
        }
    }

    fn sentence(&self) -> &'static str {
        match self.reason() {
            "yours" => "On Attic computer, where you left it",
            "free" => "On Attic computer, which is free",
            _ => "Attic computer is off: it will be woken",
        }
    }
}

/// What the server says of the first.
const IN_USE: &str = "Living room computer is in use by another user";

/// The games' screen of a house where one was played yesterday.
pub fn played_yesterday() -> Option<String> {
    let mut screen: Value = serde_json::from_str(&games("/api/v1/games/ui")?).ok()?;
    let mut played = game("Echo Dungeon", 4);
    played["subtitle"] = json!("2026-12-22 21:00 UTC");
    let row = json!({"type": "cards", "title": "Continue playing", "style": "shelf",
                     "cards": [played]});
    screen["blocks"].as_array_mut()?.insert(0, row);
    Some(screen.to_string())
}

/// What waits for an answer on this television.
pub fn sent(game: Option<&str>) -> String {
    let what = match game {
        Some("steam") => json!({"kind": "computer", "id": "tower",
                                "name": "Living room computer", "app": "Steam"}),
        Some(_) => json!({"kind": "title", "name": "Glass Castle",
                          "address": "https://games.example.org/rom/1"}),
        None => return json!({ "sent": null }).to_string(),
    };
    let id = format!("op-{}", game.unwrap_or_default());
    json!({"sent": {"id": id, "from": "Ana", "what": what}}).to_string()
}

/// How many games the large library has.
const MANY: usize = 200;

/// A page of the large library, whose games are named by their number, or
/// what a search of it finds, with the way on as the server's screen has it.
fn many(query: &str) -> Value {
    let asked = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
    };
    let searched = asked("search").map(|text| text.replace("%20", " ").to_lowercase());
    let names: Vec<(String, u32)> = (1..=200_u32)
        .map(|n| (format!("Game {n}"), n))
        .filter(|(name, _)| {
            searched
                .as_ref()
                .is_none_or(|text| name.to_lowercase().contains(text))
        })
        .collect();
    let number = |name: &str, or: usize| asked(name).and_then(|n| n.parse().ok()).unwrap_or(or);
    let (offset, limit) = (number("offset", 0), number("limit", 30));
    let page: Vec<Value> = names
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(name, id)| game(name, *id))
        .collect();
    let mut screen = shelf(&page);
    if offset + limit < names.len().min(MANY) {
        let next = json!({"type": "table", "title": "", "note": null,
            "columns": [{"label": "", "numeric": false}], "rows": [[
                {"type": "open", "text": "More games",
                 "target": {"kind": "game_library", "offset": offset + limit}}]]});
        if let Some(blocks) = screen["blocks"].as_array_mut() {
            blocks.push(next);
        }
    }
    screen
}

/// A video converter with two consoles, as the server tells of it: the slot
/// it has loaded, whether it answers and whether the television may act.
#[derive(Debug, Clone)]
pub struct Converter {
    pub slot: &'static str,
    pub answers: bool,
    pub may_act: bool,
    /// The library does not answer the next time more of it is asked for.
    pub stumbles: bool,
}

impl Default for Converter {
    fn default() -> Self {
        Converter {
            slot: "A",
            answers: true,
            may_act: true,
            stumbles: false,
        }
    }
}

const CONSOLES: [(&str, &str, &str, &str); 2] = [
    ("console-1", "Dreamcast", "A", "HDMI 1"),
    ("console-2", "Mega Drive", "B", "HDMI 2"),
];

impl Converter {
    /// What the server of a house with this converter and a large library
    /// answers; `None` for what is as in any house with games.
    pub fn answer(&mut self, path: &str, sent: &str) -> Option<String> {
        let (route, query) = path.split_once('?').unwrap_or((path, ""));
        let answer = match route.strip_prefix("/api/v1/")? {
            "games/library/ui" if self.stumbles && query.contains("offset=") => {
                self.stumbles = false;
                json!({"module": "apps", "title": "Library", "blocks": [
                    {"type": "notice", "title": "Library", "tone": "failed", "text": "",
                     "detail": null, "code": "timed out"}]})
            }
            "games/library/ui" if !query.starts_with("favourites") => many(query),
            "games/consoles" => self.view(),
            "games/ui" => {
                let mut screen: Value = serde_json::from_str(&games(path)?).ok()?;
                screen["blocks"].as_array_mut()?.extend(self.blocks());
                screen
            }
            "actions/consoles_select" => {
                let asked: Value = serde_json::from_str(sent).ok()?;
                let asked = &asked["arguments"];
                let (id, name, slot, input) = CONSOLES.into_iter().find(|(id, ..)| {
                    asked["console"] == *id && asked["converter"] == "converter"
                })?;
                if !self.answers {
                    return Some(
                        json!({"error": "nothing was sent", "kind": "failed",
                               "message": "nothing was sent", "hint": "", "needs": "converter"})
                        .to_string(),
                    );
                }
                self.slot = slot;
                json!({"replayed": false, "operation": {
                    "id": "op-0000000000000002", "action": "consoles_select", "actor": "tv",
                    "state": "succeeded", "created_unix": 1, "updated_unix": 1,
                    "detail": format!("{name} is ready: choose {input} on the television"),
                    "result": {"console": {"id": id, "name": name, "slot": slot, "input": input}},
                }})
            }
            _ => return None,
        };
        Some(answer.to_string())
    }

    fn view(&self) -> Value {
        let consoles: Vec<Value> = CONSOLES
            .iter()
            .map(|(id, name, slot, input)| {
                json!({"id": id, "name": name, "slot": slot, "input": input,
                       "current": self.answers && *slot == self.slot})
            })
            .collect();
        json!({"converters": [{
            "id": "converter", "name": "Converter", "reachable": self.answers,
            "slot": self.answers.then_some(self.slot), "resolution": null, "scanlines": false,
            "filters": [], "resolutions": ["1080p"], "consoles": consoles,
            "may_act": self.may_act,
            "error": (!self.answers).then_some("timed out"),
        }]})
    }

    /// What the games screen has of it, for the other clients.
    fn blocks(&self) -> Vec<Value> {
        let rows: Vec<Value> = CONSOLES
            .iter()
            .map(|(_, name, _, input)| {
                json!([
                    {"type": "open", "text": name,
                     "target": {"kind": "converter", "converter": "converter"}},
                    {"type": "empty"},
                    {"type": "empty"},
                    {"type": "text", "text": format!("then choose {input} on the television")},
                ])
            })
            .collect();
        let mut blocks = Vec::new();
        if !self.answers {
            blocks.push(
                json!({"type": "notice", "title": "Converter", "tone": "failed",
                "text": "This video converter does not answer.", "detail": "timed out",
                "code": null}),
            );
        }
        blocks.push(json!({"type": "table", "title": "Consoles", "note": null,
            "columns": [], "rows": rows}));
        blocks
    }
}

fn operation(state: &str) -> Value {
    json!({"id": "op-0000000000000001", "action": "gaming_wake", "actor": "tv",
           "state": state, "created_unix": 1, "updated_unix": 1})
}

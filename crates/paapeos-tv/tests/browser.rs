//! The built application, opened in a real Chromium that has none of a
//! television's interfaces: it must start, draw, and say what is missing.
//!
//! The test needs two things a plain `cargo test` does not have, so it
//! only runs when both are named:
//!
//! - `PAAPEOS_TV_DIST`: a directory with the page and the output of
//!   `wasm-bindgen` (see `docs/how-to/try-the-tv-prototype.md`);
//! - `PAAPEOS_TV_CHROMIUM`: a Chromium or Chrome program.
//!
//! The browser is driven over its debugging connection, and every step waits
//! for what it expects to be on the page, in real time: how long a module
//! takes to compile depends on the machine, and no fixed wait is right.
//!
//! CI names both in the job that builds the module. Without them the test
//! says it was skipped and passes: no other test of the workspace needs a
//! browser.

mod house;
#[path = "../../paaped/tests/support/test_dir.rs"]
mod test_dir;

use base64::Engine as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the page posted, in order; and what else it asked that a test wants
/// to know of: a `DELETE`, and any screen of the server's other clients.
type Posted = Arc<Mutex<Vec<String>>>;

/// What the server answers about media, beside the files of the application.
#[derive(Clone, Copy, PartialEq)]
enum Media {
    /// The flat catalogue an older server has.
    Flat,
    /// The same, whose source plays only in its own application.
    FlatElsewhere,
    /// An older server with more libraries than the bar has room for, which
    /// has games and follows requests too.
    Libraries,
    /// A house whose menu puts Games before the media, both on.
    Menu,
    /// The same menu with the media module turned off.
    MenuWithoutMedia,
    /// A server of today in a house without a media server: its home has no
    /// shelves, and its catalogue takes its time.
    Bare,
    /// An older server too, of a house without media or with none for this
    /// person. Nobody is signed in there without a credential, though anybody
    /// may read its other pages (`open`, how a server starts), until `/close`
    /// has it refuse whoever sends no credential. `/approve` approves a
    /// television.
    Nothing,
    /// A house that lets nobody in without a credential, whose codes last a
    /// second and count from 47. From `/stay` on they last, and `/refuse`
    /// refuses the one that waits.
    Codes,
    /// All of a [`house`], with its shelves and its pictures.
    House,
    /// The same, whose pictures take their time.
    SlowHouse,
    /// The same, with a film presented large and an application to watch it.
    FilmHouse,
    /// A house whose server also follows requests and asks for subtitles.
    Following,
    /// The same, whose requests wait for `/release`, and which takes no
    /// request for a subtitle and says nothing of them after one. `/break`
    /// makes what it says of requests unreadable.
    Late,
    /// A house whose server tells what can be chosen of a title before it is
    /// asked for, and takes a request back.
    Asking,
    /// The same, with games that several gaming computers have: one is busy
    /// and one asleep.
    Choice,
    /// All of the house, with its games and its gaming computers.
    Games,
    /// The same, whose games wait for `/release`.
    LateGames,
    /// The same, where one game was played yesterday and somebody sends
    /// others here: `/send/steam` a computer's, `/send/castle` one of the
    /// library, and `/late` ends the time to answer.
    Sent,
    /// The same with a library of 200 games and two consoles on a video
    /// converter, which takes its time. `/silence` and `/speak` say whether
    /// the converter answers, `/viewer` that the television may not choose,
    /// and `/stumble` that the library fails once.
    Consoles,
}

/// What a server that follows requests has answered already.
#[derive(Default)]
struct Told {
    requests: AtomicUsize,
    asked_subtitle: AtomicBool,
    released: AtomicBool,
    broken: AtomicBool,
    approved: AtomicBool,
    cancelled: AtomicBool,
    converter: Mutex<house::Converter>,
    choice: Mutex<house::Choice>,
    closed: AtomicBool,
    /// How many codes were asked for, of [`Media::Codes`].
    codes: AtomicUsize,
    lasting: AtomicBool,
    refused: AtomicBool,
    /// The game that waits for an answer here.
    sent: Mutex<Option<&'static str>>,
    /// This television asked for what was sent to it.
    known: AtomicBool,
    /// It asked for the games before that.
    early: AtomicBool,
}

/// The routes of a house where somebody sends games to this television.
fn sending(path: &str, body: &str, post: bool, signed_in: bool, told: &Told) -> Option<String> {
    let mut sent = told.sent.lock().expect("what was sent");
    match path {
        "/send/steam" => *sent = Some("steam"),
        "/send/castle" => *sent = Some("castle"),
        "/late" => *sent = None,
        // A server that does not know this for a television yet gives the
        // games no address, as to who may send them to one.
        "/api/v1/games/ui" => {
            if signed_in && !told.known.load(Ordering::SeqCst) {
                told.early.store(true, Ordering::SeqCst);
            }
            return house::played_yesterday();
        }
        "/early" => return Some(told.early.load(Ordering::SeqCst).to_string()),
        // Only a television that signed in is sent anything.
        "/api/v1/games/sent" if signed_in => {
            told.known.store(true, Ordering::SeqCst);
            return Some(house::sent(*sent));
        }
        _ if post && path.starts_with("/api/v1/games/sent/") => {
            // It no longer waits once it was answered, and after yes the
            // television says what became of it.
            *sent = None;
        }
        "/api/v1/media/home" => return Some(house::home_with_a_film()),
        _ => {
            return house::games(path)
                .or_else(|| house::answer(path))
                .or_else(|| watching(path, body).map(str::to_owned))
        }
    }
    Some("{}".to_owned())
}

/// The routes of a house with consoles.
fn consoles(path: &str, sent: &str, told: &Told) -> Option<String> {
    if path.starts_with("/api/v1/actions/") {
        // As long as a real one, near enough to see the wait.
        std::thread::sleep(Duration::from_millis(1_500));
    }
    let mut converter = told.converter.lock().expect("the converter");
    match path {
        "/silence" => converter.answers = false,
        "/speak" => converter.answers = true,
        "/viewer" => converter.may_act = false,
        "/stumble" => converter.stumbles = true,
        _ => {
            return converter
                .answer(path, sent)
                .or_else(|| house::games(path))
                .or_else(|| house::answer(path))
        }
    }
    Some("{}".to_owned())
}

/// The same routes of a server that is late, and refuses.
fn late(path: &str, post: bool, told: &Told) -> Option<String> {
    let started = Instant::now();
    match path.split('?').next().unwrap_or(path) {
        "/release" => {
            told.released.store(true, Ordering::SeqCst);
            return Some("{}".to_owned());
        }
        "/break" => {
            told.broken.store(true, Ordering::SeqCst);
            return Some("{}".to_owned());
        }
        "/api/v1/media/requests" => {
            if told.broken.load(Ordering::SeqCst) {
                return Some("no answer".to_owned());
            }
            while !told.released.load(Ordering::SeqCst) && started.elapsed() < PATIENCE {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        "/api/v1/media/subtitles/subs" if post => {
            told.asked_subtitle.store(true, Ordering::SeqCst);
            return None;
        }
        "/api/v1/media/subtitles" if told.asked_subtitle.load(Ordering::SeqCst) => return None,
        _ => {}
    }
    following(path, post, told)
}

/// The routes of requests and subtitles, whose answers change with time.
fn following(path: &str, post: bool, told: &Told) -> Option<String> {
    let route = path.split('?').next().unwrap_or(path);
    Some(match route {
        // The home and the place see it coming down; the next look, there.
        "/api/v1/media/requests" => {
            house::followed(told.requests.fetch_add(1, Ordering::SeqCst) >= 2)
        }
        "/api/v1/media/search" => house::everywhere(),
        "/api/v1/media/catalog/films/title/luas-2-5" => house::episode(),
        "/api/v1/media/subtitles" => house::subtitles(told.asked_subtitle.load(Ordering::SeqCst)),
        "/api/v1/media/subtitles/subs" if post => {
            told.asked_subtitle.store(true, Ordering::SeqCst);
            r#"{"state":"searching"}"#.to_owned()
        }
        _ => return None,
    })
}

/// The routes of a server that lets seasons and a subtitle be chosen.
fn asking(path: &str, verb: &str, told: &Told) -> Option<String> {
    let route = path.split('?').next().unwrap_or(path);
    Some(match (verb, route) {
        ("GET", "/api/v1/media/search") => house::everywhere_told(),
        ("GET", "/api/v1/media/requests") => {
            house::asked_for(told.cancelled.load(Ordering::SeqCst))
        }
        ("GET", "/api/v1/media/requests/asks/title/tv-1") => house::askable(),
        ("POST", "/api/v1/media/requests/asks") => {
            r#"{"id":1,"state":"requested","request":"asks/1"}"#.to_owned()
        }
        ("DELETE", "/api/v1/media/requests/asks/1") => {
            told.cancelled.store(true, Ordering::SeqCst);
            String::new()
        }
        _ => return None,
    })
}

/// The answers of a house about signing in, whose codes are counted.
fn codes(path: &str, told: &Told) -> Option<String> {
    match path {
        "/api/v1/device/code" => {
            let count = told.codes.fetch_add(1, Ordering::SeqCst);
            let lasts = if told.lasting.load(Ordering::SeqCst) {
                300
            } else {
                1
            };
            let code = serde_json::json!({
                "device_code": "secret", "user_code": "WDJB-MJHT",
                "verification_uri": "https://paapeos.example.org/device",
                "verification_uri_complete": "https://paapeos.example.org/device?code=WDJB-MJHT",
                "expires_in": lasts, "interval": 1,
                "verification_code": (47 + count).to_string()});
            Some(code.to_string())
        }
        "/codes" => Some(told.codes.load(Ordering::SeqCst).to_string()),
        "/stay" => {
            told.lasting.store(true, Ordering::SeqCst);
            Some("{}".to_owned())
        }
        "/refuse" => {
            told.refused.store(true, Ordering::SeqCst);
            Some("{}".to_owned())
        }
        _ => None,
    }
}

/// Serves the files of `dist` and the answers about media. Any other path
/// is `404`, which is what a server that is not paapeOS answers.
fn serve(dist: PathBuf, media: Media) -> (u16, Posted) {
    serve_while(dist, media, Arc::default())
}

/// The same, hanging up on every request to the API while `down` is set, as
/// a server that was stopped.
fn serve_while(dist: PathBuf, media: Media, down: Arc<AtomicBool>) -> (u16, Posted) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let posted = Posted::default();
    let kept = Arc::clone(&posted);
    let told = Arc::new(Told::default());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dist = dist.clone();
            let kept = Arc::clone(&kept);
            let told = Arc::clone(&told);
            let down = Arc::clone(&down);
            std::thread::spawn(move || answer(stream, &dist, media, &kept, &told, &down));
        }
    });
    (port, posted)
}

/// The answers to asking to watch and to what became of it.
fn watching(path: &str, body: &str) -> Option<&'static str> {
    Some(match path {
        "/api/v1/media/players" => {
            r#"{"sources":[{"id":"source-a","name":"Media source","players":[],"apps":[{"platform":"tizen","id":"org.example.films"}],"error":null},{"id":"films","name":"Living room","players":[],"apps":[{"platform":"tizen","id":"org.example.films"}],"error":null}]}"#
        }
        "/api/v1/media/catalog/source-a/watch" if body.contains(r#""player":"p9""#) => {
            r#"{"watch":"w_no","state":"failed","app":{"platform":"tizen","id":"org.example.films"},"player":{"id":"p9","name":"Attic"},"wait_secs":0,"reason":"refused"}"#
        }
        "/api/v1/media/catalog/source-a/watch" if body.contains(r#""player":"p2""#) => {
            r#"{"watch":"w_three","state":"waiting","app":{"platform":"tizen","id":"org.example.films"},"player":{"id":"p2","name":"Bedroom"},"wait_secs":25}"#
        }
        "/api/v1/media/catalog/source-a/watch" if body.contains("film-b") => {
            r#"{"watch":"w_two","state":"waiting","app":{"platform":"tizen","id":"org.example.films"},"player":null,"wait_secs":25}"#
        }
        "/api/v1/media/catalog/source-a/watch" | "/api/v1/media/catalog/films/watch" => {
            r#"{"watch":"w_one","state":"waiting","app":{"platform":"tizen","id":"org.example.films"},"player":null,"wait_secs":25}"#
        }
        "/api/v1/media/watch/w_one" => {
            r#"{"state":"playing","player":{"id":"p1","name":"Living room"}}"#
        }
        "/api/v1/media/watch/w_three" => {
            r#"{"state":"open","player":{"id":"p2","name":"Bedroom"},"reason":"unconfirmed","players":[]}"#
        }
        "/api/v1/media/watch/w_alone" => {
            r#"{"state":"open","player":null,"reason":"several","players":[{"id":"p9","name":"Attic"}]}"#
        }
        "/api/v1/media/watch/w_two" => {
            r#"{"state":"open","player":null,"reason":"several","players":[{"id":"p1","name":"Living room","product":"Films"},{"id":"p2","name":"Bedroom","product":"Films"}]}"#
        }
        "/api/v1/media/catalog/films/play" => {
            r#"{"path":"/api/v1/media/stream/a_12","cookie":"paapeos_media=abc-123","expires_in":60}"#
        }
        _ => return None,
    })
}

fn answer(
    mut stream: TcpStream,
    dist: &Path,
    media: Media,
    posted: &Posted,
    told: &Told,
    down: &AtomicBool,
) {
    // The whole request is read before answering: closing a connection
    // with unread bytes resets it.
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    let mut header = String::new();
    let mut length = 0;
    let mut signed_in = false;
    while matches!(reader.read_line(&mut header), Ok(n) if n > 2) {
        if let Some((name, value)) = header.split_once(':') {
            signed_in |= name.eq_ignore_ascii_case("authorization");
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
        }
        header.clear();
    }
    let mut sent = vec![0; length];
    if reader.read_exact(&mut sent).is_err() {
        return;
    }
    let sent = String::from_utf8_lossy(&sent).into_owned();
    if down.load(Ordering::SeqCst) && line.contains(" /api/") {
        return;
    }
    if line.starts_with("POST ") {
        posted.lock().expect("what was posted").push(sent.clone());
    }
    let path = line.split_whitespace().nth(1).unwrap_or("/");
    if line.starts_with("DELETE ") || path.starts_with("/api/v1/ui/") {
        let asked = line.split(" HTTP").next().unwrap_or_default().to_owned();
        posted.lock().expect("what was asked").push(asked);
    }
    let name = path
        .split('?')
        .next()
        .unwrap_or("/")
        .trim_start_matches('/');
    let plain = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    let account = match path {
        "/api/v1/device/code" => Some(device_code(media)),
        _ => account(path, media, signed_in, told).map(str::to_owned),
    };
    let locked = media == Media::Codes;
    let media = match path {
        _ if media == Media::Following => {
            following(path, line.starts_with("POST "), told).or_else(|| house::answer(path))
        }
        _ if media == Media::Late => {
            late(path, line.starts_with("POST "), told).or_else(|| house::answer(path))
        }
        _ if media == Media::Asking => {
            let verb = line.split(' ').next().unwrap_or_default();
            asking(path, verb, told).or_else(|| house::answer(path))
        }
        _ if media == Media::Consoles => consoles(path, &sent, told),
        _ if media == Media::Codes => codes(path, told),
        _ if media == Media::Choice => {
            let mut choice = told.choice.lock().expect("the choice");
            choice
                .answer(path, &sent)
                .or_else(|| house::games(path))
                .or_else(|| house::answer(path))
        }
        _ if media == Media::Sent => {
            sending(path, &sent, line.starts_with("POST "), signed_in, told)
        }
        "/release" if media == Media::LateGames => {
            told.released.store(true, Ordering::SeqCst);
            Some("{}".to_owned())
        }
        _ if media == Media::LateGames => {
            let started = Instant::now();
            while path == "/api/v1/games/ui"
                && !told.released.load(Ordering::SeqCst)
                && started.elapsed() < PATIENCE
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            house::games(path).or_else(|| house::answer(path))
        }
        _ if media == Media::Games => house::games(path).or_else(|| house::answer(path)),
        _ if matches!(media, Media::Menu | Media::MenuWithoutMedia) => match path {
            "/api/v1/menu" if media == Media::Menu => Some(house::menu()),
            "/api/v1/menu" => Some(house::menu_without_media()),
            "/api/v1/media/requests" => {
                Some(r#"{"can_request":true,"items":[],"errors":[]}"#.to_owned())
            }
            _ => house::games(path).or_else(|| house::answer(path)),
        },
        "/api/v1/media/home" if media == Media::FilmHouse => Some(house::home_with_a_film()),
        _ if media == Media::FilmHouse => {
            house::answer(path).or_else(|| watching(path, &sent).map(str::to_owned))
        }
        _ if matches!(media, Media::House | Media::SlowHouse) => {
            if media == Media::SlowHouse && path.contains("/pictures?") {
                std::thread::sleep(Duration::from_secs(2));
            }
            house::answer(path)
        }
        "/api/v1/media/home" if media == Media::Bare => {
            Some(r#"{"hero":null,"shelves":[],"sources":[]}"#.to_owned())
        }
        "/api/v1/media/catalog" if matches!(media, Media::Nothing | Media::Bare) => {
            if media == Media::Bare {
                std::thread::sleep(Duration::from_secs(2));
            }
            Some(r#"{"sources":[]}"#.to_owned())
        }
        _ if matches!(media, Media::Nothing | Media::Bare) => None,
        "/api/v1/games/ui" if media == Media::Libraries => house::games(path),
        "/api/v1/media/requests" if media == Media::Libraries => {
            Some(r#"{"can_request":true,"items":[],"errors":[]}"#.to_owned())
        }
        "/api/v1/media/catalog" if media == Media::Libraries => {
            let library = |n: u32, title: &str| {
                serde_json::json!({"id": format!("library-{n}"), "title": title, "kind": "movie"})
            };
            let libraries = [
                library(1, "Films of the whole family"),
                library(2, "Documentaries and nature"),
                library(3, "Series we follow together"),
                library(4, "Animation for the little ones"),
                library(5, "Concerts"),
                library(6, "Home videos"),
            ];
            let source = serde_json::json!({
                "id": "source-a", "name": "Media source", "libraries": libraries});
            Some(serde_json::json!({ "sources": [source] }).to_string())
        }
        "/api/v1/media/catalog" if media == Media::FlatElsewhere => Some(
            r#"{"sources":[{"id":"source-a","name":"Media source","plays_here":false,"libraries":[{"id":"library-a","title":"Films","kind":"movie"}]}]}"#
                .to_owned(),
        ),
        "/api/v1/media/catalog" => Some(
            r#"{"sources":[{"id":"source-a","name":"Media source","libraries":[{"id":"library-a","title":"Films","kind":"movie"}]}]}"#
                .to_owned(),
        ),
        "/api/v1/media/catalog/source-a/library-a?offset=0&limit=30" => {
            Some(r#"{"items":[{"id":"film-a","title":"First film"}],"next_offset":30}"#.to_owned())
        }
        "/api/v1/media/catalog/source-a/library-a?offset=30&limit=30" => {
            Some(
                r#"{"items":[{"id":"film-b","title":"Second film"}],"next_offset":null}"#
                    .to_owned(),
            )
        }
        _ => watching(path, &sent).map(str::to_owned),
    };
    let (status, kind, body) = if line.starts_with("POST /api/v1/reports ") {
        let taken = br#"{"id":"r_1","key":"T-NET-000@home"}"#.to_vec();
        ("201 Created", "application/json", taken)
    } else if !signed_in
        && (path == "/api/v1/whoami" && told.closed.load(Ordering::SeqCst)
            || locked && path.starts_with("/api/v1/") && !path.starts_with("/api/v1/device/"))
    {
        let refused = br#"{"error":"sign in: send an API token as Authorization: Bearer"}"#;
        ("401 Unauthorized", "application/json", refused.to_vec())
    } else if let Some(body) = media.or(account) {
        ("200 OK", "application/json", body.into_bytes())
    } else if path == "/api/v1/device/token" {
        let why = if told.refused.load(Ordering::SeqCst) {
            "access_denied"
        } else {
            "authorization_pending"
        };
        let body = format!(r#"{{"error":"{why}"}}"#).into_bytes();
        ("400 Bad Request", "application/json", body)
    } else {
        match std::fs::read(dist.join(name)) {
            Ok(body) if plain => {
                let kind = match name.rsplit('.').next() {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript",
                    Some("css") => "text/css",
                    Some("wasm") => "application/wasm",
                    _ => "application/octet-stream",
                };
                ("200 OK", kind, body)
            }
            _ => ("404 Not Found", "text/plain", b"not here".to_vec()),
        }
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(&body);
}

/// What the server answers a television that asks to be let in, its QR code
/// included, as `paapeos_web` draws it.
fn device_code(media: Media) -> String {
    let interval = if media == Media::Nothing { 1 } else { 60 };
    serde_json::json!({
        "device_code": "secret", "user_code": "WDJB-MJHT",
        "verification_uri": "https://paapeos.example.org/device",
        "verification_uri_complete": "https://paapeos.example.org/device?code=WDJB-MJHT",
        "expires_in": 300, "interval": interval, "verification_code": "47",
        "qr_svg": include_str!("house/approval-link.svg").trim_end()})
    .to_string()
}

/// Who is signed in and with what, whatever the server's age. The server of
/// the house without media does not answer about its sessions.
fn account(path: &str, media: Media, signed_in: bool, told: &Told) -> Option<&'static str> {
    Some(match path {
        path if path.starts_with("/api/v1/sessions") && media == Media::Nothing => return None,
        // Once the games were let go, the television of `LateGames` is signed out:
        // who asks without a credential is nobody there too.
        "/api/v1/whoami"
            if !signed_in && (media == Media::Nothing || told.released.load(Ordering::SeqCst)) =>
        {
            r#"{"mode":"open","signed_in":false,"name":null,"role":null,"kind":null,"via":null}"#
        }
        // The flat catalogue's server answers 404: it is not paapeOS.
        "/healthz" if media == Media::Nothing => "ok",
        "/close" => {
            told.closed.store(true, Ordering::SeqCst);
            "{}"
        }
        "/approve" => {
            told.approved.store(true, Ordering::SeqCst);
            "{}"
        }
        "/api/v1/device/token" if told.approved.load(Ordering::SeqCst) => {
            r#"{"access_token":"another","token_type":"Bearer","expires_in":2592000,"session":"s2","name":"Bruno/Television","role":"member"}"#
        }
        "/api/v1/whoami" => {
            r#"{"mode":"token","signed_in":true,"name":"Ana/Television","role":"operator","kind":"client","via":"session"}"#
        }
        "/api/v1/sessions" => {
            r#"{"persistent":true,"sessions":{"state":"ready","data":[
                {"id":"phone","name":"Ana","role":"operator","kind":"browser","device":"Phone","approved_from":null,"reads":[],"remember":true,"created_at":"2026-12-14T18:00:00Z","last_used_at":"2026-12-15T08:10:00Z","expires_at":"2027-01-14T08:10:00Z","current":false},
                {"id":"this-one","name":"Ana","role":"operator","kind":"device","device":"Television","approved_from":"Phone","reads":[],"remember":true,"created_at":"2026-12-14T18:00:00Z","last_used_at":"2026-12-15T08:10:00Z","expires_at":"2027-01-14T08:10:00Z","current":true}]}}"#
        }
        "/api/v1/sessions/this-one" => r#"{"id":1}"#,
        _ => return None,
    })
}

/// The digits whoever approves compares, on the page of the sign-in.
const CODE: &str = r#"aria-label="Verification code 47">47</p>"#;

/// How long a step may take before the test gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// A headless Chromium and the debugging connection to its one page.
struct Browser {
    process: Child,
    profile: test_dir::TestDir,
    socket: Option<TcpStream>,
    sent: u64,
}

impl Drop for Browser {
    fn drop(&mut self) {
        test_dir::close_browser(&mut self.process, self.socket.as_ref());
    }
}

impl Browser {
    fn start(chromium: &str, name: &str) -> Browser {
        let profile = test_dir::TestDir::new(&format!("paapeos-tv-{name}-"));
        let process = Command::new(chromium)
            .args([
                "--headless",
                "--no-sandbox",
                "--disable-gpu",
                // What it says is asserted in English, whatever this computer speaks.
                "--lang=en-US",
                "--accept-lang=en-US",
                "--no-first-run",
                "--window-size=1920,1080",
                "--remote-debugging-port=0",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Chromium runs");
        // From here on, dropping `browser` stops the program.
        let mut browser = Browser {
            process,
            profile,
            socket: None,
            sent: 0,
        };
        // Chromium writes the port it chose into its profile.
        let port: u16 = eventually("the DevTools port", || {
            std::fs::read_to_string(browser.profile.path().join("DevToolsActivePort"))
                .ok()?
                .lines()
                .next()?
                .parse()
                .ok()
        });
        let path = eventually("the page's DevTools address", || {
            let listed: serde_json::Value = serde_json::from_str(&get(port, "/json/list")?).ok()?;
            let page = listed
                .as_array()?
                .iter()
                .find(|target| target["type"] == "page")?;
            let address = page["webSocketDebuggerUrl"].as_str()?;
            Some(address[address.find("/devtools/")?..].to_owned())
        });
        let mut socket = TcpStream::connect(("127.0.0.1", port)).expect("the DevTools port");
        // A step that hangs fails, instead of hanging the test.
        socket
            .set_read_timeout(Some(PATIENCE))
            .expect("a time limit");
        write!(
            socket,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: cGFhcGVvcy10di10ZXN0IQ==\r\n\r\n"
        )
        .expect("the upgrade is sent");
        let mut answer = Vec::new();
        while !answer.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            socket.read_exact(&mut byte).expect("the upgrade's answer");
            answer.push(byte[0]);
        }
        assert!(
            answer.starts_with(b"HTTP/1.1 101"),
            "{}",
            String::from_utf8_lossy(&answer)
        );
        browser.socket = Some(socket);
        // The page is made for this screen, whatever the window leaves of it.
        browser.call(
            "Emulation.setDeviceMetricsOverride",
            serde_json::json!({"width": 1920, "height": 1080, "deviceScaleFactor": 1, "mobile": false}),
        );
        browser
    }

    fn socket(&self) -> &TcpStream {
        self.socket.as_ref().expect("connected")
    }

    /// Sends one debugging command and waits for its answer.
    fn call(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.sent += 1;
        let id = self.sent;
        let message = serde_json::json!({"id": id, "method": method, "params": params}).to_string();
        // One text frame, masked as a client's must be (with a mask of
        // zeros, which leaves the bytes as they are).
        let mut frame = vec![0x81];
        match message.len() {
            length @ 0..=125 => frame.push(0x80 | u8::try_from(length).expect("small")),
            length @ 126..=65535 => {
                frame.push(0x80 | 126);
                frame.extend(u16::try_from(length).expect("fits").to_be_bytes());
            }
            length => {
                frame.push(0x80 | 127);
                frame.extend(u64::try_from(length).expect("fits").to_be_bytes());
            }
        }
        frame.extend([0; 4]);
        frame.extend(message.as_bytes());
        self.socket()
            .write_all(&frame)
            .expect("the command is sent");
        loop {
            let answer: serde_json::Value =
                serde_json::from_slice(&self.message()).expect("DevTools answers JSON");
            if answer["id"] == id {
                assert!(answer["error"].is_null(), "{method}: {answer}");
                return answer["result"].clone();
            }
        }
    }

    /// Reads one whole message, putting its frames together.
    fn message(&mut self) -> Vec<u8> {
        let mut socket = self.socket();
        let mut message = Vec::new();
        loop {
            let mut head = [0; 2];
            socket.read_exact(&mut head).expect("a frame");
            let length = match head[1] & 0x7f {
                126 => {
                    let mut bytes = [0; 2];
                    socket.read_exact(&mut bytes).expect("a length");
                    u64::from(u16::from_be_bytes(bytes))
                }
                127 => {
                    let mut bytes = [0; 8];
                    socket.read_exact(&mut bytes).expect("a length");
                    u64::from_be_bytes(bytes)
                }
                short => u64::from(short),
            };
            let mut payload = vec![0; usize::try_from(length).expect("fits")];
            socket.read_exact(&mut payload).expect("a payload");
            // Text and its continuations; pings and the like are skipped.
            if head[0] & 0x0f <= 1 {
                message.extend(payload);
                if head[0] & 0x80 != 0 {
                    return message;
                }
            }
        }
    }

    fn open(&mut self, url: &str) {
        self.call("Page.navigate", serde_json::json!({"url": url}));
    }

    /// What an expression of the page gives, as text.
    fn evaluate(&mut self, expression: &str) -> String {
        let result = self.call(
            "Runtime.evaluate",
            serde_json::json!({"expression": expression, "returnByValue": true}),
        );
        result["result"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// The page's document as it is now, without the bytes of its pictures.
    fn document(&mut self) -> String {
        self.evaluate("document.documentElement.outerHTML.replace(/base64,[A-Za-z0-9+/=]*/g, '')")
    }

    /// Asserts that the page shows nothing of what the application left to
    /// paapeOS's other clients, nor how it is made.
    fn homely(&mut self) {
        let words = self.evaluate("document.body.innerText + ' ' + document.title");
        let said = but_the_address(&words);
        for gone in GONE {
            assert!(!said.contains(gone), "{gone}: {words}");
        }
        let address = words.contains("127.0.0.1");
        let its_place = self.evaluate("document.documentElement.dataset.place") == "this-tv";
        assert_eq!(address, its_place, "the house's address: {words}");
    }

    /// Presses a key and waits until this thing, alone, has focus and is
    /// whole on the screen.
    fn go(&mut self, code: u32, id: &str) {
        self.press(code);
        self.on(id);
    }

    /// Waits until this thing, alone, has focus and is whole on the screen.
    fn on(&mut self, id: &str) {
        let started = Instant::now();
        loop {
            let seen = self.evaluate(
                "[...document.querySelectorAll('.focus')].map(e => { \
                 const r = e.getBoundingClientRect(); \
                 return e.id + (r.left >= 0 && r.top >= 0 && r.right <= innerWidth \
                 && r.bottom <= innerHeight ? '' : ' beyond the screen'); }).join()",
            );
            if seen == id {
                return;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "focus never reached {id}: {seen}: {}",
                self.document()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Keeps a picture of the page in the directory `PAAPEOS_TV_SHOTS`, when
    /// it is set, to be compared with `docs/design/reference`.
    fn shot(&mut self, name: &str) {
        let Ok(directory) = std::env::var("PAAPEOS_TV_SHOTS") else {
            return;
        };
        // What moves has stopped.
        std::thread::sleep(Duration::from_millis(600));
        let picture = self.call("Page.captureScreenshot", serde_json::json!({}));
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(picture["data"].as_str().expect("a picture"))
            .expect("base64");
        std::fs::write(Path::new(&directory).join(name), bytes).expect("the picture is kept");
    }

    /// Waits until the page's document is as expected, and answers it.
    fn wait_for(&mut self, what: &str, expected: impl Fn(&str) -> bool) -> String {
        let started = Instant::now();
        loop {
            let document = self.document();
            if expected(&document) {
                return document;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "the page never showed {what}: {document}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Presses a key of the remote control, by its code.
    fn press(&mut self, code: u32) {
        for kind in ["rawKeyDown", "keyUp"] {
            self.call(
                "Input.dispatchKeyEvent",
                serde_json::json!({"type": kind, "windowsVirtualKeyCode": code}),
            );
        }
    }
}

/// Tries until it gives something, for as long as [`PATIENCE`].
fn eventually<T>(what: &str, mut attempt: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = attempt() {
            return value;
        }
        assert!(started.elapsed() < PATIENCE, "never got {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The body of a plain `GET` to the browser's debugging port. The length
/// the answer names is read, since the browser keeps the connection open.
fn get(port: u16, path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
    )
    .ok()?;
    let mut reader = BufReader::new(stream);
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? <= 2 {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().ok()?;
            }
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

/// The state drawn for the check called `name`.
fn state(document: &str, name: &str) -> String {
    let from = document
        .find(&format!(r#"<span class="name">{name}</span>"#))
        .unwrap_or_else(|| panic!("no check named {name}: {document}"));
    let rest = &document[from..];
    let rest = &rest[rest.find(r#"<span class="state">"#).expect("a state") + 20..];
    rest[..rest.find('<').expect("its end")].to_owned()
}

/// The built application and the browser, when both are named.
fn tools() -> Option<(String, String)> {
    let (Ok(dist), Ok(chromium)) = (
        std::env::var("PAAPEOS_TV_DIST"),
        std::env::var("PAAPEOS_TV_CHROMIUM"),
    ) else {
        eprintln!("skipped: PAAPEOS_TV_DIST and PAAPEOS_TV_CHROMIUM are not both set");
        return None;
    };
    Some((dist, chromium))
}

/// What the page says without the house's address, whose port is any number
/// and may hold one of the words that must be gone.
fn but_the_address(words: &str) -> String {
    let Some(start) = words.find("http://127.0.0.1:") else {
        return words.to_owned();
    };
    let rest = &words[start..];
    let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    format!("{}{}", &words[..start], &rest[end..])
}

#[test]
fn the_port_of_the_house_is_no_word_of_the_page() {
    let page = "Name of this TV\n\nhttp://127.0.0.1:44045\nEnglish 404";
    assert_eq!(but_the_address(page), "Name of this TV\n\n\nEnglish 404");
    assert_eq!(but_the_address("Home"), "Home");
}

/// Words no place of the application says.
const GONE: [&str; 22] = [
    "Apps",
    "Activity",
    "System",
    "Diagnosis",
    "More",
    "Overview",
    "Module",
    "The server",
    "the server",
    "No server",
    "answered",
    "404",
    "HTTP",
    "TLS",
    "ADR",
    "AVPlay",
    "Seerr",
    "operator",
    "release",
    "unavailable",
    "request service",
    "Settings",
];

/// Why nothing plays inside paapeOS in a house at a plain address.
const INSECURE: &str = "This television was set up without the server's secure address. \
                        The administrator has to install paapeOS here again.";

const LEFT: u32 = 37;
const UP: u32 = 38;
const RIGHT: u32 = 39;
const DOWN: u32 = 40;
const ENTER: u32 = 13;
const RETURN: u32 = 10009;

#[test]
fn the_application_starts_in_a_browser_that_is_not_a_television() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    // Chromium 94 has no WebAssembly reference types: the glue must not
    // keep its values in a table of them (ADR 38).
    let glue = std::fs::read_to_string(Path::new(&dist).join("paapeos_tv.js")).expect("the glue");
    assert!(
        !glue.contains("externref"),
        "the module was built with reference types"
    );
    let (port, posted) = serve(PathBuf::from(&dist), Media::Flat);
    let page = format!("http://127.0.0.1:{port}/index.html");
    let mut browser = Browser::start(&chromium, "plain");

    // No server: the module replaces the page's first words with the place
    // that asks for the address, and nothing else can be opened.
    browser.open(&page);
    let place = browser.wait_for("the place of the address", |document| {
        document.contains("Server address")
    });
    assert!(!place.contains(r#"id="boot""#), "{place}");
    assert!(place.contains(r#"<nav id="places"></nav>"#), "{place}");
    assert!(place.contains(r#"<span id="where"></span>"#), "{place}");

    // The diagnosis page: what a browser has is measured, and what only a
    // television has is said to be absent, not failed. What answers at the
    // server's address is not paapeOS, and not over https.
    let server = format!("http://127.0.0.1:{port}");
    browser.open(&format!(
        "{page}?start=diagnosis&server={server}&media=https://media.example.org/a.mkv&app=org.example.player"
    ));
    let diagnosis = browser.wait_for("the server's check to finish", |document| {
        document.contains(r#"<span class="name">Server</span>"#)
            && !["WAITING", "RUNNING"].contains(&state(document, "Server").as_str())
    });
    assert_eq!(state(&diagnosis, "Engine"), "OK");
    assert!(
        diagnosis.contains("tizen absent, webapis absent, avplay absent"),
        "{diagnosis}"
    );
    assert_eq!(state(&diagnosis, "Load time"), "OK");
    assert_eq!(state(&diagnosis, "Player"), "NOT ON THIS DEVICE");
    assert_eq!(state(&diagnosis, "Open another app"), "NOT ON THIS DEVICE");
    assert_eq!(state(&diagnosis, "Server"), "FAILED");
    assert!(diagnosis.contains("answered 404 over http"), "{diagnosis}");
    browser.on("item-2-0");
    browser.go(DOWN, "item-3-0");
    browser.shot("tv-diagnosis.png");

    // A server without the shelves of a television has its libraries on the
    // same ones, and by their names in the bar.
    browser.open(&format!("{page}?server={server}"));
    let home = browser.wait_for("the home from the catalogue", |document| {
        document.contains("See all")
    });
    assert_eq!(bar(&mut browser), "Home|Films|Search|This television");
    for words in ["<h1>First film</h1>", "<h2>Films</h2>", "<h3>Watch</h3>"] {
        assert!(home.contains(words), "{words}: {home}");
    }
    // Nothing is said of it that such a server does not tell.
    assert!(!home.contains("Recently added") && !home.contains("Details"));
    browser.on("item-1-0");
    browser.go(DOWN, "item-2-0");
    browser.homely();
    browser.go(UP, "item-1-0");
    browser.shot("tv-flat.png");
    browser.go(UP, "item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.wait_for("the first library page", |document| {
        document.contains("First film") && document.contains("Next page")
    });
    browser.homely();
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    browser.wait_for("the second library page", |document| {
        document.contains("Second film") && !document.contains("Next page")
    });
    browser.press(ENTER);
    browser.wait_for("details before playback", |document| {
        document.contains("Play") && document.contains("Second film")
    });
    browser.homely();
    browser.shot("tv-words.png");
    // A film that cannot play here leaves the person on its details, with
    // the reason: there is no page of failure to come back from.
    // A browser has no application to hand the film to, and this house is not
    // at a secure address: one sentence, with who can change it.
    browser.press(ENTER);
    let refused = browser.wait_for("why it does not play here", |document| {
        document.contains(INSECURE)
    });
    assert!(!refused.contains("playing here"), "{refused}");
    assert!(
        refused.contains("Play</h3>") && refused.contains("Second film"),
        "{refused}"
    );
    browser.press(RETURN);
    browser.wait_for("the film list again", |document| {
        document.contains("Second film") && !document.contains("Play</h3>")
    });
    assert!(posted.lock().expect("what was posted").is_empty());

    handing_over(&mut browser, &page, &server, &posted);

    // A house without media, or with none for this person: one sentence, and
    // what to do.
    let (port, _) = serve(PathBuf::from(dist), Media::Nothing);
    let server = format!("http://127.0.0.1:{port}");
    let page = format!("{server}/index.html?server={server}");
    browser.open(&page);
    let home = browser.wait_for("that there is nothing to watch", |document| {
        document.contains("Nothing to watch here yet.")
    });
    assert!(
        home.contains(
            "The administrator can add a media server in the settings of paapeOS, \
             on a phone or a computer."
        ),
        "{home}"
    );
    assert_eq!(bar(&mut browser), "Home|Search|This television");
    browser.on("item-0-0");
    browser.homely();
    browser.shot("tv-nothing.png");

    signing_out_of_a_house_that_does_not_answer(&mut browser, port, &server, &page);
}

/// Which row and which thing of it has the focus.
fn focused(browser: &mut Browser) -> Option<(u32, u32)> {
    let id = browser.evaluate("(document.querySelector('.item.focus') || {}).id || ''");
    let (row, column) = id.strip_prefix("item-")?.split_once('-')?;
    Some((row.parse().ok()?, column.parse().ok()?))
}

/// Walks to the key that says `name` with the arrows alone, and chooses it.
fn choose_key(browser: &mut Browser, name: &str) {
    let id = browser.evaluate(&format!(
        "[...document.querySelectorAll('.keys .item')].find(k => k.textContent === '{name}').id"
    ));
    let (row, column) = id
        .strip_prefix("item-")
        .and_then(|tail| tail.split_once('-'))
        .unwrap_or_else(|| panic!("no key {name}"));
    let (row, column): (u32, u32) = (row.parse().expect("a row"), column.parse().expect("one"));
    loop {
        let at = eventually("the focus", || focused(browser));
        let key = match at {
            (here, _) if here < row => DOWN,
            (here, _) if here > row => UP,
            (_, here) if here < column => RIGHT,
            (_, here) if here > column => LEFT,
            _ => break,
        };
        browser.press(key);
        eventually("the focus to move", || {
            focused(browser).filter(|now| *now != at)
        });
    }
    browser.press(ENTER);
}

/// Writes in the place of the address with the letters on the screen.
fn write_address(browser: &mut Browser, text: &str) {
    let written = "document.getElementById('request-query').value";
    for letter in text.chars() {
        let expected = browser.evaluate(written) + &letter.to_string();
        choose_key(browser, &letter.to_string());
        eventually("the letter", || {
            (browser.evaluate(written) == expected).then_some(())
        });
    }
}

#[test]
fn a_package_without_a_house_asks_for_its_address_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Nothing);
    let page = format!("http://127.0.0.1:{port}/index.html");
    let server = format!("http://127.0.0.1:{port}");
    let written = "document.getElementById('request-query').value";
    let kept = "String(localStorage.getItem('paapeos-tv-house'))";
    let mut browser = Browser::start(&chromium, "address");
    browser.open(&page);
    let place = browser.wait_for("the place of the address", |document| {
        document.contains("Server address")
    });
    assert!(place.contains("paapeos tv pack --server"), "{place}");
    assert_eq!(browser.evaluate(written), "https://");
    browser.on("item-1-0");
    browser.shot("tv-address.png");

    // The field is this place's own, for the television's keyboard.
    browser.go(UP, "item-0-0");
    browser.press(ENTER);
    eventually("the field to write in", || {
        (browser.evaluate("document.activeElement.id") == "request-query").then_some(())
    });
    browser.press(DOWN);
    eventually("the field left", || {
        (browser.evaluate("document.activeElement.id") != "request-query").then_some(())
    });

    // Nothing written is no address, and is not asked of anybody.
    choose_key(&mut browser, "Connect");
    browser.wait_for("that it is no address", |document| {
        document.contains("That is not an address.")
    });

    // `https://` is there; this house is at a plain address.
    for _ in 0.."s://".len() {
        choose_key(&mut browser, "Delete");
    }
    eventually("four letters less", || {
        (browser.evaluate(written) == "http").then_some(())
    });
    write_address(&mut browser, "://127.0.0.1:1");
    choose_key(&mut browser, "Connect");
    browser.wait_for("that nobody answers there", |document| {
        document.contains("Nothing answers at http://127.0.0.1:1.")
    });
    browser.shot("tv-address-wrong.png");
    assert_eq!(browser.evaluate(kept), "null", "only what answered is kept");

    choose_key(&mut browser, "Delete");
    write_address(&mut browser, &port.to_string());
    choose_key(&mut browser, "Connect");
    browser.wait_for("the sign-in place", |document| {
        document.contains(r#"data-place="sign-in""#) && document.contains(CODE)
    });
    assert_eq!(browser.evaluate(kept), server);
    browser.homely();

    // The next start goes to that house, and this television changes it.
    browser.open(&page);
    browser.wait_for("the home of the house", |document| {
        document.contains("Nothing to watch here yet.")
    });
    to_the_gear(&mut browser);
    browser.press(ENTER);
    browser.wait_for("the way to change the address", |document| {
        document.contains("Change the server address")
            && document.contains(&format!("<li>{server}</li>"))
    });
    browser.on("item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.shot("tv-address-change.png");
    browser.press(ENTER);
    browser.wait_for("the address again", |document| {
        document.contains("Server address")
    });
    assert_eq!(browser.evaluate(written), server);
    browser.press(RETURN);
    browser.wait_for("this television again", |document| {
        document.contains(r#"data-place="this-tv""#)
    });
    assert_eq!(browser.evaluate(kept), server);

    // A house that lets nobody in without a credential is a house too.
    get(port, "/close").expect("the house is closed");
    browser.press(ENTER);
    browser.wait_for("the address once more", |document| {
        document.contains("Server address")
    });
    choose_key(&mut browser, "Connect");
    browser.wait_for("the sign-in place of the closed house", |document| {
        document.contains(r#"data-place="sign-in""#) && document.contains(CODE)
    });
    assert_eq!(browser.evaluate(kept), server);
}

/// Somebody searches and signs out, and somebody else signs in.
fn signing_out_of_a_house_that_does_not_answer(
    browser: &mut Browser,
    port: u16,
    server: &str,
    page: &str,
) {
    let key = format!("paapeos-tv-credential:{server}");
    let kept = format!("String(localStorage.getItem('{key}'))");
    // Nobody is signed in, which this television says, with the way in; and
    // from there Return leads back.
    browser.go(RIGHT, "item-0-1");
    browser.go(RIGHT, "item-0-2");
    browser.press(ENTER);
    browser.wait_for("that nobody is signed in", |document| {
        document.contains("<h2>Nobody is signed in on this television</h2>")
    });
    browser.on("item-3-0");
    browser.homely();
    browser.shot("tv-nobody.png");
    let code = |document: &str| {
        document.contains(CODE)
            && document.contains(r#"<div class="qr"><img"#)
            && document.contains("Or open the address and give the code <b>47</b>.")
            && document.contains("<span>Server</span><b>paapeos.example.org</b>")
    };
    browser.press(ENTER);
    let opened = browser.wait_for("the code", code);
    assert!(!opened.contains("WDJB-MJHT"), "{opened}");
    browser.on("item-1-0");
    browser.homely();
    browser.shot("tv-sign-in.png");
    browser.press(RETURN);
    browser.wait_for("this television again", |document| {
        document.contains(r#"data-place="this-tv""#)
    });
    browser.on("item-3-0");
    // The search asks for the sign-in before any letter, and behind it there
    // is only the way out.
    browser.go(UP, "item-0-2");
    browser.go(LEFT, "item-0-1");
    browser.press(ENTER);
    browser.wait_for("the code before the search", code);
    browser.press(RETURN);
    browser.wait_for("the way out", |document| {
        code(document) && document.contains("Press return again to leave paapeOS.")
    });

    // Signed in, and with something searched for.
    browser.evaluate(&format!("localStorage.setItem('{key}', 'a-credential')"));
    browser.open(page);
    browser.wait_for("that there is nothing to watch", |document| {
        document.contains("Nothing to watch here yet.")
    });
    browser.on("item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.press(ENTER);
    browser.press(ENTER);
    for row in 4..11 {
        browser.go(DOWN, &format!("item-{row}-0"));
    }
    browser.press(ENTER);
    browser.wait_for("that nobody can be asked", |document| {
        document.contains("Titles cannot be requested from this server yet.")
    });
    browser.homely();
    let written = "document.getElementById('request-query').value";
    assert_eq!(browser.evaluate(written), "aa");
    for row in (2..10).rev() {
        browser.go(UP, &format!("item-{row}-0"));
    }
    browser.go(UP, "item-0-1");

    // Signing out where the server does not end the session: the television
    // forgets the credential all the same, and says so.
    browser.go(RIGHT, "item-0-2");
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.press(ENTER);
    browser.wait_for("the question", |document| {
        document.contains("<h2>Sign out of this television?</h2>")
    });
    browser.on("item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.press(ENTER);
    browser.wait_for("that the house was not told", |document| {
        code(document) && document.contains("the session expires automatically")
    });
    assert_eq!(browser.evaluate(&kept), "null");

    // Who signs in next, on the way to the search, finds nothing written.
    browser.on("item-1-0");
    // It begins at the home.
    browser.go(UP, "item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    eventually("the code before the search", || {
        let here = browser.evaluate("document.querySelector('.place.here').textContent");
        (here == "Search" && code(&browser.document())).then_some(())
    });
    get(port, "/approve").expect("the television is approved");
    browser.wait_for("the search of somebody else", |document| {
        document.contains(r#"data-place="search""#)
    });
    assert_eq!(browser.evaluate(&kept), "another");
    assert_eq!(browser.evaluate(written), "");
    let search = browser.document();
    assert!(!search.contains("Titles cannot be asked for"), "{search}");
}

/// A code nobody answers is asked for again for an hour and no longer: the
/// administrators are told of each. The remote asks for another at any time,
/// keeping the focus, and a refusal is not asked again by itself.
#[test]
fn a_code_is_renewed_a_number_of_times_and_a_refusal_is_not() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Codes);
    let server = format!("http://127.0.0.1:{port}");
    let mut browser = Browser::start(&chromium, "codes");
    let asked = || get(port, "/codes").expect("the codes are counted");
    let digits = |count: u32| format!(r#"aria-label="Verification code {count}">{count}</p>"#);

    // Nothing is pressed: the first code is asked for when it opens.
    browser.open(&format!("{server}/index.html?server={server}"));
    browser.wait_for("the first code", |document| {
        document.contains("Waiting for approval") && document.contains(&digits(47))
    });
    browser.wait_for("that nobody answered", |document| {
        document.contains("Request expired") && document.contains("Request again")
    });
    browser.on("item-1-0");
    browser.homely();
    browser.shot("tv-sign-in-expired.png");
    assert_eq!(asked(), "13", "one, and twelve renewals");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(asked(), "13", "then it waits for the remote");

    get(port, "/stay").expect("the codes last");
    browser.press(ENTER);
    browser.wait_for("another code", |document| document.contains(&digits(60)));
    browser.on("item-1-0");
    browser.press(ENTER);
    browser.wait_for("the one after it", |document| {
        document.contains(&digits(61)) && !document.contains(&digits(60))
    });
    browser.on("item-1-0");
    // The bar of places is there for who goes up to it.
    let bar = "getComputedStyle(document.getElementById('places')).opacity";
    assert_eq!(browser.evaluate(bar), "0");
    browser.press(UP);
    eventually("the bar of places", || {
        (browser.evaluate(bar) == "1").then_some(())
    });
    // Opened again while it waits, the television keeps its code.
    browser.open(&format!("{server}/index.html?server={server}"));
    browser.wait_for("the same code", |document| document.contains(&digits(61)));
    assert_eq!(asked(), "15");

    get(port, "/refuse").expect("the request is refused");
    browser.wait_for("the refusal", |document| {
        document.contains("Access refused")
            && document.contains("The administrator refused the request.")
    });
    browser.on("item-1-0");
    browser.shot("tv-sign-in-refused.png");
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(asked(), "15", "nobody is asked again after a refusal");
}

/// The bar on the screen means what it says, also while the home is asked
/// again and the answer would change it.
#[test]
fn a_house_without_a_media_server_keeps_its_bar() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Bare);
    let mut browser = Browser::start(&chromium, "bare");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    browser.wait_for("that there is nothing to watch", |document| {
        document.contains("Nothing to watch here yet.")
    });
    assert_eq!(bar(&mut browser), "Home|Search|This television");
    browser.on("item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.press(RETURN);
    browser.wait_for("the home again", |document| {
        document.contains(r#"data-place="home""#)
    });
    browser.on("item-0-1");
    // The home has answered by now, and its catalogue not yet.
    std::thread::sleep(Duration::from_millis(700));
    browser.press(ENTER);
    let search = browser.wait_for("another place", |document| {
        !document.contains(r#"data-place="home""#)
    });
    assert!(search.contains(r#"data-place="search""#), "{search}");
}

/// The names in the bar of places, in order.
fn bar(browser: &mut Browser) -> String {
    browser.evaluate("[...document.querySelectorAll('.place')].map(e => e.textContent).join('|')")
}

/// From the first row to the last place of the bar, which is this television.
fn to_the_gear(browser: &mut Browser) {
    browser.go(UP, "item-0-0");
    for _ in 0..10 {
        let there = "String(!!document.querySelector('.gear.focus'))";
        if browser.evaluate(there) == "true" {
            return;
        }
        browser.press(RIGHT);
    }
    panic!("no gear in the bar: {}", bar(browser));
}

/// How many pictures of the server are on the page, and that none of them
/// is a file of the package or an address of the network.
fn pictures(browser: &mut Browser) -> usize {
    browser
        .evaluate(
            "String([...document.querySelectorAll('.filled')].filter(e => \
             e.style.backgroundImage.startsWith('url(\"data:image/webp;base64,')).length)",
        )
        .parse()
        .expect("a number")
}

/// Waits for the reason a film did not play, which stays when the place it
/// was chosen from has been asked again.
fn refused_and_said(browser: &mut Browser) {
    let said = |document: &str| document.contains(INSECURE);
    browser.wait_for("why the film did not play", said);
    std::thread::sleep(Duration::from_millis(500));
    let still = browser.document();
    assert!(said(&still), "{still}");
}

/// Who leaves the home and is back before its first pictures have come finds
/// all of them there in the end, those not asked for yet as well.
#[test]
fn pictures_left_behind_are_asked_for_again() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::SlowHouse);
    let mut browser = Browser::start(&chromium, "slow");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    browser.wait_for("the shelves", |document| document.contains("See all"));
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    browser.wait_for("the series", |document| {
        document.contains(r#"data-place="title""#)
    });
    browser.press(RETURN);
    browser.wait_for("the home again", |document| {
        document.contains(r#"data-place="home""#)
    });
    eventually("every picture of the home", || {
        (pictures(&mut browser) == 12).then_some(())
    });
}

/// A server that was stopped: the home says so in the page's language, with
/// Try again in focus, and comes back by itself. The report is shown before
/// it is sent, kept when it cannot arrive, and offered again at the next
/// start.
#[test]
fn a_server_that_is_gone_is_said_so_and_the_home_comes_back() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let down = Arc::new(AtomicBool::new(true));
    let (port, posted) = serve_while(PathBuf::from(dist), Media::House, Arc::clone(&down));
    let mut browser = Browser::start(&chromium, "gone");
    let page =
        format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}&lang=pt-BR");
    browser.open(&page);

    let gone = browser.wait_for("the failure", |document| {
        document.contains("O servidor não está respondendo.")
    });
    for words in [
        "Há novas tentativas automáticas.",
        "Código T-NET-000, às ",
        "Tentar de novo</h3>",
        "Relatar</h3>",
        "Detalhes</h3>",
        // The bar of places stays.
        r#"id="item-0-0""#,
    ] {
        assert!(gone.contains(words), "{words}: {gone}");
    }
    // What the machine said is not in front.
    assert!(!gone.contains("O servidor não deu uma resposta"), "{gone}");
    browser.on("item-2-0");
    // The code is low in the corner, on the screen.
    let code = browser.evaluate(
        "String(Math.round(document.querySelector('.failing .detail')\
         .getBoundingClientRect().top))",
    );
    assert_eq!(code, "964");
    browser.shot("tv-failure.png");

    browser.go(RIGHT, "item-2-1");
    browser.go(RIGHT, "item-2-2");
    browser.press(ENTER);
    browser.wait_for("what the machine said", |document| {
        document.contains("O servidor não deu uma resposta")
    });
    browser.press(RETURN);
    browser.wait_for("the failure again", |document| {
        document.contains("Tentar de novo</h3>")
    });
    browser.on("item-2-0");

    // The report shows all it holds, and nothing is sent yet.
    browser.go(RIGHT, "item-2-1");
    browser.press(ENTER);
    let shown = browser.wait_for("the report", |document| {
        document.contains("O que será enviado")
    });
    for words in [
        concat!("Aplicativo: paapeOS TV ", env!("CARGO_PKG_VERSION")),
        "Sistema: unknown",
        "Lugar: home",
        "Código: T-NET-000",
        "Hora: 20",
        "Passos: home",
        "Enviar</h3>",
    ] {
        assert!(shown.contains(words), "{words}: {shown}");
    }
    browser.on("item-2-0");
    browser.shot("tv-failure-report.png");
    browser.press(ENTER);
    browser.wait_for("that it did not arrive", |document| {
        document.contains("Não foi enviado.")
    });
    browser.press(RETURN);
    browser.wait_for("the failure after the report", |document| {
        document.contains("Tentar de novo</h3>")
    });
    assert!(posted.lock().expect("what was posted").is_empty());

    // The server is back: the home appears without a key.
    down.store(false, Ordering::SeqCst);
    let home = browser.wait_for("the home by itself", |document| {
        document.contains("Três Luas de Vidro")
    });
    assert!(!home.contains("T-NET-000"), "{home}");
    assert_eq!(
        browser.evaluate("document.documentElement.classList.contains('failing') ? 'yes' : 'no'"),
        "no"
    );
    browser.on("item-1-0");

    // The next start offers the report that was kept, and sends it only
    // when told to.
    browser.open(&page);
    browser.wait_for("the report kept from before", |document| {
        document.contains("Há um relato para enviar") && document.contains("Não enviar</h3>")
    });
    assert!(posted.lock().expect("what was posted").is_empty());
    browser.on("item-2-0");
    browser.press(ENTER);
    browser.wait_for("that the server has it", |document| {
        document.contains("Enviado ao seu servidor.")
    });
    let sent = posted.lock().expect("what was posted").clone();
    assert_eq!(sent.len(), 1);
    let report: serde_json::Value = serde_json::from_str(&sent[0]).expect("a report");
    let mut holds: Vec<_> = report
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    holds.sort_unstable();
    assert_eq!(
        holds,
        ["at", "client", "code", "place", "steps", "system", "version"]
    );
    assert_eq!(report["client"], "tv");
    assert_eq!(report["code"], "T-NET-000");
    browser.press(RETURN);
    browser.wait_for("the home after it", |document| {
        document.contains("Três Luas de Vidro")
    });
    assert_eq!(
        browser.evaluate("String(Object.keys(localStorage).filter(k => k.includes('report')))"),
        ""
    );
}

/// The places the home leads to come back by themselves too, and a search
/// that fails leaves its letters on the screen.
#[test]
fn the_games_and_the_requests_come_back_and_the_search_keeps_its_letters() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    for (media, name, there) in [
        (Media::Games, "Games", "Where to play"),
        (Media::Following, "Requests", "1 on the way"),
    ] {
        let down = Arc::new(AtomicBool::new(false));
        let (port, _) = serve_while(PathBuf::from(&dist), media, Arc::clone(&down));
        let mut browser = Browser::start(&chromium, &format!("gone-{name}"));
        browser.open(&format!(
            "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
        ));
        browser.wait_for("the entry of the bar", |document| {
            document.contains(&format!(r#"id="item-0-3">{name}</div>"#))
        });
        browser.on("item-1-0");
        browser.go(UP, "item-0-0");
        for column in 1..4 {
            browser.go(RIGHT, &format!("item-0-{column}"));
        }
        down.store(true, Ordering::SeqCst);
        browser.press(ENTER);
        let gone = browser.wait_for("the failure of the place", |document| {
            document.contains("The server is not answering.")
        });
        assert!(gone.contains("Code T-NET-000, at "), "{gone}");
        down.store(false, Ordering::SeqCst);
        let back = browser.wait_for("the place by itself", |document| document.contains(there));
        assert!(!back.contains("T-NET-000"), "{back}");

        if media == Media::Following {
            browser.go(UP, "item-0-3");
            browser.go(RIGHT, "item-0-4");
            browser.press(ENTER);
            browser.wait_for("the letters", |document| {
                document.contains(r#"id="request-query""#)
            });
            down.store(true, Ordering::SeqCst);
            browser.press(ENTER);
            browser.press(ENTER);
            // Down the letters to the key that searches.
            for row in 4..11 {
                browser.go(DOWN, &format!("item-{row}-0"));
            }
            browser.press(ENTER);
            let failed = browser.wait_for("the failure of the search", |document| {
                document.contains("The server is not answering. (T-NET-000)")
            });
            assert!(failed.contains(r#"id="request-query""#), "{failed}");
        }
    }
}

/// A film that was begun goes on where it was left, and starts again only
/// when that is what was chosen.
#[test]
fn a_film_that_was_begun_goes_on_or_starts_again_in_the_application() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::FilmHouse);
    let mut browser = Browser::start(&chromium, "film");
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    let opened = |document: &str| document.contains("Films app opened");

    browser.wait_for("the shelves", |document| document.contains("See all"));
    browser.on("item-1-0");
    browser.press(ENTER);
    browser.wait_for("the application opened", opened);
    browser.shot("tv-handing-over.png");
    browser.press(RETURN);
    browser.wait_for("the home again", |document| document.contains("See all"));
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    browser.wait_for("the film's page", |document| {
        document.contains("From the beginning")
    });
    browser.on("item-1-0");
    browser.shot("tv-film.png");
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    browser.wait_for("the application opened again", opened);
    browser.press(RETURN);
    browser.wait_for("the film's page again", |document| {
        document.contains("From the beginning")
    });
    browser.on("item-1-1");
    browser.go(LEFT, "item-1-0");
    browser.press(ENTER);
    browser.wait_for("the application opened a third time", opened);

    let asked =
        |resume| format!(r#"{{"item":"km94","own":true,"platform":"tizen","resume":{resume}}}"#);
    assert_eq!(
        *posted.lock().expect("what was posted"),
        [asked(true), asked(false), asked(true)]
    );
}

#[test]
fn a_house_is_walked_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, asked) = serve(PathBuf::from(dist), Media::House);
    let mut browser = Browser::start(&chromium, "house");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));

    // Home: a title presented large, and under it the shelves.
    let home = browser.wait_for("the shelves", |document| {
        document.contains("Continue watching") && document.contains("See all")
    });
    browser.on("item-1-0");
    for words in [
        "Continue where you left off",
        "<h1>Três Luas de Vidro</h1>",
        "Season 2, episode 5: The map on the wall",
        "23 min left",
        "S1 E7, 11 min left",
        "Film, 48 min left",
        "S4 E1, next",
        "4 left to watch",
    ] {
        assert!(home.contains(words), "{words}: {home}");
    }
    // The libraries of the house are places of the bar, by their own names.
    assert!(home.contains(r#"here" id="item-0-0">Home</div>"#), "{home}");
    assert!(
        home.contains(r#"id="item-0-1">Series</div>"#)
            && home.contains(r#"id="item-0-2">Films</div>"#),
        "{home}"
    );
    // This server follows no requests: no entry, no row and no error.
    assert!(
        !home.contains(">Requests</div>") && !home.contains("Requests on their way"),
        "{home}"
    );
    // Five begun, five series and two films: each has its picture, and it
    // came from the server.
    eventually("the pictures of the home", || {
        (pictures(&mut browser) == 12).then_some(())
    });
    browser.homely();
    browser.shot("tv-home.png");

    // The bar of places is reached from the first row and left to it.
    browser.go(RIGHT, "item-1-1");
    browser.go(UP, "item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.shot("tv-bar.png");
    browser.go(DOWN, "item-1-1");
    browser.go(DOWN, "item-2-0");
    for column in 1..5 {
        browser.go(RIGHT, &format!("item-2-{column}"));
    }
    browser.go(DOWN, "item-3-0");
    browser.shot("tv-shelves.png");

    // A series: it opens at the season of the next episode.
    browser.press(ENTER);
    let series = browser.wait_for("the series and its episodes", |document| {
        document.contains("The map on the wall") && document.contains(r#"data-place="title""#)
    });
    browser.on("item-1-0");
    for words in [
        "Continue S2 E5",
        "2025, 2 seasons here",
        "A mapmaker goes back",
        "10 of 10 watched",
        "4 of 8 watched",
        // Whatever led here, the person is among the series.
        r#"here" id="item-0-1">Series</div>"#,
    ] {
        assert!(series.contains(words), "{words}: {series}");
    }
    browser.homely();
    browser.shot("tv-series.png");
    browser.go(DOWN, "item-2-1");
    // Another season, and back to the second.
    browser.go(LEFT, "item-2-0");
    browser.press(ENTER);
    let first = browser.wait_for("the first season", |document| document.contains("Low tide"));
    assert!(!first.contains("The map on the wall"), "{first}");
    assert_eq!(first.matches(r#"class="watched""#).count(), 10);
    browser.go(RIGHT, "item-2-1");
    browser.press(ENTER);
    let second = browser.wait_for("the second season", |document| {
        document.contains("The map on the wall")
    });
    assert!(
        second.contains(r#"season here focus" id="item-2-1""#),
        "{second}"
    );
    assert_eq!(second.matches(r#"class="watched""#).count(), 4);
    assert!(
        second.contains("5. The map on the wall") && second.contains("48 min, 23 left"),
        "{second}"
    );
    // Focus enters the season at the episode to watch next.
    browser.go(DOWN, "item-3-4");
    eventually("the season's stills and what is behind it", || {
        (pictures(&mut browser) == 7).then_some(())
    });
    browser.shot("tv-details.png");

    // An episode is watched, which this page over plain HTTP cannot do: the
    // person is still on the series, and focus on the episode.
    browser.press(ENTER);
    refused_and_said(&mut browser);
    browser.on("item-3-4");
    browser.go(LEFT, "item-3-3");
    browser.press(RETURN);
    browser.wait_for("the home again", |document| {
        document.contains("Continue watching")
    });
    browser.on("item-3-0");

    // A library, from the bar, and its next page.
    for row in ["item-2-0", "item-1-0", "item-0-0", "item-0-1", "item-0-2"] {
        let key = if row.starts_with("item-0-") && row != "item-0-0" {
            RIGHT
        } else {
            UP
        };
        browser.go(key, row);
    }
    browser.press(ENTER);
    let films = browser.wait_for("the films", |document| document.contains("Next page"));
    assert!(films.contains("<h1>Films</h1>"), "{films}");
    assert!(
        films.contains(r#"here" id="item-0-2">Films</div>"#),
        "{films}"
    );
    browser.on("item-2-0");
    browser.homely();
    browser.shot("tv-library.png");
    browser.press(ENTER);
    refused_and_said(&mut browser);
    browser.on("item-2-0");
    browser.go(RIGHT, "item-2-1");
    browser.go(RIGHT, "item-2-2");
    browser.press(ENTER);
    browser.wait_for("the next page of films", |document| {
        document.contains("Baía Escura")
    });
    // From the bar, Home is the first place again, and nothing is behind it.
    browser.on("item-2-0");
    browser.go(UP, "item-0-2");
    browser.go(LEFT, "item-0-1");
    browser.go(LEFT, "item-0-0");
    browser.press(ENTER);
    browser.wait_for("the home from the bar", |document| {
        document.contains("Continue watching")
    });
    browser.on("item-1-0");
    // The search starts on its first letter; its field, over the letters,
    // is written in with the keyboard of the television, and Return leaves.
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.go(UP, "item-2-0");
    browser.press(ENTER);
    eventually("the field of the search", || {
        (browser.evaluate("document.activeElement.id") == "request-query").then_some(())
    });
    browser.homely();
    browser.shot("tv-search.png");
    browser.press(RETURN);
    browser.wait_for("the home from the search", |document| {
        document.contains("Continue watching")
    });
    browser.on("item-1-0");
    browser.press(RETURN);
    browser.wait_for("the way out", |document| {
        document.contains("Press return again to leave paapeOS.")
    });
    browser.homely();
    // No screen the server has for its other clients was asked for.
    let asked = asked.lock().expect("what was asked");
    assert!(asked.is_empty(), "{asked:?}");
}

/// The bar follows the person's menu: the places it has on, in its order.
#[test]
fn the_bar_follows_the_persons_menu() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(&dist), Media::Menu);
    let mut browser = Browser::start(&chromium, "menu");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    browser.wait_for("the home", |document| {
        document.contains("Continue watching")
    });
    eventually("the order of the menu", || {
        (bar(&mut browser) == "Games|Home|Series|Films|Requests|Search|This television")
            .then_some(())
    });

    // A module turned off leaves the bar.
    let (port, _) = serve(PathBuf::from(&dist), Media::MenuWithoutMedia);
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    browser.wait_for("the home again", |document| {
        document.contains("Continue watching")
    });
    eventually("the media turned off", || {
        (bar(&mut browser) == "Games|This television").then_some(())
    });
}

/// A library there is no room for in the bar is one step further, and the
/// bar stays whole on the screen however long the names are.
#[test]
fn more_libraries_than_the_bar_holds_are_behind_one_entry() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Libraries);
    let mut browser = Browser::start(&chromium, "libraries");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));
    // This server lists no titles: the home has the libraries themselves.
    browser.wait_for("the libraries", |document| {
        document.contains("Home videos</h3>")
    });
    assert_eq!(
        bar(&mut browser),
        "Home|Films of the whole family|Documentaries and nature|Library|Games|Requests|\
         Search|This television"
    );
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    // Whatever has the focus, the places end before the clock begins.
    for column in 0..8 {
        if column > 0 {
            browser.go(RIGHT, &format!("item-0-{column}"));
        }
        let over = browser.evaluate(
            "[...document.querySelectorAll('.place')].map(e => e.getBoundingClientRect().right)\
             .filter(right => right > document.getElementById('clock')\
             .getBoundingClientRect().left).join()",
        );
        assert_eq!(over, "", "over the clock with the focus at {column}");
    }
    browser.shot("tv-full-bar.png");
    for column in (3..7).rev() {
        browser.go(LEFT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    let all = browser.wait_for("every library", |document| {
        document.contains("<h1>Library</h1>") && document.contains("Concerts")
    });
    assert!(
        all.contains(r#"here" id="item-0-3">Library</div>"#),
        "{all}"
    );
    browser.on("item-2-0");
    browser.homely();
    browser.press(RETURN);
    browser.wait_for("the home again", |document| {
        document.contains(r#"data-place="home""#)
    });
    browser.on("item-1-0");
}

/// This television: who, where, which version, and signing out only after
/// the question.
#[test]
fn this_television_says_whose_it_is_and_signs_out_after_a_question() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, asked) = serve(PathBuf::from(dist), Media::House);
    let mut browser = Browser::start(&chromium, "this-tv");
    let server = format!("http://127.0.0.1:{port}");
    let page = format!("{server}/index.html?server={server}");
    let key = format!("paapeos-tv-credential:{server}");
    let kept = format!("String(localStorage.getItem('{key}'))");
    let asked = move || asked.lock().expect("what was asked").clone();
    let shelves = |document: &str| document.contains("See all");
    browser.open(&page);
    browser.wait_for("the shelves", shelves);

    // Without a credential there is nothing to sign out of.
    to_the_gear(&mut browser);
    browser.shot("tv-gear.png");
    let named = browser.evaluate("document.querySelector('.gear').innerText");
    assert_eq!(named, "This television", "its name comes with the focus");
    browser.press(ENTER);
    let place = browser.wait_for("this television", |document| {
        document.contains("<h1>This television</h1>") && document.contains("<h2>Ana</h2>")
    });
    assert!(!place.contains("Sign out"), "{place}");

    // Signed in: the same place, and Return leads back to where focus was.
    browser.evaluate(&format!("localStorage.setItem('{key}', 'a-credential')"));
    browser.open(&page);
    browser.wait_for("the shelves", shelves);
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    let to_this_tv = |browser: &mut Browser| {
        to_the_gear(browser);
        browser.press(ENTER);
        browser.wait_for("this television", |document| {
            document.contains(r#"data-place="this-tv""#) && document.contains("<h2>Ana</h2>")
        })
    };
    let place = to_this_tv(&mut browser);
    let version = format!("<li>paapeOS {}</li>", env!("CARGO_PKG_VERSION"));
    for words in [
        "Who is signed in on this TV",
        "Operator",
        "Name of this TV: Television",
        &format!("<li>{server}</li>"),
        "<li>English</li>",
        &version,
        r#"<div class="item place gear here""#,
    ] {
        assert!(place.contains(words), "{words}: {place}");
    }
    browser.on("item-3-0");
    browser.homely();
    browser.shot("tv-this-tv.png");
    browser.press(RETURN);
    browser.wait_for("the home again", shelves);
    browser.on("item-1-1");

    // The question starts at staying, by either way out of it.
    to_this_tv(&mut browser);
    browser.on("item-3-0");
    for stay in [ENTER, RETURN] {
        browser.press(ENTER);
        browser.wait_for("the question", |document| {
            document.contains("<h2>Sign out of this television?</h2>")
        });
        browser.on("item-3-0");
        browser.homely();
        browser.shot("tv-sign-out.png");
        browser.press(stay);
        browser.wait_for("no question", |document| {
            !document.contains("Sign out of this television?")
        });
        browser.on("item-3-0");
    }
    assert_eq!(browser.evaluate(&kept), "a-credential");
    assert!(asked().is_empty(), "{:?}", asked());

    // Signing out: forgotten here, and the session ended there.
    browser.press(ENTER);
    browser.wait_for("the question", |document| {
        document.contains("<h2>Sign out of this television?</h2>")
    });
    browser.on("item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.press(ENTER);
    browser.wait_for("the sign-in place, and that it is out", |document| {
        document.contains(CODE) && document.contains("This television is signed out.")
    });
    assert_eq!(browser.evaluate(&kept), "null");
    let ended = "DELETE /api/v1/sessions/this-one".to_owned();
    assert!(asked().contains(&ended), "{:?}", asked());
    browser.homely();
    browser.shot("tv-signed-out.png");
}

#[test]
fn what_was_asked_for_is_followed_and_a_subtitle_asked_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Following);
    let mut browser = Browser::start(&chromium, "following");
    browser.open(&format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}"
    ));

    // The home has a row of what is on its way, and the bar a place for it.
    let home = browser.wait_for("the requests on the home", |document| {
        document.contains("Requests on their way")
            && document.contains("Downloading · 37% · 21 min left")
            && document.contains(r#"id="item-0-3">Requests</div>"#)
    });
    assert!(home.contains("Stuck: the download stopped."), "{home}");
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    let requests = browser.wait_for("the requests", |document| {
        document.contains("1 downloading, 1 on the way, 1 with a problem")
    });
    for words in [
        "<b>37%</b>",
        "21 min left",
        "asked by ana",
        ">Downloading</li>",
    ] {
        assert!(requests.contains(words), "{words}: {requests}");
    }
    browser.on("item-2-0");
    eventually("the posters of what is on its way", || {
        (pictures(&mut browser) == 3).then_some(())
    });
    browser.homely();
    browser.shot("tv-requests.png");

    // The place asks again: the film is there, it says so, and it opens.
    browser.wait_for("the arrival", |document| {
        document.contains("Quilômetro 94 is available.") && document.contains(">Open</span>")
    });
    browser.on("item-2-0");
    browser.shot("tv-requests-arrived.png");
    browser.press(ENTER);
    browser.wait_for("the film's page", |document| {
        document.contains("<h1>Quilômetro 94</h1>") && document.contains("From the beginning")
    });
    browser.press(RETURN);
    browser.wait_for("the requests again", |document| {
        document.contains(r#"data-place="requests""#)
    });
    browser.on("item-2-0");

    // What is stuck says why, and what can be done.
    browser.go(DOWN, "item-3-0");
    browser.press(ENTER);
    let why = browser.wait_for("why it is stuck", |document| {
        document.contains("You can wait, or ask the administrator.")
    });
    assert!(
        why.contains("Stuck: the download stopped.") && !why.contains("The download has no peers."),
        "{why}"
    );
    eventually("its poster beside the words", || {
        (pictures(&mut browser) == 1).then_some(())
    });
    browser.homely();
    browser.press(RETURN);
    browser.wait_for("the requests once more", |document| {
        document.contains(r#"data-place="requests""#)
    });
    browser.on("item-3-0");

    // The episode of the home has a page, with its subtitles beside it.
    browser.go(UP, "item-2-0");
    browser.go(UP, "item-0-3");
    for column in (0..3).rev() {
        browser.go(LEFT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.wait_for("the home from the bar", |document| {
        document.contains("Continue watching")
    });
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.go(RIGHT, "item-1-2");
    browser.press(ENTER);
    let episode = browser.wait_for("the subtitles of the episode", |document| {
        document.contains("Subtitles: English")
    });
    assert!(episode.contains("Ask for Portuguese"), "{episode}");
    browser.on("item-1-0");
    browser.go(DOWN, "item-4-0");
    browser.shot("tv-subtitles.png");
    browser.press(ENTER);
    browser.wait_for("the search for a subtitle", |document| {
        document.contains("Searching for Portuguese…")
    });
    browser.wait_for("the subtitle found", |document| {
        document.contains("Subtitle found.")
    });
    browser.shot("tv-subtitles-found.png");
    let sent = posted.lock().expect("what was posted").clone();
    let sent: Vec<serde_json::Value> = sent
        .iter()
        .filter_map(|body| serde_json::from_str(body).ok())
        .collect();
    assert_eq!(
        sent,
        [
            serde_json::json!({"kind": "episode", "tvdb": 12345, "season": 2, "episode": 5,
            "language": "pt", "confirm": true})
        ]
    );

    // The search, written with its own letters; asking is confirmed.
    // Its button is gone, and focus is back on the page's actions.
    browser.on("item-1-0");
    browser.go(UP, "item-0-1");
    for column in 2..5 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.go(RIGHT, "item-3-2");
    browser.press(ENTER);
    browser.go(DOWN, "item-4-0");
    browser.go(DOWN, "item-5-0");
    browser.go(RIGHT, "item-5-1");
    browser.go(RIGHT, "item-5-2");
    browser.press(ENTER);
    // Writing does not search: the key under the letters does.
    assert_eq!(
        browser.evaluate("document.getElementById('request-query').value"),
        "co"
    );
    assert!(!browser.document().contains("In the library</h2>"));
    for row in 6..11 {
        browser.press(DOWN);
        browser.on(&format!("item-{row}-0"));
    }
    // A search that takes its time does not take the focus from who writes on.
    browser.evaluate(
        "window.held = []; window.plain = window.fetch; window.fetch = (ask, how) => \
         String(ask.url || ask).includes('/media/search') \
         ? new Promise(go => held.push(() => go(plain.call(window, ask, how)))) \
         : plain.call(window, ask, how); ''",
    );
    browser.press(ENTER);
    eventually("the search under way", || {
        (browser.evaluate("String(held.length)") == "1").then_some(())
    });
    browser.go(UP, "item-9-0");
    browser.go(UP, "item-8-0");
    browser.press(ENTER);
    browser.evaluate("window.fetch = plain; held[0](); ''");
    std::thread::sleep(Duration::from_secs(1));
    browser.on("item-8-0");
    assert!(!browser.document().contains("In the library</h2>"));
    browser.go(DOWN, "item-9-0");
    browser.go(RIGHT, "item-9-1");
    browser.press(ENTER);
    assert_eq!(
        browser.evaluate("document.getElementById('request-query').value"),
        "co"
    );
    browser.go(DOWN, "item-10-0");
    browser.press(ENTER);
    browser.wait_for("the answers", |document| {
        document.contains("The request includes every season.")
    });
    // The first of them takes the focus.
    browser.on("item-11-0");
    // Five of the six to ask for have a poster, and the other none.
    eventually("the posters of the answers", || {
        let filled = browser.evaluate("String(document.querySelectorAll('.best .filled').length)");
        (filled == "5").then_some(())
    });
    browser.homely();
    browser.shot("tv-search-answers.png");
    // What the house has opens on its own page.
    browser.press(ENTER);
    browser.wait_for("the page of a title found in the house", |document| {
        document.contains(r#"data-place="title""#) && document.contains("Continue S2 E5")
    });
    browser.press(RETURN);
    browser.wait_for("the search again", |document| {
        document.contains(r#"data-place="search""#)
    });
    browser.on("item-11-0");
    browser.go(DOWN, "item-12-0");
    browser.press(ENTER);
    let confirm = browser.wait_for("the confirmation", |document| {
        document.contains("Request all seasons")
    });
    assert!(confirm.contains("Cancel</h3>"), "{confirm}");
    eventually("the poster of what is asked for", || {
        (pictures(&mut browser) == 1).then_some(())
    });
    browser.shot("tv-asking.png");
    browser.press(RETURN);
    browser.wait_for("the answers again", |document| {
        document.contains("The request includes every season.")
    });
    browser.on("item-12-0");
}

#[test]
fn seasons_and_a_subtitle_are_chosen_and_a_request_is_taken_back() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let down = Arc::new(AtomicBool::new(false));
    let (port, posted) = serve_while(PathBuf::from(dist), Media::Asking, down.clone());
    let mut browser = Browser::start(&chromium, "asking");
    let server = format!("http://127.0.0.1:{port}");
    let page = format!("{server}/index.html?server={server}");
    let place = |name: &str| {
        let name = format!(r#"data-place="{name}""#);
        move |document: &str| document.contains(&name)
    };
    browser.open(&page);
    browser.wait_for("the home", place("home"));
    let credential =
        format!("localStorage.setItem('paapeos-tv-credential:{server}', 'a-credential')");
    browser.evaluate(&credential);
    browser.open(&page);
    browser.wait_for("the home, signed in", |document| {
        document.contains("Requests on their way")
    });

    // The search, while the house does not answer: it is asked again by
    // itself, and the answers do not take the focus then.
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..5 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.on("item-3-0");
    browser.press(ENTER);
    browser.press(ENTER);
    for row in 4..11 {
        browser.go(DOWN, &format!("item-{row}-0"));
    }
    down.store(true, Ordering::SeqCst);
    browser.press(ENTER);
    browser.wait_for("the search that failed", |document| {
        document.contains("(T-NET-000)")
    });
    down.store(false, Ordering::SeqCst);
    let found = browser.wait_for("the answers, by themselves", |document| {
        document.contains("To ask for")
    });
    assert!(found.contains("Ask for other seasons"), "{found}");
    browser.on("item-10-0");

    // Only what is missing can be chosen, and only that is sent.
    browser.go(RIGHT, "item-11-0");
    browser.go(DOWN, "item-12-0");
    browser.press(ENTER);
    let choice = browser.wait_for("what can be chosen", |document| {
        document.contains("Every season</h3>")
    });
    for words in [
        "Next episode: 14 January 2099",
        "In the library: Season 1",
        "Already asked for: Season 2",
        "Season 4</h3>",
        "Portuguese</h3>",
        ">Request</h3>",
    ] {
        assert!(choice.contains(words), "{words}: {choice}");
    }
    assert!(!choice.contains("Season 1</h3>"), "{choice}");
    browser.shot("tv-choosing.png");
    browser.on("item-2-0");
    browser.go(RIGHT, "item-2-1");
    browser.go(RIGHT, "item-2-2");
    browser.press(ENTER);
    browser.on("item-2-2");
    browser.go(DOWN, "item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.press(ENTER);
    browser.shot("tv-chosen.png");
    browser.go(DOWN, "item-4-0");
    browser.go(RIGHT, "item-4-1");
    browser.press(ENTER);
    browser.wait_for("that it was asked for", |document| {
        document.contains("Requested")
    });
    let sent = posted.lock().expect("what was posted").pop();
    let sent: serde_json::Value = serde_json::from_str(&sent.expect("a request")).expect("JSON");
    assert_eq!(
        sent,
        serde_json::json!({"id": 1, "kind": "tv", "confirm": true, "seasons": [3], "subtitle": "pt"})
    );

    // On the requests: the seasons, the date and the subtitle, and the way
    // back out of it, asked first.
    browser.open(&page);
    browser.wait_for("the home once more", |document| {
        document.contains("Requests on their way")
    });
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    let requests = browser.wait_for("the requests", place("requests"));
    for words in [
        "Season 3 · Next episode: 14 January 2099 · with a subtitle in Portuguese",
        ">Cancel</span>",
        ">Watch what is ready</span>",
    ] {
        assert!(requests.contains(words), "{words}: {requests}");
    }
    browser.on("item-2-0");
    browser.shot("tv-cancel.png");
    browser.press(ENTER);
    browser.wait_for("the question", |document| {
        document.contains("What was already downloaded is not deleted.")
    });
    browser.on("item-2-0");
    browser.go(RIGHT, "item-2-1");
    browser.shot("tv-cancel-question.png");
    browser.press(ENTER);
    browser.wait_for("that it was cancelled", |document| {
        document.contains("Request cancelled.")
    });
    let asked = posted.lock().expect("what was asked").clone();
    assert_eq!(
        asked.last().map(String::as_str),
        Some("DELETE /api/v1/media/requests/asks/1")
    );
    browser.press(ENTER);
    browser.wait_for("the requests without it", |document| {
        document.contains(r#"data-place="requests""#) && !document.contains("Next episode")
    });
}

#[test]
fn what_the_server_did_not_do_is_not_shown_as_done() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Late);
    let mut browser = Browser::start(&chromium, "late");
    let page = format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}");
    browser.open(&page);

    // The home is left before the server says that it follows requests: the
    // bar on the screen keeps meaning what it says.
    browser.wait_for("the home", |document| {
        document.contains("Continue watching")
    });
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.on("item-3-0");
    get(port, "/release").expect("the requests are answered");
    std::thread::sleep(Duration::from_secs(1));
    browser.go(UP, "item-2-0");
    browser.go(UP, "item-0-3");
    browser.go(RIGHT, "item-0-4");
    browser.press(ENTER);
    browser.wait_for("this television", |document| {
        document.contains(r#"data-place="this-tv""#)
    });

    // Asking for a subtitle is refused, and nothing says it is searched for.
    browser.open(&page);
    browser.wait_for("the requests on the home", |document| {
        document.contains("Requests on their way")
    });
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.go(RIGHT, "item-1-2");
    browser.press(ENTER);
    browser.wait_for("the subtitles of the episode", |document| {
        document.contains("Ask for Portuguese")
    });
    browser.on("item-1-0");
    browser.go(DOWN, "item-4-0");
    browser.press(ENTER);
    eventually("the request for a subtitle", || {
        (!posted.lock().expect("what was posted").is_empty()).then_some(())
    });
    browser.wait_for("the language to ask for again", |document| {
        document.contains("Ask for Portuguese") && !document.contains("Searching for Portuguese")
    });

    // The requests cannot be read any more: what is shown says it is old.
    browser.open(&page);
    browser.wait_for("the requests on the home again", |document| {
        document.contains("Requests on their way")
    });
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.wait_for("the requests", |document| {
        document.contains("1 on the way, 1 with a problem")
    });
    get(port, "/break").expect("the requests break");
    let old = browser.wait_for("that it is old", |document| {
        document.contains("Showing the last data received.")
    });
    assert!(old.contains("1 on the way, 1 with a problem"), "{old}");
}

/// A Samsung television that can open an application on something.
const SAMSUNG: &str = r"
window.tizen = {
  ApplicationControlData: function (key, value) { this.key = key; this.value = value; },
  ApplicationControl: function (operation, uri, mime, category, data) { this.data = data; },
  application: {
    getAppInfo: function (id) {
      if (location.search.indexOf('absent') >= 0) { throw new Error('NotFoundError'); }
      return { name: 'Stream app' };
    },
    launch: function (id, opened) { opened(); },
    launchAppControl: function (control, id, opened) {
      var data = control.data[0];
      document.documentElement.setAttribute('data-launched', id + ' ' + data.key + ' ' + data.value[0]);
      opened();
    }
  }
};
";

/// An Android television's host application.
const ANDROID: &str = r"
window.paapeosAndroid = {
  exitApp: function () {},
  isInstalled: function () { return true; },
  launchApp: function () { return true; },
  openUrl: function (url) { document.documentElement.setAttribute('data-opened', url); return true; },
  openVideo: function (url) { document.documentElement.setAttribute('data-video', url); return true; }
};
";

/// Opens the house with games on a television the script stands for.
fn games_house(browser: &mut Browser, television: &str, url: &str) {
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({ "source": television }),
    );
    browser.open(url);
    browser.wait_for("the games on the home", |document| {
        document.contains("Continue watching") && document.contains(">Games</h2>")
    });
}

/// From the home to the games by the bar of places.
fn to_the_games(browser: &mut Browser) {
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    for column in 1..4 {
        browser.go(RIGHT, &format!("item-0-{column}"));
    }
    browser.press(ENTER);
    browser.wait_for("the place of the games", |document| {
        document.contains("Where to play") && document.contains("Your library")
    });
    browser.on("item-1-0");
}

/// What the line of hints says, once it says `words`.
fn hint(browser: &mut Browser, words: &str) {
    eventually(words, || {
        browser
            .evaluate("document.getElementById('hint').textContent")
            .contains(words)
            .then_some(())
    });
}

#[test]
fn games_and_their_computers_are_walked_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Games);
    let mut browser = Browser::start(&chromium, "games");
    let page = format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}&stream-app=org.example.stream"
    );
    games_house(&mut browser, SAMSUNG, &page);
    let home = browser.document();
    assert!(
        home.contains(r#"id="item-0-3">Games</div>"#)
            && home.contains("Living room computer")
            && home.contains("Glass Castle"),
        "{home}"
    );
    // The row of the home: the games that can be played, then the computers.
    for row in 2..6 {
        browser.go(DOWN, &format!("item-{row}-0"));
    }
    for column in 1..5 {
        browser.go(RIGHT, &format!("item-5-{column}"));
    }
    eventually("the covers on the home", || {
        (browser.evaluate(
            "String(document.querySelectorAll('.cover[id^=\"item-5-\"] .art.filled').length)",
        ) == "4")
            .then_some(())
    });
    browser.shot("tv-games-home.png");
    for row in (1..5).rev() {
        browser.go(UP, &format!("item-{row}-0"));
    }
    to_the_games(&mut browser);
    let games = browser.document();
    for words in [
        "<h1>Glass Castle</h1>",
        "Favourite",
        "It does not open on this television.",
        "Off, wakes from here",
        "Attic computer",
        "Free",
        "Favourites",
    ] {
        assert!(games.contains(words), "{words}: {games}");
    }
    // One favourite and four of the library, each with its cover.
    eventually("the covers", || (pictures(&mut browser) == 5).then_some(()));
    browser.homely();
    browser.shot("tv-games.png");

    // A game of the library says that it does not open here.
    browser.press(ENTER);
    hint(
        &mut browser,
        "Glass Castle does not open on this television.",
    );

    // A sleeping computer: each step, then the application on it.
    browser.go(DOWN, "item-2-0");
    browser.press(ENTER);
    browser.wait_for("the wake-up", |document| {
        document.contains("<h1>Waking Living room computer…</h1>")
    });
    browser.homely();
    browser.shot("tv-waking.png");
    let ready = browser.wait_for("the application opened", |document| {
        document.contains("Stream app was opened")
    });
    for words in [
        "<h1>Living room computer is ready</h1>",
        "Living room computer woke up",
        "Choose Living room computer and your game there.",
        r#"data-launched="org.example.stream PAYLOAD "#,
        "host-1",
    ] {
        assert!(ready.contains(words), "{words}: {ready}");
    }
    assert_eq!(
        posted.lock().expect("what was posted").as_slice(),
        [r#"{"arguments":{"computer":"tower"}}"#]
    );
    browser.homely();
    browser.shot("tv-ready.png");
    browser.on("item-0-0");
    browser.press(ENTER);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
    browser.on("item-2-0");

    // One this television may not wake says why.
    browser.go(RIGHT, "item-2-1");
    browser.press(ENTER);
    browser.wait_for("why it is not woken", |document| {
        document.contains("<h1>Attic computer is off</h1>")
            && document.contains("This television may not wake it.")
    });
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
    browser.on("item-2-1");

    // One that somebody else is waking is waited for, not opened.
    browser.go(RIGHT, "item-2-2");
    browser.go(RIGHT, "item-2-3");
    browser.press(ENTER);
    let waking = browser.wait_for("the wake-up of somebody else", |document| {
        document.contains("<h1>Waking Cellar computer…</h1>")
    });
    assert!(!waking.contains("was opened"), "{waking}");
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });

    // The application is not on the television.
    let absent = format!("{page}&absent");
    browser.open(&absent);
    browser.wait_for("the games on the home", |document| {
        document.contains("Continue watching") && document.contains(">Games</h2>")
    });
    to_the_games(&mut browser);
    browser.go(DOWN, "item-2-0");
    browser.go(RIGHT, "item-2-1");
    browser.go(RIGHT, "item-2-2");
    browser.press(ENTER);
    browser.wait_for("that it is not installed", |document| {
        document.contains("The streaming application is not installed on this television.")
    });
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
}

#[test]
fn a_game_is_chosen_and_not_a_computer_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Choice);
    let mut browser = Browser::start(&chromium, "choice");
    let page = format!(
        "http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}&stream-app=org.example.stream"
    );
    games_house(&mut browser, SAMSUNG, &page);
    to_the_games(&mut browser);
    let games = browser.document();
    let at = |words: &str| {
        games
            .find(words)
            .unwrap_or_else(|| panic!("{words}: {games}"))
    };
    assert!(at("On your gaming computers") < at("Where to play"));
    browser.go(DOWN, "item-2-0");
    browser.homely();
    browser.shot("tv-choice-games.png");
    assert!(posted.lock().expect("what was posted").is_empty());

    // The one that sleeps is chosen, since the other is in use, and it is
    // woken only by Play.
    browser.press(ENTER);
    let choice = browser.wait_for("where it is played", |document| {
        document.contains("Attic computer is off: it will be woken")
    });
    for words in ["<h1>Rally</h1>", "Change computer", "In use"] {
        assert!(choice.contains(words), "{words}: {choice}");
    }
    browser.homely();
    browser.shot("tv-choice.png");
    assert!(posted.lock().expect("what was posted").is_empty());

    // One in use is not taken: the server's sentence says so.
    browser.go(DOWN, "item-2-0");
    browser.press(ENTER);
    let refused = browser.wait_for("why not", |document| {
        document.contains("<h1>Living room computer is in use by another user</h1>")
    });
    assert!(!refused.contains("data-launched"), "{refused}");
    browser.press(RETURN);
    browser.wait_for("the choice again", |document| {
        document.contains("Change computer")
    });
    browser.on("item-2-0");
    browser.go(UP, "item-1-0");
    browser.press(ENTER);
    browser.wait_for("the wake-up", |document| {
        document.contains("<h1>Waking Attic computer…</h1>")
    });
    let ready = browser.wait_for("the application opened", |document| {
        document.contains("Stream app was opened")
    });
    for words in [
        "<h1>Attic computer is ready</h1>",
        "Attic computer woke up",
        "host-2",
    ] {
        assert!(ready.contains(words), "{words}: {ready}");
    }
    assert_eq!(
        posted.lock().expect("what was posted").as_slice(),
        [
            r#"{"arguments":{"computer":"tower","game":"rally"}}"#,
            r#"{"arguments":{"computer":"attic","game":"rally"}}"#,
        ]
    );

    // Back at the game, it goes on there or is given back.
    browser.press(RETURN);
    browser.wait_for("where it was left", |document| {
        document.contains("On Attic computer, where you left it")
            && document.contains("Give Attic computer back")
    });
    browser.go(RIGHT, "item-1-1");
    browser.shot("tv-choice-back.png");
    browser.press(ENTER);
    hint(&mut browser, "Attic computer is free.");
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
    let last = posted.lock().expect("what was posted").last().cloned();
    assert_eq!(
        last.as_deref(),
        Some(r#"{"arguments":{"computer":"attic"}}"#)
    );

    // A game of one computer that is free asks nothing, and nothing woke.
    browser.go(RIGHT, "item-2-1");
    browser.press(ENTER);
    browser.wait_for("the application opened", |document| {
        document.contains("<h1>Attic computer is ready</h1>")
            && document.contains("Stream app was opened")
            && !document.contains("woke up")
    });
    let last = posted.lock().expect("what was posted").last().cloned();
    assert_eq!(
        last.as_deref(),
        Some(r#"{"arguments":{"computer":"attic","game":"chess"}}"#)
    );
}

/// Waits for the question of a game sent here, over the screen it came to.
fn asked(browser: &mut Browser, question: &str) -> String {
    let document = browser.wait_for("the question", |document| {
        document.contains(&format!("<h2>{question}</h2>"))
    });
    // A key pressed for what was there before plays nothing.
    browser.on("item-0-0");
    document
}

#[test]
fn a_game_sent_from_a_telephone_is_asked_about_and_opens_only_on_a_yes() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Sent);
    let mut browser = Browser::start(&chromium, "sent");
    let house = format!("http://127.0.0.1:{port}");
    let page = format!("{house}/index.html?server={house}&stream-app=org.example.stream");
    games_house(&mut browser, SAMSUNG, &page);
    // What was played last stands beside what is being watched.
    let home = browser.document();
    let at = |words: &str| {
        home.find(&format!(">{words}</h2>"))
            .unwrap_or_else(|| panic!("{words}: {home}"))
    };
    assert!(at("Continue watching") < at("Continue playing"));
    assert!(at("Continue playing") < at("Series"), "{home}");

    // Nobody signed in here: nothing sent to a television is asked for.
    get(port, "/send/steam").expect("a game");
    std::thread::sleep(Duration::from_secs(7));
    assert!(!browser.document().contains("sends"));
    get(port, "/late").expect("its end");
    browser.evaluate(&format!(
        "localStorage.setItem('paapeos-tv-credential:{house}', 'secret')"
    ));
    browser.open(&page);
    browser.wait_for("the games on the home", |document| {
        document.contains(">Continue playing</h2>") && document.contains(">Games</h2>")
    });
    assert_eq!(get(port, "/early").as_deref(), Some("false"));
    to_the_games(&mut browser);
    let games = browser.document();
    assert!(games.contains("<h1>Echo Dungeon</h1>"), "{games}");
    browser.homely();
    browser.shot("tv-games-played.png");
    browser.go(DOWN, "item-2-0");
    browser.go(DOWN, "item-3-0");
    let answers = || {
        let posted = posted.lock().expect("what was posted");
        let of = |body: &&String| body.contains("answer");
        posted.iter().filter(of).cloned().collect::<Vec<_>>()
    };

    // Not now: the screen is as it was.
    get(port, "/send/steam").expect("a game");
    let question = "Ana sends Steam (Living room computer).";
    let document = asked(&mut browser, question);
    assert!(document.contains("Play it here?"), "{document}");
    assert!(
        document.contains(r#"<div id="under"><div"#) && document.contains("Where to play"),
        "the screen is under it: {document}"
    );
    browser.homely();
    browser.shot("tv-sent.png");
    browser.press(ENTER);
    browser.wait_for("the games again", |document| {
        !document.contains("Ana sends") && document.contains("Where to play")
    });
    browser.on("item-3-0");
    eventually("the answer", || {
        (answers() == [r#"{"answer":"not_now"}"#]).then_some(())
    });

    // One whose time is over goes by itself.
    get(port, "/send/steam").expect("a game");
    asked(&mut browser, question);
    get(port, "/late").expect("its end");
    browser.wait_for("the games again", |document| {
        !document.contains("Ana sends")
    });
    browser.on("item-3-0");
    assert_eq!(answers().len(), 1, "nobody here chose anything");

    // A newer one takes its place; a yes opens the player on that computer.
    get(port, "/send/castle").expect("a game");
    asked(&mut browser, "Ana sends Glass Castle.");
    get(port, "/send/steam").expect("another game");
    asked(&mut browser, question);
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    let ready = browser.wait_for("the application opened", |document| {
        document.contains("Stream app was opened")
    });
    assert!(
        ready.contains("<h1>Living room computer is ready</h1>") && ready.contains("host-1"),
        "{ready}"
    );
    eventually("what became of it", || {
        let answers = answers();
        answers
            .ends_with(&[
                r#"{"answer":"play"}"#.into(),
                r#"{"answer":"opened"}"#.into(),
            ])
            .then_some(())
    });

    // While something is being opened nobody is asked; back, they are. A
    // game of the library does not open here, and its sender is told.
    get(port, "/send/castle").expect("a game");
    std::thread::sleep(Duration::from_secs(7));
    assert!(!browser.document().contains("Ana sends"));
    browser.press(RETURN);
    asked(&mut browser, "Ana sends Glass Castle.");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    hint(
        &mut browser,
        "Glass Castle does not open on this television.",
    );
    browser.on("item-3-0");
    eventually("what became of it", || {
        let answers = answers();
        answers
            .ends_with(&[
                r#"{"answer":"play"}"#.into(),
                r#"{"answer":"not_opened"}"#.into(),
            ])
            .then_some(())
    });
}

/// A game sent while a film is on waits until the film is left.
#[test]
fn a_film_is_not_interrupted_by_a_game_sent_here() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Sent);
    let mut browser = Browser::start(&chromium, "sent-film");
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );
    let house = format!("http://127.0.0.1:{port}");
    let page = format!("{house}/index.html?server={house}");
    let shelves = |document: &str| document.contains("See all");
    browser.open(&page);
    browser.wait_for("the shelves", shelves);
    browser.evaluate(&format!(
        "localStorage.setItem('paapeos-tv-credential:{house}', 'secret')"
    ));
    browser.open(&page);
    browser.wait_for("the shelves, signed in", shelves);
    browser.on("item-1-0");
    browser.press(ENTER);
    browser.wait_for("the film handed over", |document| {
        document.contains("Films app opened")
    });
    get(port, "/send/steam").expect("a game");
    std::thread::sleep(Duration::from_secs(7));
    let film = browser.document();
    assert!(
        !film.contains("Ana sends") && film.contains(r#"data-place="film""#),
        "{film}"
    );
    browser.press(RETURN);
    asked(&mut browser, "Ana sends Steam (Living room computer).");
}

/// Goes along a row to a thing of it.
fn along(browser: &mut Browser, row: usize, columns: std::ops::RangeInclusive<usize>) {
    for column in columns {
        browser.go(RIGHT, &format!("item-{row}-{column}"));
    }
}

/// Back at the games from the screen of a console, on its tile.
fn back_at(browser: &mut Browser, tile: &str) {
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
    browser.on(tile);
}

#[test]
fn a_console_is_chosen_with_the_remote_alone() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Consoles);
    let slot = || {
        let view = get(port, "/api/v1/games/consoles").expect("the converter");
        let view: serde_json::Value = serde_json::from_str(&view).expect("JSON");
        view["converters"][0]["slot"].clone()
    };
    let mut browser = Browser::start(&chromium, "consoles");
    let page = format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}");
    games_house(&mut browser, SAMSUNG, &page);
    to_the_games(&mut browser);
    let games = browser.document();
    // After the computers, in the same row, and no table under it.
    for words in ["Chosen now, on HDMI 1", "Mega Drive", "On HDMI 2"] {
        assert!(games.contains(words), "{words}: {games}");
    }
    assert!(!games.contains("then choose"), "{games}");
    browser.go(DOWN, "item-2-0");
    along(&mut browser, 2, 1..=5);
    browser.homely();
    browser.shot("tv-consoles.png");

    // Two presses are one change, and nothing is said before the answer.
    assert_eq!(slot(), "A");
    browser.press(ENTER);
    browser.press(ENTER);
    let wait = browser.wait_for("the wait", |document| {
        document.contains("<h1>Choosing Mega Drive…</h1>")
    });
    assert!(!wait.contains("is ready"), "{wait}");
    browser.shot("tv-console-choosing.png");
    let ready = browser.wait_for("the input to choose", |document| {
        document.contains("<h1>Mega Drive is ready</h1>")
    });
    assert!(
        ready.contains("Choose HDMI 2 with the television's remote."),
        "{ready}"
    );
    browser.homely();
    browser.shot("tv-console-ready.png");
    assert_eq!(slot(), "B", "its profile is loaded");
    assert_eq!(
        posted.lock().expect("what was posted").as_slice(),
        [r#"{"arguments":{"console":"console-2","converter":"converter"}}"#]
    );
    back_at(&mut browser, "item-2-5");
    browser.wait_for("which one is chosen now", |document| {
        document.contains("Chosen now, on HDMI 2") && document.contains("On HDMI 1")
    });

    // The converter goes away after its tile was drawn: nothing is chosen.
    get(port, "/silence").expect("silence");
    browser.press(ENTER);
    let silent = browser.wait_for("that it does not answer", |document| {
        document.contains("<h1>Mega Drive was not chosen</h1>")
    });
    assert!(silent.contains("Its converter is not answering."));
    browser.homely();
    back_at(&mut browser, "item-2-5");
    let away = browser.wait_for("that on its tile", |document| {
        document.contains("Its converter is not answering")
    });
    assert!(!away.contains("This video converter"), "{away}");
    browser.shot("tv-console-silent.png");

    // The tile is old, and the converter answers again: it is chosen.
    get(port, "/speak").expect("speech");
    browser.press(ENTER);
    browser.wait_for("the input to choose", |document| {
        document.contains("<h1>Mega Drive is ready</h1>")
    });
    back_at(&mut browser, "item-2-5");
}

#[test]
fn a_television_that_may_not_choose_a_console_says_who_does() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::Consoles);
    get(port, "/viewer").expect("a viewer");
    let mut browser = Browser::start(&chromium, "consoles-viewer");
    let page = format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}");
    games_house(&mut browser, SAMSUNG, &page);
    to_the_games(&mut browser);
    let games = browser.document();
    assert!(games.contains("Ask the administrator"), "{games}");
    browser.go(DOWN, "item-2-0");
    along(&mut browser, 2, 1..=5);
    browser.shot("tv-console-viewer.png");
    browser.press(ENTER);
    browser.wait_for("who chooses it", |document| {
        document.contains("<h1>Mega Drive was not chosen</h1>")
            && document.contains("The administrator chooses the console.")
    });
    browser.homely();
    assert!(posted.lock().expect("what was posted").is_empty());
    back_at(&mut browser, "item-2-5");
}

#[test]
fn the_library_goes_on_as_it_is_walked_and_a_game_is_found_by_its_name() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Consoles);
    let mut browser = Browser::start(&chromium, "library");
    let page = format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}");
    games_house(&mut browser, SAMSUNG, &page);
    to_the_games(&mut browser);
    for row in 2..=4 {
        browser.go(DOWN, &format!("item-{row}-0"));
    }
    let length = |browser: &mut Browser| {
        browser.evaluate("String(document.querySelectorAll('.game[id^=\"item-4-\"]').length)")
    };
    assert_eq!(length(&mut browser), "60");
    // A library that does not answer is not one that ended: it is said, and
    // the next key asks again.
    get(port, "/stumble").expect("a library that fails once");
    along(&mut browser, 4, 1..=48);
    browser.wait_for("that the library failed", |document| {
        document.contains("Library: It is not answering now.")
    });
    assert_eq!(length(&mut browser), "60");
    along(&mut browser, 4, 49..=49);
    eventually("the second page", || {
        (length(&mut browser) == "120").then_some(())
    });
    // The focus is where it was, and goes on past the sixtieth.
    browser.on("item-4-49");
    along(&mut browser, 4, 50..=60);
    let sixty_first = browser
        .evaluate("document.querySelector('#item-4-60 .name').textContent + ' ' + document.querySelectorAll('.focus').length");
    assert_eq!(sixty_first, "Game 61 1");
    browser.shot("tv-library-61.png");

    // What was walked is there again after another place.
    browser.go(UP, "item-3-0");
    browser.go(DOWN, "item-4-60");
    along(&mut browser, 4, 61..=108);
    eventually("the third page", || {
        (length(&mut browser) == "181").then_some(())
    });
    along(&mut browser, 4, 109..=180);
    let last = browser.evaluate("document.querySelector('#item-4-180 .name').textContent");
    assert_eq!(last, "Find another game by its name");
    browser.homely();
    browser.shot("tv-library-end.png");
    browser.press(ENTER);
    browser.wait_for("the letters", |document| {
        document.contains(r#"id="request-query""#)
    });
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
    browser.on("item-4-180");
    std::thread::sleep(Duration::from_secs(1));
    browser.on("item-4-180");
    assert_eq!(length(&mut browser), "181");

    // One past the end of the row is found by its name.
    browser.press(ENTER);
    browser.wait_for("the letters", |document| {
        document.contains(r#"id="request-query""#)
    });
    browser.evaluate(
        "(() => { const field = document.getElementById('request-query'); field.focus(); field.value = 'Game 19'; return ''; })()",
    );
    browser.press(ENTER);
    let found = browser.wait_for("the games found", |document| document.contains("Game 199"));
    assert!(!found.contains("Nothing with that name"), "{found}");
    browser.shot("tv-library-found.png");
}

#[test]
fn an_android_television_opens_a_game_in_another_application() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::Games);
    let mut browser = Browser::start(&chromium, "android-games");
    let page = format!("http://127.0.0.1:{port}/index.html?server=http://127.0.0.1:{port}");
    games_house(&mut browser, ANDROID, &page);
    to_the_games(&mut browser);
    browser.press(ENTER);
    hint(&mut browser, "Opening another application.");
    browser.homely();
    // No streaming application was set in this package.
    browser.go(DOWN, "item-2-0");
    browser.go(RIGHT, "item-2-1");
    browser.go(RIGHT, "item-2-2");
    browser.press(ENTER);
    browser.wait_for("that none is set", |document| {
        document.contains("No streaming application is set for this television.")
    });
    browser.press(RETURN);
    browser.wait_for("the games again", |document| {
        document.contains("Where to play")
    });
}

/// A stand-in for what a television adds to a browser: enough to say whether
/// an application is installed and to be asked to open it.
const TELEVISION: &str = r"
window.tizen = { application: {
  getAppInfo: function (id) {
    if (location.search.indexOf('absent') >= 0) { throw new Error('NotFoundError'); }
    return { name: 'Films app' };
  },
  launch: function (id, opened) {
    document.documentElement.setAttribute('data-launched', id);
    opened();
  }
} };
";

/// From the home screen to the details of the first film of the library.
fn to_the_first_film(browser: &mut Browser, url: &str) {
    browser.open(url);
    browser.wait_for("the home from the catalogue", |document| {
        document.contains("See all")
    });
    browser.on("item-1-0");
    browser.go(UP, "item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.wait_for("the first library page", |document| {
        document.contains("First film") && document.contains("Next page")
    });
    browser.press(ENTER);
    browser.wait_for("details before playback", |document| {
        document.contains("Play</h3>")
    });
}

/// Choosing a film on a television: the server is asked, the application is
/// opened, and what happened is said when the page comes back.
fn handing_over(browser: &mut Browser, page: &str, server: &str, posted: &Posted) {
    let back_in_front = "document.dispatchEvent(new Event('visibilitychange'))";
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );

    to_the_first_film(browser, &format!("{page}?server={server}"));
    browser.press(ENTER);
    let opened = browser.wait_for("the application opened", |document| {
        document.contains("Films app opened")
    });
    assert!(
        opened.contains("<h1>Opening Films app on this television…</h1>")
            && opened.contains(r#"data-launched="org.example.films""#),
        "{opened}"
    );
    assert_eq!(
        posted.lock().expect("what was posted").as_slice(),
        [r#"{"item":"film-a","own":true,"platform":"tizen","resume":true}"#]
    );
    browser.evaluate(back_in_front);
    browser.wait_for("what happened", |document| {
        document.contains("<h1>It is playing in Films app.</h1>")
    });
    // Nothing plays inside paapeOS in this house: only Return is offered.
    browser.on("item-0-0");
    let ways = "[...document.querySelectorAll('.item')].map(e => e.textContent).join('|')";
    assert_eq!(
        browser.evaluate(ways),
        "Back to the title|It is not this television"
    );
    let player = "document.querySelector('#handover .note').textContent";
    assert_eq!(
        browser.evaluate(player),
        "On the television: Living room",
        "so that another room's is noticed"
    );
    let key = format!("localStorage.getItem('paapeos-tv-player:{server}|source-a')");
    assert_eq!(browser.evaluate(&key), "p1");

    // Back again after the film: the server no longer keeps the request, and
    // the page the film was chosen from comes back without a word of it.
    browser.evaluate("sessionStorage.setItem('paapeos-tv-watch', 'w_gone')");
    browser.evaluate(back_in_front);
    browser.wait_for("the details again", |document| {
        document.contains("Play</h3>") && !document.contains(r#"class="handover""#)
    });
    browser.press(RETURN);
    browser.wait_for("the film list", |document| document.contains("Next page"));
    browser.press(RIGHT);
    browser.press(ENTER);
    browser.wait_for("the second page", |document| {
        document.contains("Second film") && !document.contains("Next page")
    });
    browser.press(ENTER);
    browser.wait_for("its details", |document| document.contains("Play</h3>"));
    browser.press(ENTER);
    browser.wait_for("the application opened", |document| {
        document.contains("Films app opened")
    });
    browser.evaluate(back_in_front);
    browser.wait_for("the players to choose from", |document| {
        document.contains("<h1>Which TV are you at?</h1>") && document.contains("Bedroom")
    });
    browser.press(RIGHT);
    browser.press(ENTER);
    browser.wait_for("the film handed to the chosen player", |document| {
        document.contains("Films app opened")
    });
    // Chosen, and not remembered: nothing played there yet.
    assert_eq!(browser.evaluate(&key), "p1");
    let last = posted
        .lock()
        .expect("what was posted")
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(last.contains(r#""player":"p2""#), "{last}");
    // The application only opened: whoever was remembered is asked for again.
    browser.evaluate(back_in_front);
    browser.wait_for("the title to be chosen there", |document| {
        document.contains("<h1>The film did not start</h1>")
    });
    let left = browser.evaluate(&format!("String({key})"));
    assert_eq!(left, "null");

    // A player that refuses at once is said, and nothing is opened.
    let remembers = format!("localStorage.setItem('paapeos-tv-player:{server}|source-a', 'p9')");
    browser.evaluate(&remembers);
    to_the_first_film(browser, &format!("{page}?server={server}"));
    browser.press(ENTER);
    let refused = browser.wait_for("the refusal", |document| {
        document.contains("<h1>Films app refused the title.</h1>")
            && document.contains("Back to the title")
    });
    assert!(!refused.contains("data-launched"), "{refused}");
    let left = browser.evaluate(&format!("String({key})"));
    assert_eq!(left, "null");

    browser.press(ENTER);
    browser.wait_for("the details after the refusal", |document| {
        document.contains("Play</h3>")
    });

    // Not installed here: what to do, without asking the server to watch.
    let asked = posted.lock().expect("what was posted").len();
    to_the_first_film(browser, &format!("{page}?server={server}&absent=1"));
    browser.press(ENTER);
    let absent = browser.wait_for("what to install", |document| {
        document.contains(
            "Media source is not installed on this television. Install it from the \
             television's store to watch.",
        )
    });
    assert!(!absent.contains("playing here"), "{absent}");
    assert_eq!(posted.lock().expect("what was posted").len(), asked);
}

/// A server that says paapeOS cannot play a source's titles: whatever keeps
/// the application from taking the film, "Watch in paapeOS" is not offered.
#[test]
fn a_source_that_plays_only_in_its_application_is_not_offered_inside_paapeos() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(&dist), Media::FlatElsewhere);
    let page = format!("http://127.0.0.1:{port}/index.html");
    let server = format!("http://127.0.0.1:{port}");
    let mut browser = Browser::start(&chromium, "elsewhere");

    // A browser has no application.
    to_the_first_film(&mut browser, &format!("{page}?server={server}"));
    browser.press(ENTER);
    // The house is at no secure address either, but that is not why.
    let told = browser.wait_for("where the film plays", |document| {
        document.contains(
            "This plays only in Media source, which this television does not have. \
             Watch it on a phone or a computer.",
        )
    });
    assert!(!told.contains(INSECURE), "{told}");
    assert!(told.contains("Play</h3>"), "on its details: {told}");

    // A television: the application takes it, and paapeOS never offers to.
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );
    to_the_first_film(&mut browser, &format!("{page}?server={server}"));
    browser.press(ENTER);
    let opened = browser.wait_for("the application opened", |document| {
        document.contains("Films app opened")
    });
    assert!(!opened.contains("Watch in paapeOS"), "{opened}");
    browser.evaluate("document.dispatchEvent(new Event('visibilitychange'))");
    let playing = browser.wait_for("what happened", |document| {
        document.contains("<h1>It is playing in Films app.</h1>")
    });
    assert!(!playing.contains("Watch in paapeOS"), "{playing}");

    // Not installed there: said, and nothing is asked or played.
    let asked = posted.lock().expect("what was posted").len();
    to_the_first_film(&mut browser, &format!("{page}?server={server}&absent=1"));
    browser.press(ENTER);
    let absent = browser.wait_for("why not, and where", |document| {
        document.contains(
            "Media source is not installed on this television. \
             Install it from the television's store to watch.",
        )
    });
    assert!(absent.contains("Play</h3>"), "on its details: {absent}");
    assert_eq!(posted.lock().expect("what was posted").len(), asked);
}

/// Another room's television is corrected from the film's own screen, "None
/// of these" remembers nothing, and the application is opened again without
/// asking the server to watch.
#[test]
fn a_wrong_player_is_corrected_and_none_of_them_is_an_answer() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, posted) = serve(PathBuf::from(dist), Media::FilmHouse);
    let server = format!("http://127.0.0.1:{port}");
    let mut browser = Browser::start(&chromium, "wrong-player");
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": TELEVISION}),
    );
    browser.open(&format!("{server}/index.html?server={server}"));
    let back_in_front = "document.dispatchEvent(new Event('visibilitychange'))";
    let opened = |document: &str| document.contains("Films app opened");
    let kept = format!("String(localStorage.getItem('paapeos-tv-player:{server}|films'))");

    browser.wait_for("the shelves", |document| document.contains("See all"));
    browser.on("item-1-0");
    browser.press(ENTER);
    browser.wait_for("the application opened", opened);
    browser.evaluate(back_in_front);
    browser.wait_for("where it plays", |document| {
        document.contains("On the television: Living room")
    });
    browser.shot("tv-playing-elsewhere.png");
    assert_eq!(browser.evaluate(&kept), "p1");

    // It is another room's: forgotten, and asked again without naming it.
    browser.on("item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.wait_for("the application opened again", opened);
    assert_eq!(browser.evaluate(&kept), "null");
    let watch = r#"{"item":"km94","own":true,"platform":"tizen","resume":true}"#;
    assert_eq!(*posted.lock().expect("what was posted"), [watch, watch]);

    // The server asks which one it is, and it is none of them.
    browser.evaluate("sessionStorage.setItem('paapeos-tv-watch', 'w_two')");
    browser.evaluate(back_in_front);
    browser.wait_for("the players to choose from", |document| {
        document.contains("<h1>Which TV are you at?</h1>")
            && document.contains("Films app shows 2 TVs.")
    });
    browser.on("item-0-0");
    browser.homely();
    browser.shot("tv-which.png");
    browser.go(DOWN, "item-1-0");
    browser.press(ENTER);
    let unstarted = |document: &str| {
        document.contains("<h1>The film did not start</h1>")
            && document.contains("Open Films app and choose the film there:")
            && document.contains("Stopped at 1:06:00")
    };
    browser.wait_for("that the film did not start", unstarted);
    browser.on("item-0-0");
    browser.homely();
    browser.shot("tv-not-started.png");
    let ways = "[...document.querySelectorAll('.item')].map(e => e.textContent).join('|')";
    assert_eq!(browser.evaluate(ways), "Open Films app|Back to the title");
    assert_eq!(browser.evaluate(&kept), "null");

    // The application comes to the front again, and nothing else happens.
    browser.evaluate("document.documentElement.removeAttribute('data-launched')");
    browser.press(ENTER);
    browser.wait_for("the application in front again", |document| {
        document.contains(r#"data-launched="org.example.films""#)
    });
    browser.evaluate(back_in_front);
    std::thread::sleep(Duration::from_millis(500));
    let still = browser.document();
    assert!(unstarted(&still), "the answer stands: {still}");
    assert_eq!(posted.lock().expect("what was posted").len(), 2);

    // One player alone is a question too.
    browser.evaluate("sessionStorage.setItem('paapeos-tv-watch', 'w_alone')");
    browser.press(RIGHT);
    browser.press(ENTER);
    browser.wait_for("the home again", |document| document.contains("See all"));
    browser.on("item-1-0");
    browser.press(ENTER);
    browser.wait_for("the application opened a third time", opened);
    browser.evaluate("sessionStorage.setItem('paapeos-tv-watch', 'w_alone')");
    browser.evaluate(back_in_front);
    browser.wait_for("whether it is this one", |document| {
        document.contains("<h1>Is Attic this TV?</h1>")
    });
    assert_eq!(browser.evaluate(ways), "Yes|No");
    browser.on("item-0-0");
    browser.go(RIGHT, "item-0-1");
    browser.press(ENTER);
    browser.wait_for("that the film did not start", unstarted);
    assert_eq!(browser.evaluate(&kept), "null");
}

/// The player of a television, which writes down where it is told to go; and
/// a house at a secure address, which is the test's own server.
const PLAYER: &str = r"
(function () {
  let state = 'NONE', at = 0;
  const done = (ok) => { setTimeout(ok, 0); };
  const player = {
    open: () => { state = 'IDLE'; }, setListener: () => {}, setStreamingProperty: () => {},
    setDisplayRect: () => {}, setDisplayMethod: () => {},
    prepareAsync: (ok) => { state = 'READY'; done(ok); },
    play: () => { state = 'PLAYING'; at = 40; }, pause: () => { state = 'PAUSED'; },
    stop: () => { state = 'IDLE'; }, close: () => { state = 'NONE'; },
    getState: () => state, getCurrentTime: () => at, getDuration: () => 6840000,
    getTotalTrackInfo: () => [], getCurrentStreamInfo: () => [],
    jumpForward: (by, ok, fail) => {
      window.jumps = (window.jumps || []).concat(by);
      if (location.search.indexOf('stubborn') >= 0) { done(() => fail(new Error('refused'))); return; }
      at += by; done(ok);
    }
  };
  window.webapis = { avplay: player };
  const ask = window.fetch.bind(window);
  window.fetch = async (request) => {
    const url = request.url.replace('https://paapeos.example.org', location.origin);
    const body = request.method === 'GET' ? undefined : await request.text();
    return ask(url, { method: request.method, headers: request.headers, body: body });
  };
})();
";

/// A film that was begun goes on at its point when it plays inside paapeOS,
/// and starts at its beginning when that is what was chosen.
#[test]
fn a_film_begun_goes_on_at_its_point_inside_paapeos() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::FilmHouse);
    let mut browser = Browser::start(&chromium, "inside");
    browser.call("Page.enable", serde_json::json!({}));
    browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({"source": PLAYER}),
    );
    let page = format!("http://127.0.0.1:{port}/index.html?server=https://paapeos.example.org");
    let jumps = "JSON.stringify(window.jumps || [])";
    let at = "document.getElementById('film-at').textContent";
    let shelves = |document: &str| document.contains("See all");
    let plays = |browser: &mut Browser, point: &str| {
        eventually("the film at its point", || {
            let playing = "document.documentElement.classList.contains('playing') && ";
            (browser.evaluate(&format!("String({playing} {at})")) == point).then_some(())
        });
    };

    browser.open(&page);
    browser.wait_for("the shelves", shelves);
    browser.on("item-1-0");
    browser.press(ENTER);
    plays(&mut browser, "1:06:00");
    assert_eq!(browser.evaluate(jumps), "[3960000]");

    // A player that refuses plays it from the start, and nothing is said.
    browser.open(&format!("{page}&stubborn=1"));
    browser.wait_for("the shelves", shelves);
    browser.on("item-1-0");
    browser.press(ENTER);
    plays(&mut browser, "0:00");
    eventually("the refusal", || {
        (browser.evaluate(jumps) == "[3960000]").then_some(())
    });
    plays(&mut browser, "0:00");
    assert!(!browser.document().contains("could not do that"));

    browser.open(&page);
    browser.wait_for("the shelves", shelves);
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    browser.wait_for("the film's page", |document| {
        document.contains("From the beginning")
    });
    browser.on("item-1-0");
    browser.go(RIGHT, "item-1-1");
    browser.press(ENTER);
    plays(&mut browser, "0:00");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(browser.evaluate(jumps), "[]");
}

/// The games that answer after somebody signed out are not offered to a
/// television that is nobody's.
#[test]
fn games_that_answer_after_the_sign_out_are_not_offered() {
    let Some((dist, chromium)) = tools() else {
        return;
    };
    let (port, _) = serve(PathBuf::from(dist), Media::LateGames);
    let server = format!("http://127.0.0.1:{port}");
    let page = format!("{server}/index.html?server={server}");
    let mut browser = Browser::start(&chromium, "late-games");
    browser.open(&page);
    browser.wait_for("the shelves", |document| document.contains("See all"));
    browser.evaluate(&format!(
        "localStorage.setItem('paapeos-tv-credential:{server}', 'a-credential')"
    ));
    browser.open(&page);
    browser.wait_for("the shelves", |document| document.contains("See all"));
    browser.on("item-1-0");
    to_the_gear(&mut browser);
    browser.press(ENTER);
    browser.wait_for("this television", |document| {
        document.contains(r#"data-place="this-tv""#) && document.contains("<h2>Ana</h2>")
    });
    browser.on("item-3-0");
    browser.press(ENTER);
    browser.wait_for("the question", |document| {
        document.contains("<h2>Sign out of this television?</h2>")
    });
    browser.on("item-3-0");
    browser.go(RIGHT, "item-3-1");
    browser.press(ENTER);
    browser.wait_for("the sign-in place", |document| document.contains(CODE));
    let answered = "String(performance.getEntriesByType('resource')\
        .filter(e => e.name.endsWith('/api/v1/games/ui') && e.responseEnd > 0).length)";
    assert_eq!(browser.evaluate(answered), "0", "the games still wait");
    get(port, "/release").expect("the games answer");
    eventually("the answer of the games", || {
        (browser.evaluate(answered) == "1").then_some(())
    });
    std::thread::sleep(Duration::from_millis(300));
    // The bar is drawn again with another place.
    to_the_gear(&mut browser);
    browser.press(ENTER);
    browser.wait_for("this television, nobody's", |document| {
        document.contains("Nobody is signed in on this television")
    });
    let bar = bar(&mut browser);
    assert!(!bar.contains("Games"), "{bar}");
}

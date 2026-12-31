//! Films and series in the browser, end to end (ADR 64): the real `paaped`
//! binary over two media servers written for the test, read as the owner,
//! as a member given one of them, through the pages, the places a front end
//! opens and the shell's home; and a title sent from its page to the
//! television, saying only what was seen there.

mod support;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reqwest::Method;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use support::house::{act, browser, browser_of, call, get_as, hidden, page, version};
use support::{toml_string, Lab, LabOptions, TempDir, OPERATOR_TOKEN};

/// The media server of the whole house, and the one that is only bo's.
const CINEMA: &str = "cinema";
const ATTIC: &str = "attic";
const TOKEN: &str = "a-token-of-the-media-server";
/// The television of the living room, as the media server lists it.
const TELEVISION: &str = "tv0living0room";

/// What the media servers were asked, the commands a player was sent, whether
/// the television shows a session of the film and whether it refuses one.
#[derive(Default)]
struct Stand {
    asked: Mutex<Vec<String>>,
    commands: Mutex<Vec<(String, String)>>,
    playing: Mutex<bool>,
    refuses: Mutex<bool>,
}

fn film() -> Value {
    json!({ "ratingKey": "5", "type": "movie", "title": "Kilometre 94", "year": 2021,
            "duration": 5_400_000, "viewOffset": 4_320_000, "librarySectionID": 1,
            "summary": "A road that ends early.",
            "thumb": "/library/metadata/5/thumb/1", "art": "/library/metadata/5/art/1" })
}

fn episode(number: u64) -> Value {
    let mut episode = json!({
        "ratingKey": format!("81{number}"), "type": "episode", "title": format!("Part {number}"),
        "grandparentTitle": "A Series", "grandparentRatingKey": "800", "parentRatingKey": "802",
        "parentIndex": 2, "index": number, "duration": 2_880_000, "librarySectionID": 2,
        "thumb": format!("/library/metadata/81{number}/thumb/1"),
    });
    if number == 2 {
        episode["viewOffset"] = 1_512_000.into();
    }
    episode
}

fn season() -> Value {
    json!({ "ratingKey": "802", "type": "season", "title": "Season 2", "index": 2,
            "parentRatingKey": "800", "parentTitle": "A Series", "leafCount": 3,
            "viewedLeafCount": 1, "thumb": "/library/metadata/802/thumb/1" })
}

fn series() -> Value {
    json!({ "ratingKey": "800", "type": "show", "title": "A Series", "year": 2024,
            "childCount": 1, "leafCount": 3, "viewedLeafCount": 1, "librarySectionID": 2,
            "thumb": "/library/metadata/800/thumb/1", "OnDeck": { "Metadata": episode(2) } })
}

/// Two Plex servers with the same titles, each under a path of its own; what
/// each was asked is kept.
async fn products(State(stand): State<Arc<Stand>>, uri: Uri, headers: HeaderMap) -> Response {
    stand.asked.lock().unwrap().push(uri.path().to_owned());
    let path = uri.path().trim_start_matches('/');
    let (_, rest) = path.split_once('/').unwrap_or((path, ""));
    // Its health is asked at its own address, without the token.
    if rest.is_empty() {
        return StatusCode::OK.into_response();
    }
    if headers
        .get("x-plex-token")
        .is_none_or(|token| token != TOKEN)
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let entries = match rest {
        "photo/:/transcode" => {
            return ([(header::CONTENT_TYPE, "image/jpeg")], "a picture").into_response()
        }
        "library/sections" => {
            let libraries = json!({ "MediaContainer": { "Directory": [
                { "key": "2", "title": "Series at home", "type": "show" },
                { "key": "1", "title": "Films", "type": "movie" },
            ]}});
            return axum::Json(libraries).into_response();
        }
        "library/onDeck" => json!([episode(2), film()]),
        "library/recentlyAdded" => json!([film()]),
        "library/sections/1/all" => {
            let films = json!({ "MediaContainer": { "totalSize": 412, "Metadata": [film()] } });
            return axum::Json(films).into_response();
        }
        "library/sections/2/all" => json!([series()]),
        "library/metadata/5" => json!([film()]),
        "library/metadata/800" => json!([series()]),
        "library/metadata/800/children" => json!([season()]),
        "library/metadata/802" => json!([season()]),
        "library/metadata/802/children" => json!([episode(1), episode(2), episode(3)]),
        "library/metadata/812" => json!([episode(2)]),
        "status/sessions" if *stand.playing.lock().unwrap() => {
            json!([{ "ratingKey": "5", "Player": { "machineIdentifier": TELEVISION } }])
        }
        "status/sessions" => json!([]),
        "clients" => {
            return axum::Json(json!({ "MediaContainer": { "size": 1, "Server": [{
                "name": "Living room", "machineIdentifier": TELEVISION,
                "product": "Plex for Samsung",
                "protocolCapabilities": "timeline,playback,navigation,playqueues",
            }] } }))
            .into_response()
        }
        "identity" => {
            let identity = json!({ "MediaContainer": { "machineIdentifier": "0f0f0f" } });
            return axum::Json(identity).into_response();
        }
        "playQueues" => {
            return axum::Json(json!({ "MediaContainer": { "playQueueID": 7 } })).into_response()
        }
        "security/token" => {
            let token = json!({ "MediaContainer": { "token": "transient-example" } });
            return axum::Json(token).into_response();
        }
        "player/playback/playMedia" if *stand.refuses.lock().unwrap() => {
            return StatusCode::FORBIDDEN.into_response()
        }
        "player/playback/playMedia" => {
            let target = headers
                .get("x-plex-target-client-identifier")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            let query = uri.query().unwrap_or_default();
            let command = (target.to_owned(), query.to_owned());
            stand.commands.lock().unwrap().push(command);
            return StatusCode::OK.into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let size = entries.as_array().map_or(0, Vec::len);
    let container = json!({ "size": size, "totalSize": size, "Metadata": entries });
    axum::Json(json!({ "MediaContainer": container })).into_response()
}

async fn set(lab: &Lab, id: &str, mut arguments: Value) {
    arguments["version"] = version(lab).await.into();
    let (status, answer) = act(lab, id, arguments).await;
    assert_eq!(status, 200, "{id}: {answer}\n{}", lab.server_log());
}

/// The screen of a place, as a front end opens it, and its status.
async fn open(lab: &Lab, token: &str, place: Value) -> (u16, String) {
    call(lab, Method::POST, "api/v1/ui/open", token, Some(place)).await
}

struct House {
    lab: Lab,
    upstream: String,
    stand: Arc<Stand>,
    _secrets: TempDir,
}

impl House {
    async fn start(tag: &str, servers: &[&str]) -> House {
        let stand = Arc::new(Stand::default());
        let router = axum::Router::new()
            .fallback(products)
            .with_state(stand.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await });
        let secrets = TempDir::new(&format!("{tag}-secrets"));
        let token_file = secrets.path().join("token");
        std::fs::write(&token_file, TOKEN).unwrap();
        let lab = Lab::start_with(
            tag,
            LabOptions {
                extra: format!(
                    "[settings]\nfiles_dir = {}\n",
                    toml_string(&secrets.path().display().to_string())
                ),
                history: true,
                ..LabOptions::default()
            },
        )
        .await;
        for id in servers {
            let service = json!({
                "id": id, "adapter": "plex", "url": format!("http://{upstream}/{id}"),
                "token_file": token_file.display().to_string(),
                "options": {
                    "player_url": format!("http://{upstream}"),
                    "public_url": "https://films.example.org",
                },
            });
            set(&lab, "settings_service_set", service).await;
        }
        set(&lab, "settings_interface_set", json!({ "shell": true })).await;
        House {
            lab,
            upstream,
            stand,
            _secrets: secrets,
        }
    }

    /// Nothing drawn holds where the media servers are or their token.
    fn keeps_secrets(&self, drawn: &str) {
        for secret in [self.upstream.as_str(), TOKEN] {
            assert!(!drawn.contains(secret), "{secret} in {drawn}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_opens_the_films_they_were_given_and_no_others() {
    let house = House::start("titles", &[CINEMA, ATTIC]).await;
    let lab = &house.lab;
    for name in ["ana", "bo"] {
        set(lab, "people_add", json!({ "name": name, "role": "member" })).await;
    }
    for (id, person) in [(CINEMA, "ana"), (ATTIC, "bo")] {
        let grant = json!({ "kind": "service", "id": id, "person": person, "may": "read" });
        set(lab, "access_set", grant).await;
    }
    let ana = browser_of(lab, "ana").await;
    let ana_token = support::house::device_of(lab, "ana").await;

    // From the shell, and from the navigation of the pages.
    let (status, shell) = page(lab, "shell", &ana).await;
    assert_eq!(status, 200);
    assert!(shell.contains("data-key=\"sys:titles\""), "{shell}");
    assert!(shell.contains("data-open=\"place:media_home\""), "{shell}");
    let (status, home) = page(lab, "media/titles", &ana).await;
    assert_eq!(status, 200, "{home}");
    assert!(
        home.contains("<a class=\"nav-link\" href=\"/media/titles\" aria-current=\"page\">"),
        "{home}"
    );
    // What was being watched, then the rows, with pictures of paapeOS.
    let at = |text: &str| {
        home.find(text)
            .unwrap_or_else(|| panic!("{text} is not in {home}"))
    };
    let order = [
        "Season 2, episode 2: Part 2",
        "Continue watching",
        "Recently added",
        "Films</h2>",
        "in Films",
        "Series at home",
    ];
    let places: Vec<usize> = order.iter().map(|text| at(text)).collect();
    assert!(places.is_sorted(), "{places:?}: {home}");
    at("/api/v1/media/catalog/cinema/picture/5?kind=poster&amp;width=320");
    assert!(!home.contains(ATTIC), "{home}");
    house.keeps_secrets(&home);

    // A library, a series, a season, an episode and the point reached.
    for (path, reads) in [
        (
            "media/titles/cinema/1",
            vec!["Kilometre 94", "/media/titles/cinema/1?offset=1"],
        ),
        (
            "media/title/cinema/800",
            vec!["S2 E2 · Part 2", "/media/title/cinema/802"],
        ),
        (
            "media/title/cinema/802",
            vec!["Part 3", "/media/title/cinema/812", "Stopped at 25:12"],
        ),
        (
            "media/title/cinema/812",
            vec!["Stopped at 25:12, 23 min left", "3. Part 3", "See season 2"],
        ),
        (
            "media/title/cinema/5",
            vec!["Film, 2021, 1h 30m", "A road that ends early."],
        ),
    ] {
        let (status, body) = page(lab, path, &ana).await;
        assert_eq!(status, 200, "{path}: {body}");
        for text in reads {
            assert!(body.contains(text), "{path}, {text}: {body}");
        }
        house.keeps_secrets(&body);
    }

    // The places a front end opens, for the one source of hers.
    let title =
        |source: &str, item: &str| json!({ "kind": "media_title", "source": source, "item": item });
    let library =
        |source: &str| json!({ "kind": "media_library", "source": source, "library": "1" });
    let (status, screen) = open(lab, &ana_token, json!({ "kind": "media_home" })).await;
    assert_eq!(status, 200, "{screen}");
    assert!(
        screen.contains(CINEMA) && !screen.contains(ATTIC),
        "{screen}"
    );
    house.keeps_secrets(&screen);
    for place in [title(CINEMA, "5"), library(CINEMA)] {
        let (status, screen) = open(lab, &ana_token, place).await;
        assert_eq!(status, 200, "{screen}");
    }
    // Bo's answers as one there never was, and is not asked.
    house.stand.asked.lock().unwrap().clear();
    for (theirs, never) in [
        (title(ATTIC, "5"), title("absent", "5")),
        (library(ATTIC), library("absent")),
    ] {
        let theirs = open(lab, &ana_token, theirs).await;
        assert_eq!(theirs.0, 404, "{}", theirs.1);
        assert_eq!(theirs, open(lab, &ana_token, never).await);
    }
    let picture =
        |source: &str| format!("api/v1/media/catalog/{source}/picture/5?kind=poster&width=320");
    let theirs = get_as(lab, &picture(ATTIC), &ana_token).await;
    assert_eq!(theirs.0, 404, "{}", theirs.1);
    assert_eq!(theirs, get_as(lab, &picture("absent"), &ana_token).await);
    for path in ["media/title/attic/5", "media/titles/attic/1"] {
        assert_eq!(page(lab, path, &ana).await.0, 404, "{path}");
    }
    // Nor does an item that cannot be one reach the media server.
    for item in ["..%2F5", "5%3Fa=b", "5%2Fchildren"] {
        let path = format!("media/title/cinema/{item}");
        assert_eq!(page(lab, &path, &ana).await.0, 404, "{path}");
    }
    let asked = house.stand.asked.lock().unwrap().clone();
    assert!(
        !asked
            .iter()
            .any(|path| path.starts_with("/attic") || path.contains("..")),
        "{asked:?}"
    );
    let (status, bytes) = get_as(lab, &picture(CINEMA), &ana_token).await;
    assert_eq!((status, bytes.as_str()), (200, "a picture"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_house_without_a_media_server_says_so() {
    let house = House::start("titles-none", &[]).await;
    let lab = &house.lab;
    let owner = browser(lab, OPERATOR_TOKEN).await;
    let (_, shell) = page(lab, "shell", &owner).await;
    assert!(!shell.contains("sys:titles"), "{shell}");
    let (status, home) = page(lab, "media/titles", &owner).await;
    assert_eq!(status, 200, "{home}");
    assert!(
        home.contains("There are no films or series here yet."),
        "{home}"
    );
    assert!(!home.contains("href=\"/media/titles\""), "{home}");
}

/// Presses the button of the page's form that sends the film to the
/// television from where it stopped; where the answer leads.
async fn watch(lab: &Lab, cookie: &str, drawn: &str) -> String {
    let form = drawn
        .split("<form")
        .find(|form| {
            form.contains(&format!("name=\"player\" value=\"{TELEVISION}\""))
                && form.contains("name=\"resume\" value=\"true\"")
        })
        .unwrap_or_else(|| panic!("no button for the television in {drawn}"));
    let fields = ["csrf", "command", "player", "resume"].map(|name| {
        (
            name,
            hidden(form, name).unwrap_or_else(|| panic!("{name}: {form}")),
        )
    });
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/actions/command", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(&fields)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 303, "{}", lab.server_log());
    let to = response.headers()[reqwest::header::LOCATION.as_str()]
        .to_str()
        .unwrap();
    to.trim_start_matches('/').to_owned()
}

/// The page at `path`, read again until it says `sentence`.
async fn until(lab: &Lab, path: &str, cookie: &str, sentence: &str) -> String {
    let start = std::time::Instant::now();
    loop {
        let (status, drawn) = page(lab, path, cookie).await;
        assert_eq!(status, 200, "{drawn}");
        if drawn.contains(sentence) {
            return drawn;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "{sentence} never came: {drawn}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_title_is_sent_to_the_television_from_its_page_and_only_what_was_seen_is_said() {
    let house = House::start("titles-watch", &[CINEMA]).await;
    let lab = &house.lab;
    for (name, may) in [("ana", "read"), ("bo", "operate")] {
        set(lab, "people_add", json!({ "name": name, "role": "member" })).await;
        let grant = json!({ "kind": "service", "id": CINEMA, "person": name, "may": may });
        set(lab, "access_set", grant).await;
    }
    let path = "media/title/cinema/5";

    // Who may only read has the page, the way to the server's own, and no
    // button that names another device.
    let ana = browser_of(lab, "ana").await;
    let (status, drawn) = page(lab, path, &ana).await;
    assert_eq!(status, 200, "{drawn}");
    assert!(
        drawn.contains("The administrator can allow watching from here."),
        "{drawn}"
    );
    assert!(!drawn.contains(TELEVISION), "{drawn}");
    assert!(
        drawn.contains("https://films.example.org/web/index.html#!/server/0f0f0f/details?key=%2Flibrary%2Fmetadata%2F5"),
        "{drawn}"
    );
    house.keeps_secrets(&drawn);

    let bo = browser_of(lab, "bo").await;
    let (_, drawn) = page(lab, path, &bo).await;
    assert!(drawn.contains("Living room"), "{drawn}");
    house.keeps_secrets(&drawn);
    // A television that refuses is said at once, and the answer still comes
    // back to the title, which says so.
    *house.stand.refuses.lock().unwrap() = true;
    let back = watch(lab, &bo, &drawn).await;
    assert!(back.starts_with(path), "{back}");
    let (_, refused) = page(lab, path, &bo).await;
    assert!(
        refused.contains("Living room refused the title."),
        "{refused}"
    );
    *house.stand.refuses.lock().unwrap() = false;
    let back = watch(lab, &bo, &drawn).await;
    assert_eq!(back, format!("{path}?said=running"));
    // The server is still asking the media server whether it plays.
    let (_, drawn) = page(lab, path, &bo).await;
    assert!(drawn.contains("Looking for Living room…"), "{drawn}");
    assert!(!drawn.contains("Playing on"), "{drawn}");
    let command = house.stand.commands.lock().unwrap()[0].clone();
    assert_eq!(command.0, TELEVISION);
    assert!(
        command.1.contains("key=%2Flibrary%2Fmetadata%2F5") && command.1.contains("offset=4320000"),
        "{}",
        command.1
    );
    // No session showed: the application is open, and nothing more is said.
    let drawn = until(
        lab,
        path,
        &bo,
        "is open on Living room: choose the title there.",
    )
    .await;
    assert!(
        drawn.contains("The film did not start automatically."),
        "{drawn}"
    );
    assert!(!drawn.contains("Playing on"), "{drawn}");
    // Once more, and now the television shows the film.
    *house.stand.playing.lock().unwrap() = true;
    assert!(watch(lab, &bo, &drawn).await.starts_with(path));
    until(lab, path, &bo, "Playing on Living room.").await;
}

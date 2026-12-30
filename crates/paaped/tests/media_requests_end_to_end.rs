//! Asking for a title and following it, end to end (ADR 64): the real
//! `paaped` binary over a media server, a request manager and a films queue
//! written for the test, used through the classic pages and as the shell uses
//! it.

mod support;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{header, HeaderMap, Method as Verb, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use reqwest::Method;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use support::house::{act, browser_of, call, device_of, hidden, page, television, version};
use support::{toml_string, Lab, LabOptions, TempDir, OPERATOR_TOKEN};

const KEY: &str = "a-key-of-the-stand-ins";

/// The films the request manager knows: id and name.
const FILMS: [(u64, &str); 3] = [(603, "A Film"), (604, "A Slow Film"), (605, "Another Film")];

/// How far the house has got with what was asked.
#[derive(Default)]
struct Upstream {
    /// The ids asked for, in order.
    asked: Vec<u64>,
    /// The queue holds them.
    fetching: bool,
    /// [`FILMS`]'s first is in the library.
    arrived: bool,
    /// The series' request, as it reached the manager, until it is taken back.
    series: Option<Value>,
}

type Shared = Arc<Mutex<Upstream>>;

fn film(upstream: &Upstream, id: u64) -> Value {
    let name = FILMS.iter().find(|(known, _)| *known == id).unwrap().1;
    let mut film = json!({ "id": id, "mediaType": "movie", "title": name, "adult": false,
        "releaseDate": "2024-03-30", "overview": "A house by the water." });
    if upstream.asked.contains(&id) {
        film["mediaInfo"] = json!({ "tmdbId": id, "status": 3 });
    }
    film
}

/// A series the house has the first season of.
fn series(upstream: &Upstream) -> Value {
    let season = |number: u32| {
        json!({ "seasonNumber": number, "episodeCount": 8,
            "airDate": format!("202{number}-01-14") })
    };
    let asked: Vec<Value> = upstream
        .series
        .iter()
        .map(
            |request| json!({ "id": 9, "status": 2, "is4k": false, "seasons": request["seasons"] }),
        )
        .collect();
    json!({ "id": 1399, "name": "A Series", "firstAirDate": "2021-01-14", "overview": "",
        "externalIds": { "tvdbId": 121_361 },
        "nextEpisodeToAir": { "airDate": "2099-01-14" },
        "seasons": [season(1), season(2), season(3), season(4)],
        "mediaInfo": { "status": 4, "requests": asked,
            "seasons": [{ "seasonNumber": 1, "status": 5 }] } })
}

/// The series' request as the manager follows it.
fn followed_series(upstream: &Upstream) -> Option<Value> {
    let request = upstream.series.as_ref()?;
    Some(json!({ "id": 9, "type": "tv", "status": 2, "is4k": false,
        "createdAt": "2026-12-21T10:00:00.000Z", "seasons": request["seasons"],
        "media": { "tmdbId": 1399, "tvdbId": 121_361, "status": 4,
            "seasons": [{ "seasonNumber": 1, "status": 5 }] },
        "requestedBy": { "displayName": "The house" } }))
}

fn in_library() -> Value {
    json!({ "ratingKey": "77", "type": "movie", "title": "A Film", "year": 2024,
        "duration": 5_400_000, "librarySectionID": 1, "Guid": [{ "id": "tmdb://603" }] })
}

fn plex(upstream: &Upstream, rest: &str, query: &str) -> Response {
    let matching = query.contains("title=A+Film") || query.contains("title=A%20Film");
    let found = match rest {
        "library/sections" => {
            let libraries = json!({ "MediaContainer": { "Directory": [
                { "key": "1", "title": "Films", "type": "movie" },
            ]}});
            return axum::Json(libraries).into_response();
        }
        "library/sections/1/all" if upstream.arrived && matching => vec![in_library()],
        "library/metadata/77" if upstream.arrived => vec![in_library()],
        "library/sections/1/all"
        | "library/onDeck"
        | "library/recentlyAdded"
        | "status/sessions" => Vec::new(),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let size = found.len();
    let container = json!({ "size": size, "totalSize": size, "Metadata": found });
    axum::Json(json!({ "MediaContainer": container })).into_response()
}

fn requests(
    upstream: &mut Upstream,
    verb: &Verb,
    rest: &str,
    query: &str,
    body: &[u8],
) -> Response {
    let answer = match (verb.as_str(), rest) {
        ("GET", "api/v1/search") => {
            let mut results: Vec<Value> = FILMS
                .iter()
                .filter(|(_, name)| {
                    query.contains(&format!("query={}&", name.replace(' ', "+")))
                        || query.contains(&format!("query={}&", name.replace(' ', "%20")))
                })
                .map(|(id, _)| film(upstream, *id))
                .collect();
            if query.contains("Series") {
                let mut found = series(upstream);
                found["mediaType"] = "tv".into();
                results.push(found);
            }
            json!({ "page": 1, "totalPages": 1, "results": results })
        }
        ("POST", "api/v1/request") => {
            let mut asked: Value = serde_json::from_slice(body).unwrap();
            if asked["mediaType"] == "tv" {
                let seasons = asked["seasons"].as_array().unwrap().iter();
                asked["seasons"] = seasons.map(|n| json!({ "seasonNumber": n })).collect();
                upstream.series = Some(asked);
                return axum::Json(json!({ "id": 9, "status": 2 })).into_response();
            }
            upstream.asked.push(asked["mediaId"].as_u64().unwrap());
            json!({ "id": upstream.asked.len(), "status": 2 })
        }
        ("GET", "api/v1/request") => {
            let mut results: Vec<Value> = upstream
                .asked
                .iter()
                .enumerate()
                .map(|(index, id)| {
                    let arrived = upstream.arrived && *id == 603;
                    json!({ "id": index + 1, "type": "movie",
                        "status": if arrived { 5 } else { 2 },
                        "createdAt": format!("2026-12-20T1{index}:00:00.000Z"),
                        "media": { "tmdbId": id, "status": if arrived { 5 } else { 3 } },
                        "requestedBy": { "displayName": "Ana" } })
                })
                .collect();
            results.extend(followed_series(upstream));
            json!({ "results": results })
        }
        ("GET", "api/v1/tv/1399") => series(upstream),
        ("GET", "api/v1/request/9") => match followed_series(upstream) {
            Some(request) => request,
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        ("DELETE", "api/v1/request/9") => {
            upstream.series = None;
            return StatusCode::NO_CONTENT.into_response();
        }
        ("GET", "api/v1/request/count") => json!({ "pending": 0 }),
        ("GET", path) => match path
            .strip_prefix("api/v1/movie/")
            .and_then(|id| id.parse().ok())
        {
            Some(id) => film(upstream, id),
            None => return StatusCode::NOT_FOUND.into_response(),
        },
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    axum::Json(answer).into_response()
}

fn queue(upstream: &Upstream, rest: &str) -> Response {
    let entry = |id: u64, left: u64, stuck: Option<&str>| {
        json!({ "movie": { "tmdbId": id, "title": "A title" }, "size": 1000, "sizeleft": left,
            "timeleft": "00:21:00", "status": "downloading",
            "trackedDownloadStatus": if stuck.is_some() { "warning" } else { "ok" },
            "trackedDownloadState": "downloading", "errorMessage": stuck })
    };
    let records: Vec<Value> = upstream
        .asked
        .iter()
        .filter(|id| upstream.fetching && !(upstream.arrived && **id == 603))
        .map(|id| match id {
            604 => entry(
                *id,
                800,
                Some("The download is stalled with no connections"),
            ),
            _ => entry(*id, 630, None),
        })
        .collect();
    match rest {
        "api/v3/queue" => {
            axum::Json(json!({ "totalRecords": records.len(), "records": records })).into_response()
        }
        "api/v3/wanted/missing" => {
            axum::Json(json!({ "totalRecords": 0, "records": [] })).into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// The three products, each under a path of its own.
async fn products(
    State(upstream): State<Shared>,
    verb: Verb,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (product, rest) = path.split_once('/').unwrap_or((path, ""));
    // Health is asked at each one's own address, without a key.
    if rest.is_empty() {
        return StatusCode::OK.into_response();
    }
    let key = ["x-plex-token", "x-api-key"]
        .iter()
        .find_map(|name| headers.get(*name));
    if key.is_none_or(|key| key != KEY) {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "text/plain")],
            "no key",
        )
            .into_response();
    }
    let query = uri.query().unwrap_or_default();
    let mut upstream = upstream.lock().unwrap();
    match product {
        "cinema" => plex(&upstream, rest, query),
        "asks" => requests(&mut upstream, &verb, rest, query, &body),
        "films" => queue(&upstream, rest),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

struct House {
    lab: Lab,
    upstream: Shared,
    _secrets: TempDir,
}

impl House {
    async fn start() -> House {
        House::start_with("requests", "").await
    }

    /// The house with `extra` in its configuration.
    async fn start_with(tag: &str, extra: &str) -> House {
        let upstream = Shared::default();
        let router = axum::Router::new()
            .fallback(products)
            .with_state(upstream.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(listener, router).await });
        let secrets = TempDir::new("requests-secrets");
        let key_file = secrets.path().join("key");
        std::fs::write(&key_file, KEY).unwrap();
        let lab = Lab::start_with(
            tag,
            LabOptions {
                extra: format!(
                    "[settings]\nfiles_dir = {}\n{extra}",
                    toml_string(&secrets.path().display().to_string())
                ),
                history: true,
                public_url: true,
                ..LabOptions::default()
            },
        )
        .await;
        for (id, adapter) in [("cinema", "plex"), ("asks", "seerr"), ("films", "radarr")] {
            let service = json!({
                "id": id, "adapter": adapter, "url": format!("http://{address}/{id}"),
                "token_file": key_file.display().to_string(),
            });
            set(&lab, "settings_service_set", service).await;
        }
        set(&lab, "settings_interface_set", json!({ "shell": true })).await;
        House {
            lab,
            upstream,
            _secrets: secrets,
        }
    }
}

async fn set(lab: &Lab, id: &str, mut arguments: Value) {
    arguments["version"] = version(lab).await.into();
    let (status, answer) = act(lab, id, arguments).await;
    assert_eq!(status, 200, "{id}: {answer}\n{}", lab.server_log());
}

/// The screen of a place, as the shell opens it.
async fn open(lab: &Lab, token: &str, place: Value) -> (u16, Value) {
    let (status, text) = call(lab, Method::POST, "api/v1/ui/open", token, Some(place)).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// The buttons of a screen: each command of its tables.
fn buttons(screen: &Value) -> Vec<Value> {
    screen["blocks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| block["rows"].as_array())
        .flatten()
        .flat_map(|row| row.as_array().into_iter().flatten())
        .filter(|cell| cell["type"] == "command")
        .map(|cell| cell["command"].clone())
        .collect()
}

/// What the classic form of a command sends, and where it goes after.
async fn press(lab: &Lab, cookie: &str, form: &str) -> (u16, Option<String>) {
    send(lab, cookie, form, &[]).await
}

/// The same, with the fields filled in.
async fn send(
    lab: &Lab,
    cookie: &str,
    form: &str,
    fields: &[(&str, &str)],
) -> (u16, Option<String>) {
    let csrf = hidden(form, "csrf").expect("a token");
    let command = hidden(form, "command").expect("a command");
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .post(format!("{}/actions/command", lab.url()))
        .header(reqwest::header::COOKIE, cookie)
        .header(reqwest::header::ORIGIN, lab.url())
        .form(
            &[
                &[("csrf", csrf.as_str()), ("command", command.as_str())],
                fields,
            ]
            .concat(),
        )
        .send()
        .await
        .unwrap();
    let to = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (response.status().as_u16(), to)
}

/// `text` holds every one of `reads`, in that order.
fn reads(text: &str, reads: &[&str]) {
    let mut from = 0;
    for wanted in reads {
        let at = text[from..]
            .find(wanted)
            .unwrap_or_else(|| panic!("{wanted} is not after {from} in {text}"));
        from += at + wanted.len();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_film_is_searched_asked_for_after_a_question_and_followed_until_it_opens() {
    let house = House::start().await;
    let lab = &house.lab;
    for name in ["ana", "bo", "cy"] {
        set(lab, "people_add", json!({ "name": name, "role": "member" })).await;
    }
    // Ana asks; Bo only reads; Cy is given nothing.
    for (person, id, may) in [
        ("ana", "cinema", "read"),
        ("ana", "asks", "operate"),
        ("ana", "films", "read"),
        ("bo", "cinema", "read"),
        ("bo", "asks", "read"),
        ("bo", "films", "read"),
    ] {
        let grant = json!({ "kind": "service", "id": id, "person": person, "may": may });
        set(lab, "access_set", grant).await;
    }
    let ana = browser_of(lab, "ana").await;
    let ana_token = device_of(lab, "ana").await;
    let bo = browser_of(lab, "bo").await;
    let bo_token = device_of(lab, "bo").await;
    let cy = browser_of(lab, "cy").await;
    let cy_token = device_of(lab, "cy").await;

    // The ways to it, for who has a request manager.
    let (_, shell) = page(lab, "shell", &ana).await;
    reads(&shell, &["data-key=\"sys:requests\""]);
    assert!(
        shell.contains("data-open=\"place:media_requests\""),
        "{shell}"
    );
    let (status, list) = page(lab, "media/requests", &ana).await;
    assert_eq!(status, 200, "{list}");
    reads(
        &list,
        &["href=\"/media/requests\"", "Nothing asked for yet."],
    );
    reads(
        &list,
        &["action=\"/media/ask\"", "Search a film or a series"],
    );

    // Ana searches what the house lacks and is asked before anything is.
    let (status, found) = page(lab, "media/ask?q=A+Film", &ana).await;
    assert_eq!(status, 200, "{found}");
    reads(
        &found,
        &[
            "To ask for",
            "A Film",
            "Film, 2024",
            "Ask for A Film (2024)? Follow it in Requests.",
            "name=\"command\"",
        ],
    );
    assert!(!found.contains(KEY), "{found}");
    // Bo reads the same without a button.
    let (_, closed) = page(lab, "media/ask?q=A+Film", &bo).await;
    reads(
        &closed,
        &["Asking for titles is not open to you here.", "A Film"],
    );
    assert!(!closed.contains("name=\"command\""), "{closed}");
    assert!(house.upstream.lock().unwrap().asked.is_empty());

    // She confirms, and lands on the requests.
    let form = &found[found.find("Ask for A Film").unwrap()..];
    assert_eq!(
        press(lab, &ana, form).await,
        (303, Some("/media/requests?said=done".to_owned())),
        "{}",
        lab.server_log()
    );
    assert_eq!(house.upstream.lock().unwrap().asked, [603]);
    let (_, list) = page(lab, "media/requests?said=done", &ana).await;
    reads(
        &list,
        &[
            "Done.",
            "On their way",
            "A Film",
            "Searching",
            "Asked by Ana",
        ],
    );

    // The shell does the same through the API, with the other two.
    for name in ["A Slow Film", "Another Film"] {
        let place = json!({ "kind": "media_ask", "q": name });
        let (status, screen) = open(lab, &ana_token, place.clone()).await;
        assert_eq!(status, 200, "{screen}");
        let [command] = &buttons(&screen)[..] else {
            panic!("one button: {screen}");
        };
        assert_eq!(command["id"], "media_request");
        assert_eq!(command["then"], json!({ "kind": "media_requests" }));
        assert!(
            command["confirm"].as_str().unwrap().contains(name),
            "{command}"
        );
        let (_, theirs) = open(lab, &bo_token, place).await;
        assert_eq!(buttons(&theirs), Vec::<Value>::new(), "{theirs}");
        let body = json!({ "command": command, "fields": {} });
        let (status, done) =
            call(lab, Method::POST, "api/v1/commands", &ana_token, Some(body)).await;
        assert_eq!(status, 200, "{done}");
        let done: Value = serde_json::from_str(&done).unwrap();
        assert_eq!(done["outcome"], "done", "{done}");
        // The sentence of the operation, which the window says.
        assert!(
            done["message"]
                .as_str()
                .is_some_and(|said| !said.is_empty()),
            "{done}"
        );
        assert_eq!(done["target"], json!({ "kind": "media_requests" }));
    }

    // It downloads, and one of them stops.
    house.upstream.lock().unwrap().fetching = true;
    let (_, list) = page(lab, "media/requests", &ana).await;
    reads(
        &list,
        &[
            "On their way",
            "Another Film",
            "Downloading, 37%",
            "21 min left",
            "A Film",
            "Needs attention",
            "A Slow Film",
            "The download stopped.",
            "It may resume automatically; if it is still stopped tomorrow, talk to the administrator.",
        ],
    );
    // The manager's own sentence is for who operates the lab.
    assert!(!list.contains("no connections"), "{list}");
    let (_, operators) = open(lab, OPERATOR_TOKEN, json!({ "kind": "media_requests" })).await;
    assert!(
        operators.to_string().contains("no connections"),
        "{operators}"
    );
    let (_, theirs) = page(lab, "media/requests", &bo).await;
    reads(&theirs, &["On their way", "Needs attention"]);
    assert!(!theirs.contains("name=\"command\""), "{theirs}");
    // Films and series leads there, and the media screen says where each is.
    let (_, films) = page(lab, "media/titles", &ana).await;
    reads(
        &films,
        &[
            "href=\"/media/ask\"",
            "href=\"/media/requests\"",
            "Requests on their way",
            "2 on their way",
        ],
    );
    let (status, media) = call(lab, Method::GET, "api/v1/ui/media", OPERATOR_TOKEN, None).await;
    assert_eq!(status, 200, "{media}");
    reads(&media, &["on their way", "A Film", "Downloading, 37%"]);
    assert!(media.contains("\"media_requests\""), "{media}");

    // It arrives, and opens.
    house.upstream.lock().unwrap().arrived = true;
    let (_, list) = page(lab, "media/requests", &ana).await;
    reads(
        &list,
        &[
            "Arrived",
            "href=\"/media/title/cinema/77\"",
            "A Film",
            "Ready to watch",
        ],
    );
    let (status, title) = page(lab, "media/title/cinema/77", &ana).await;
    assert_eq!(status, 200, "{title}");
    reads(&title, &["A Film"]);
    // The same search now shows it at home, with nothing left to ask.
    let (_, screen) = open(
        lab,
        &ana_token,
        json!({ "kind": "media_ask", "q": "A Film" }),
    )
    .await;
    assert!(screen.to_string().contains("In the library"), "{screen}");
    assert_eq!(buttons(&screen), Vec::<Value>::new(), "{screen}");

    // Who was given no source sees none of it.
    let (_, shell) = page(lab, "shell", &cy).await;
    assert!(!shell.contains("sys:requests"), "{shell}");
    for path in ["media/requests", "media/ask?q=A+Film"] {
        let (status, body) = page(lab, path, &cy).await;
        assert_eq!(status, 200, "{path}: {body}");
        assert!(!body.contains("Another Film"), "{path}: {body}");
        assert!(!body.contains("name=\"command\""), "{path}: {body}");
    }
    for place in [
        json!({ "kind": "media_requests" }),
        json!({ "kind": "media_ask", "q": "A Film" }),
    ] {
        let (status, screen) = open(lab, &cy_token, place).await;
        assert_eq!(status, 200, "{screen}");
        assert!(!screen.to_string().contains("Another Film"), "{screen}");
        assert_eq!(buttons(&screen), Vec::<Value>::new(), "{screen}");
    }
}

/// The notifications of the holder of `token`, the newest first: what each
/// says, its kind and where it leads.
async fn told(lab: &Lab, token: &str) -> Vec<(String, String, Value)> {
    let (status, list) = call(lab, Method::GET, "api/v1/notifications", token, None).await;
    assert_eq!(status, 200, "{list}");
    let list: Value = serde_json::from_str(&list).unwrap();
    let list = list["notifications"].as_array().unwrap().clone();
    list.into_iter()
        // That a device asks, or was let in, is told there too.
        .filter(|one| {
            !["device_admitted", "device_asking"].contains(&one["event"]["kind"].as_str().unwrap())
        })
        .map(|one| {
            let event = &one["event"];
            let said = ["subject", "state"]
                .iter()
                .find_map(|key| event[*key].as_str());
            (
                said.unwrap_or_default().to_owned(),
                event["kind"].as_str().unwrap().to_owned(),
                event["place"].clone(),
            )
        })
        .collect()
}

async fn ask(lab: &Lab, token: &str, id: u64) {
    let body = json!({ "id": id, "kind": "movie", "confirm": true, "all_seasons": false });
    let (status, answer) = call(
        lab,
        Method::POST,
        "api/v1/media/requests/asks",
        token,
        Some(body),
    )
    .await;
    assert!((200..300).contains(&status), "{status}: {answer}");
}

/// Sends the form of the place of notifications, as the shell does.
async fn choose(lab: &Lab, token: &str, fields: Value) -> Value {
    let command = json!({ "action": "call", "id": "notifications_choose",
        "then": { "kind": "notifications" } });
    let body = json!({ "command": command, "fields": fields });
    let (_, answer) = call(lab, Method::POST, "api/v1/commands", token, Some(body)).await;
    serde_json::from_str(&answer).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn whoever_asked_is_told_how_it_ends_and_others_what_they_chose() {
    // The operator sends notices to a hook too, and nothing leads to the bell.
    let hooked: Arc<Mutex<Vec<Value>>> = Arc::default();
    let hook = axum::Router::new().fallback({
        let hooked = hooked.clone();
        move |body: axum::Json<Value>| async move {
            hooked.lock().unwrap().push(body.0);
            StatusCode::NO_CONTENT
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, hook).await });
    let secrets = TempDir::new("requests-hook");
    let secret = secrets.path().join("hmac");
    std::fs::write(&secret, "a-secret-of-the-hook").unwrap();
    let house = House::start_with(
        "requests-told",
        &format!(
            "[comms]\nenabled = true\n[comms.channels.hook]\nadapter = \"webhook\"\n\
             url = \"http://127.0.0.1:{port}/hook\"\nallow_private = true\nallow_http = true\n\
             secret_file = {}\n[[comms.routes]]\nkinds = [\"notice\"]\nchannels = [\"hook\"]\n",
            toml_string(&secret.display().to_string())
        ),
    )
    .await;
    let lab = &house.lab;
    for name in ["ana", "bo", "cy"] {
        set(lab, "people_add", json!({ "name": name, "role": "member" })).await;
    }
    for (person, id, may) in [
        ("ana", "cinema", "read"),
        ("ana", "asks", "operate"),
        ("bo", "cinema", "read"),
        ("bo", "asks", "read"),
    ] {
        let grant = json!({ "kind": "service", "id": id, "person": person, "may": may });
        set(lab, "access_set", grant).await;
    }
    let ana_browser = browser_of(lab, "ana").await;
    let ana = device_of(lab, "ana").await;
    let bo = device_of(lab, "bo").await;
    let cy = device_of(lab, "cy").await;
    let coded = television(lab, "ana").await;

    // Bo chooses films and series, the one subject open to him. Cy, who may
    // not read the request manager, is offered none, and refused by name.
    let (status, place) = open(lab, &bo, json!({ "kind": "notifications" })).await;
    assert_eq!(status, 200, "{place}");
    let offered = place.to_string();
    assert!(offered.contains("Films and series"), "{offered}");
    assert!(!offered.contains("A disk that fails"), "{offered}");
    let chosen = choose(lab, &bo, json!({ "media": "yes" })).await;
    assert_eq!(chosen["outcome"], "done", "{chosen}");
    assert_eq!(chosen["target"]["kind"], "notifications", "{chosen}");
    let (_, place) = open(lab, &cy, json!({ "kind": "notifications" })).await;
    assert!(!place.to_string().contains("Films and series"), "{place}");
    for (who, topic) in [(&cy, "media"), (&bo, "health"), (&bo, "app:wiki")] {
        let (status, refused) = call(
            lab,
            Method::PUT,
            "api/v1/notifications/subscriptions",
            who,
            Some(json!({ "topics": [topic] })),
        )
        .await;
        assert_eq!(status, 403, "{topic}: {refused}");
        assert!(refused.contains(topic), "{refused}");
    }
    let (_, kept) = call(
        lab,
        Method::GET,
        "api/v1/notifications/subscriptions",
        &bo,
        None,
    )
    .await;
    assert_eq!(kept, r#"{"topics":["media"]}"#);

    // Ana asks for two: one arrives and the other one stops.
    ask(lab, &ana, 603).await;
    ask(lab, &ana, 604).await;
    {
        let mut upstream = house.upstream.lock().unwrap();
        upstream.fetching = true;
        upstream.arrived = true;
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
    while told(lab, &ana).await.len() < 2 || hooked.lock().unwrap().len() < 2 {
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}\n{}",
            told(lab, &ana).await,
            lab.server_log()
        );
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    // Two more looks at the requests, and nothing is told again.
    tokio::time::sleep(std::time::Duration::from_secs(41)).await;
    let mut hers = told(lab, &ana).await;
    hers.sort_by(|a, b| a.0.cmp(&b.0));
    let title = json!({ "kind": "media_title", "source": "cinema", "item": "77" });
    assert_eq!(
        hers,
        [
            (
                "A Film is available.".to_owned(),
                "message".to_owned(),
                title
            ),
            (
                "A Slow Film: the download stopped.".to_owned(),
                "message".to_owned(),
                json!({ "kind": "media_requests" })
            ),
        ]
    );
    // The house tells Bo, who asked to know, and names nobody.
    let mut his: Vec<_> = told(lab, &bo).await;
    his.sort_by(|a, b| a.0.cmp(&b.0));
    let states: Vec<_> = his
        .iter()
        .map(|(state, kind, _)| (state.as_str(), kind.as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("asked", "request_changed"),
            ("asked", "request_changed"),
            ("available", "request_changed"),
            ("stuck", "request_changed")
        ]
    );
    assert!(told(lab, &cy).await.is_empty());
    assert!(told(lab, OPERATOR_TOKEN).await.is_empty());
    let (_, log) = call(
        lab,
        Method::GET,
        "api/v1/events?limit=200",
        OPERATOR_TOKEN,
        None,
    )
    .await;
    let log: Value = serde_json::from_str(&log).unwrap();
    for event in log["events"].as_array().unwrap() {
        assert_ne!(event["kind"], "message", "{event}");
        if event["kind"] == "request_changed" {
            assert!(!event.to_string().contains("ana"), "{event}");
        }
    }

    // The same message left by the route, with the address of its place.
    let sent = hooked.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "{sent:?}");
    let arrived = sent
        .iter()
        .find(|one| one["subject"] == "A Film is available.")
        .unwrap();
    assert_eq!(arrived["recipient"], "user:ana");
    assert!(
        arrived["text"]
            .as_str()
            .unwrap()
            .ends_with(&format!("{}/media/title/cinema/77", lab.url())),
        "{arrived}"
    );

    // On her pages the notice leads to the title; on a device approved with a
    // code there is none, and it says where to look.
    let (status, own) = page(lab, "notifications", &ana_browser).await;
    assert_eq!(status, 200, "{own}");
    reads(
        &own,
        &[
            "href=\"/notifications\"",
            "href=\"/media/title/cinema/77\"",
            "A Film is available.",
            "Notification topics",
        ],
    );
    assert!(!own.contains("approved with a code"), "{own}");
    assert!(told(lab, &coded).await.is_empty());
    let (_, place) = open(lab, &coded, json!({ "kind": "notifications" })).await;
    assert!(
        place
            .to_string()
            .contains("This device was approved with a code"),
        "{place}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn seasons_are_chosen_and_only_who_asked_takes_the_request_back() {
    let house = House::start().await;
    let lab = &house.lab;
    for name in ["ana", "bo"] {
        set(lab, "people_add", json!({ "name": name, "role": "member" })).await;
        for id in ["asks", "films"] {
            let grant = json!({ "kind": "service", "id": id, "person": name, "may": "operate" });
            set(lab, "access_set", grant).await;
        }
    }
    let ana = browser_of(lab, "ana").await;
    let ana_token = device_of(lab, "ana").await;
    let bo_token = device_of(lab, "bo").await;

    // The search leads to the series, whose first season is not offered.
    let (_, found) = page(lab, "media/ask?q=A+Series", &ana).await;
    reads(&found, &["To ask for", "A Series"]);
    assert!(
        found.contains("href=\"/media/ask/asks/tv-1399\""),
        "{found}"
    );
    let (status, choice) = page(lab, "media/ask/asks/tv-1399", &ana).await;
    assert_eq!(status, 200, "{choice}");
    reads(
        &choice,
        &[
            "Next episode: 14 January 2099",
            "In the library: Season 1",
            "Ask for A Series (2021)?",
            "name=\"seasons\" value=\"2\" checked",
            "Season 2 · 8 episodes · 14 January 2022",
            "name=\"seasons\" value=\"4\" checked",
        ],
    );
    assert!(!choice.contains("name=\"seasons\" value=\"1\""), "{choice}");

    // Two of the three are ticked, and only those reach the manager.
    let form = &choice[choice.find("Ask for A Series").unwrap()..];
    let sent = send(lab, &ana, form, &[("seasons", "2"), ("seasons", "4")]).await;
    assert_eq!(
        sent,
        (303, Some("/media/requests?said=done".to_owned())),
        "{}",
        lab.server_log()
    );
    let reached = house.upstream.lock().unwrap().series.clone().unwrap();
    assert_eq!(
        reached["seasons"],
        json!([{ "seasonNumber": 2 }, { "seasonNumber": 4 }])
    );
    let (_, choice) = page(lab, "media/ask/asks/tv-1399", &ana).await;
    reads(&choice, &["Already asked for: Seasons 2, 4", "value=\"3\""]);

    // Bo sees it, has no button, and learns nothing by trying.
    let (_, list) = page(lab, "media/requests", &ana).await;
    reads(&list, &["A Series", "Seasons 2, 4", "Cancel"]);
    let place = json!({ "kind": "media_requests" });
    let (_, theirs) = open(lab, &bo_token, place.clone()).await;
    assert!(theirs.to_string().contains("A Series"), "{theirs}");
    assert!(
        !theirs.to_string().contains("media_request_cancel"),
        "{theirs}"
    );
    let path = "api/v1/media/requests/asks/";
    let not_his = call(lab, Method::DELETE, &format!("{path}9"), &bo_token, None).await;
    let not_there = call(lab, Method::DELETE, &format!("{path}10"), &bo_token, None).await;
    assert_eq!(not_his, not_there);
    assert_eq!(not_his.0, 404, "{}", not_his.1);
    assert!(house.upstream.lock().unwrap().series.is_some());

    // Ana cancels with the button of the card, as the shell does.
    let (_, screen) = open(lab, &ana_token, place).await;
    let command = screen["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|block| block["cards"].as_array())
        .flatten()
        .find_map(|card| card.get("command"))
        .unwrap_or_else(|| panic!("a button: {screen}"));
    assert_eq!(command["command"]["id"], "media_request_cancel");
    let question = command["command"]["confirm"].as_str().unwrap();
    assert!(question.ends_with("What was already downloaded is not deleted."));
    let body = json!({ "command": command["command"], "fields": {} });
    let (status, done) = call(lab, Method::POST, "api/v1/commands", &ana_token, Some(body)).await;
    assert_eq!(status, 200, "{done}");
    assert!(done.contains("Request cancelled."), "{done}");
    assert!(house.upstream.lock().unwrap().series.is_none());
    let (_, list) = page(lab, "media/requests", &ana).await;
    assert!(!list.contains("A Series"), "{list}");

    // The form as the shell sends it: the values chosen, in one text.
    let place = json!({ "kind": "media_wanted", "source": "asks", "item": "tv-1399" });
    let (_, screen) = open(lab, &ana_token, place).await;
    let blocks = screen["blocks"].as_array().unwrap();
    let form = blocks.iter().find(|block| block["type"] == "form").unwrap();
    assert_eq!(form["fields"][0]["kind"]["type"], "many");
    assert_eq!(form["fields"][0]["value"], "2,3,4");
    let send = async |seasons: &str| {
        let body = json!({ "command": form["command"], "fields": { "seasons": seasons } });
        call(lab, Method::POST, "api/v1/commands", &ana_token, Some(body)).await
    };
    let (status, none) = send("").await;
    assert_eq!(status, 400, "{none}");
    assert!(none.contains("choose at least one season"), "{none}");
    let (status, done) = send("3").await;
    assert_eq!(status, 200, "{done}");
    let reached = house.upstream.lock().unwrap().series.clone().unwrap();
    assert_eq!(reached["seasons"], json!([{ "seasonNumber": 3 }]));
}

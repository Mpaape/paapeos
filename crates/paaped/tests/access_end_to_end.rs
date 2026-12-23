//! Who reaches each service and app, end to end (ADR 49): the real
//! `paaped` binary, two people with a private app each and one media
//! server they share, everything set from Settings over HTTP; the
//! configuration file is never edited.
//!
//! What somebody is not granted is in no page, answer, search, MCP tool,
//! event or notification of theirs, and its id answers as one that never
//! existed. A program has what its person has, an agent only where the rule
//! says so, and a grant taken away ends what was already playing.

mod support;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use paapeos_core::api::apps::InstallRequest;
use reqwest::Method;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::house::{
    act, act_as, ask_to_sign_in, browser_of, call, collect, device_of, get_as, hidden, mcp, page,
    version,
};
use support::{eventually, toml_string, Lab, LabOptions, TempDir, OPERATOR_TOKEN, VIEWER_TOKEN};

/// Ana's service. Its installed app is `diary-ana-app`.
const DIARY: &str = "diary-ana";
/// Bo's service. Its installed app is `notes-bo-app`.
const NOTES: &str = "notes-bo";
/// The media server of the house.
const CINEMA: &str = "cinema";
/// An id nothing has.
const ABSENT: &str = "absent-zz";
/// More than any buffer between the server and a player holds.
const FILM_BYTES: u64 = 512 << 20;

// ------------------------------------------------------------ the products

/// The services that answer `503`, by the first part of their path.
type Down = Arc<Mutex<BTreeSet<String>>>;

/// Two web apps and a Plex server, each under a path of its own.
async fn products(State(down): State<Down>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_start_matches('/');
    let (product, rest) = path.split_once('/').unwrap_or((path, ""));
    if down.lock().unwrap().contains(product) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    if product != CINEMA {
        return "It answers.".into_response();
    }
    let answer = match rest {
        "library/sections" => json!({ "Directory": [
            { "key": "1", "title": "Films", "type": "movie" }
        ]}),
        "library/sections/1/all" => json!({ "totalSize": 1, "Metadata": [
            { "ratingKey": "2", "title": "A Film" }
        ]}),
        "library/metadata/2" => json!({ "Metadata": [{
            "ratingKey": "2", "librarySectionID": 1, "type": "movie",
            "Media": [{ "container": "mkv", "Part": [
                { "key": "/library/parts/3/file.mkv", "size": FILM_BYTES }
            ]}]
        }]}),
        "library/parts/3/file.mkv" => return film(&headers),
        _ => json!({ "size": 0 }),
    };
    axum::Json(json!({ "MediaContainer": answer })).into_response()
}

/// The range of the film a reader asks for: zeros.
fn film(headers: &HeaderMap) -> Response {
    let range = headers[header::RANGE].to_str().unwrap();
    let (start, end) = range
        .strip_prefix("bytes=")
        .and_then(|range| range.split_once('-'))
        .expect("a range");
    let length = end.parse::<usize>().unwrap() - start.parse::<usize>().unwrap() + 1;
    (
        StatusCode::PARTIAL_CONTENT,
        [(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{FILM_BYTES}"),
        )],
        vec![0_u8; length],
    )
        .into_response()
}

/// An installed app with a search, that finds one thing named after it.
async fn searched(State(id): State<&'static str>, uri: Uri) -> Response {
    match uri.path() {
        "/.well-known/paapeos/manifest" => {
            let manifest = format!(
                "manifest_version = 1\n[app]\nid = \"{id}\"\nversion = \"1.0.0\"\n\
                 name = \"{id}\"\nsection = \"family\"\nicon = \"book\"\n\
                 levels = [\"shortcut\", \"search\"]\n\
                 [entry]\nkind = \"http\"\nprotocol = \"paapeos-app/1\"\n\
                 [search]\nkinds = [\"page\"]\n"
            );
            let manifest = paapeos_core::apps::Manifest::from_toml(&manifest).unwrap();
            axum::Json(manifest).into_response()
        }
        "/paapeos/v1/search" => axum::Json(json!({
            "results": [{ "kind": "page", "title": format!("a page of {id}") }]
        }))
        .into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Serves `router` on the loopback interface; its `host:port`.
async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move { axum::serve(listener, router).await });
    address
}

async fn fake_products() -> (String, Down) {
    let down = Down::default();
    let router = axum::Router::new()
        .fallback(products)
        .with_state(down.clone());
    (serve(router).await, down)
}

// --------------------------------------------------------------- the house

/// A server whose services, people and grants were all made from Settings.
struct House {
    lab: Lab,
    /// The address of the products.
    upstream: String,
    down: Down,
    /// The configuration file as it was written.
    config: String,
    /// A device of each person.
    ana: String,
    bo: String,
    _secrets: TempDir,
}

/// Runs an action of Settings that must succeed.
async fn set(lab: &Lab, id: &str, mut arguments: Value) {
    arguments["version"] = version(lab).await.into();
    let (status, answer) = act(lab, id, arguments).await;
    assert_eq!(status, 200, "{id}: {answer}\n{}", lab.server_log());
}

async fn grant(lab: &Lab, kind: &str, id: &str, person: &str, may: &str) {
    let grant = json!({ "kind": kind, "id": id, "person": person, "may": may });
    set(lab, "access_set", grant).await;
}

impl House {
    /// Ana and bo, added with `role` and let in from Settings.
    async fn start(tag: &str, role: &str) -> House {
        let (upstream, down) = fake_products().await;
        let mut apps = Vec::new();
        for id in ["diary-ana-app", "notes-bo-app"] {
            let router = axum::Router::new().fallback(searched).with_state(id);
            apps.push(serve(router).await);
        }
        let secrets = TempDir::new("access-secrets");
        let token_file = secrets.path().join("cinema.token");
        std::fs::write(&token_file, "a-token-of-the-media-server").unwrap();
        let lab = Lab::start_with(
            tag,
            LabOptions {
                extra: format!(
                    "[settings]\nfiles_dir = {files}\nagents = [\"helper\"]\n\n\
                     [app_platform]\nenabled = true\nallowed_hosts = [\"{}\", \"{}\"]\n\n\
                     [[sections]]\nid = \"family\"\nicon = \"book\"\norder = 35\n\
                     audience = \"member\"\n\
                     names = {{ en = \"Family\", es = \"Familia\", pt = \"Família\" }}\n",
                    apps[0],
                    apps[1],
                    files = toml_string(&secrets.path().display().to_string()),
                ),
                history: true,
                ..LabOptions::default()
            },
        )
        .await;
        let config = std::fs::read_to_string(lab.dir.path().join("config.toml")).unwrap();

        for (id, adapter) in [(DIARY, "web"), (NOTES, "web"), (CINEMA, "plex")] {
            let mut service = json!({
                "id": id, "adapter": adapter, "category": "family",
                "url": format!("http://{upstream}/{id}"),
            });
            if adapter == "plex" {
                service["token_file"] = token_file.display().to_string().into();
            }
            set(&lab, "settings_service_set", service).await;
        }
        for name in ["ana", "bo"] {
            set(&lab, "people_add", json!({ "name": name, "role": role })).await;
        }
        let ana = device_of(&lab, "ana").await;
        let bo = device_of(&lab, "bo").await;

        // Whatever was added is nobody else's until it is granted.
        for token in [&ana, &bo] {
            let (status, services) = get_as(&lab, "api/v1/services", token).await;
            assert_eq!(status, 200, "{services}");
            for id in [DIARY, NOTES, CINEMA] {
                assert!(!services.contains(id), "{services}");
            }
        }
        grant(&lab, "service", DIARY, "ana", "read").await;
        grant(&lab, "service", NOTES, "bo", "read").await;
        set(
            &lab,
            "access_set",
            json!({ "kind": "service", "id": CINEMA, "household": true, "may": "read" }),
        )
        .await;

        set(&lab, "settings_interface_set", json!({ "shell": true })).await;

        // An installed app is its section's until a rule says whose it is.
        for (host, id, owner, other) in [
            (&apps[0], "diary-ana-app", "ana", "bo"),
            (&apps[1], "notes-bo-app", "bo", "ana"),
        ] {
            let request = InstallRequest {
                endpoint: Some(format!("http://{host}")),
                ..InstallRequest::default()
            };
            lab.operator.install_app(&request).await.unwrap();
            grant(&lab, "app", id, owner, "read").await;
            for person in [other, "viewer"] {
                grant(&lab, "app", id, person, "none").await;
            }
        }
        House {
            lab,
            upstream,
            down,
            config,
            ana,
            bo,
            _secrets: secrets,
        }
    }

    /// The configuration file is as it was written.
    fn unedited(&self) {
        let now = std::fs::read_to_string(self.lab.dir.path().join("config.toml")).unwrap();
        assert_eq!(now, self.config);
    }
}

/// Opens the place `target` as a front end does: its status and screen.
async fn open(lab: &Lab, token: &str, target: Value) -> (u16, String) {
    call(lab, Method::POST, "api/v1/ui/open", token, Some(target)).await
}

/// The media servers `token` may browse.
async fn catalog(lab: &Lab, token: &str) -> Vec<String> {
    let (status, body) = get_as(lab, "api/v1/media/catalog", token).await;
    assert_eq!(status, 200, "{body}");
    let body: Value = serde_json::from_str(&body).unwrap();
    body["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|source| source["id"].as_str().unwrap().to_string())
        .collect()
}

/// Asks to play the film: the status and the ticket.
async fn play(lab: &Lab, token: &str) -> (u16, Value) {
    let path = format!("api/v1/media/catalog/{CINEMA}/play");
    let film = json!({ "library": "1", "item": "2" });
    let (status, body) = call(lab, Method::POST, &path, token, Some(film)).await;
    (
        status,
        serde_json::from_str(&body).unwrap_or(Value::String(body)),
    )
}

/// The stream of a ticket, opened, with its first bytes read.
async fn playing(lab: &Lab, token: &str) -> reqwest::Response {
    let (status, ticket) = play(lab, token).await;
    assert_eq!(status, 200, "{ticket}");
    let mut stream = reqwest::Client::new()
        .get(format!("{}{}", lab.url(), ticket["path"].as_str().unwrap()))
        .header(header::COOKIE, ticket["cookie"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status().as_u16(), 200);
    assert!(!stream.chunk().await.unwrap().unwrap().is_empty());
    stream
}

// --------------------------------------------------------------- the tests

/// What each person is shown, walked as `role`.
async fn each_sees_their_own(tag: &str, role: &str) {
    let house = House::start(tag, role).await;
    let lab = &house.lab;
    let viewer = role == "viewer";
    for (token, own, other) in [(&house.ana, DIARY, NOTES), (&house.bo, NOTES, DIARY)] {
        // The home screen, the services, the apps.
        for path in ["shell", "api/v1/services", "api/v1/apps"] {
            let (status, body) = get_as(lab, path, token).await;
            assert_eq!(status, 200, "{path}: {body}");
            assert!(body.contains(own), "{path}, {own}: {body}");
            assert!(body.contains(CINEMA), "{path}, {own}: {body}");
            assert!(!body.contains(other), "{path}, {own}: {body}");
        }
        // The search of the installed apps.
        let (status, found) = get_as(lab, "api/v1/apps/search?q=page", token).await;
        assert_eq!(status, 200, "{found}");
        assert!(found.contains(&format!("a page of {own}-app")), "{found}");
        assert!(!found.contains(other), "{found}");
        assert_eq!(catalog(lab, token).await, [CINEMA]);

        // The screens a front end opens, and MCP: the lab's are for viewers.
        for module in ["services", "apps", "media"] {
            let target = json!({ "kind": "module", "module": module });
            let (status, screen) = open(lab, token, target).await;
            assert_eq!(status, if viewer { 200 } else { 403 }, "{module}: {screen}");
            assert!(!screen.contains(other), "{module}: {screen}");
            let shows = if module == "media" { "Films" } else { own };
            assert_eq!(screen.contains(shows), viewer, "{module}: {screen}");

            let tool = json!({ "name": module, "arguments": {} });
            let (_, answer) = mcp(lab, token, "tools/call", tool).await;
            assert!(!answer.contains(other), "{module}: {answer}");
            assert_eq!(answer.contains(shows), viewer, "{module}: {answer}");
        }

        // The other's id answers as one that was never there.
        let message = |id: &str| json!({ "inbox": id, "conversation": "c" });
        for (method, path, body) in [
            (Method::GET, "api/v1/history/{id}", None),
            (Method::GET, "api/v1/media/catalog/{id}/1", None),
            (
                Method::POST,
                "api/v1/media/catalog/{id}/play",
                Some(json!({ "library": "1", "item": "2" })),
            ),
            (
                Method::POST,
                "api/v1/media/requests/{id}",
                Some(json!({ "id": 5, "kind": "movie", "confirm": true })),
            ),
        ] {
            let ask = |id: &str| {
                let path = path.replace("{id}", id);
                let (method, body) = (method.clone(), body.clone());
                async move { call(lab, method, &path, token, body).await }
            };
            let (status, hidden) = ask(other).await;
            let (absent_status, absent) = ask(ABSENT).await;
            assert_eq!(status, absent_status, "{path}: {hidden}");
            assert_eq!(hidden.replace(other, ABSENT), absent, "{path}");
            assert!(matches!(status, 403 | 404), "{path}: {status} {hidden}");
        }
        if viewer {
            let history = format!("api/v1/history/{other}");
            assert_eq!(get_as(lab, &history, token).await.0, 404);
            let history = format!("api/v1/history/{own}");
            assert_eq!(get_as(lab, &history, token).await.0, 200);
        }
        let (status, hidden) = act_as(lab, "messages_read", token, message(other), false).await;
        let (absent_status, absent) =
            act_as(lab, "messages_read", token, message(ABSENT), false).await;
        assert!(status >= 400, "{hidden}");
        assert_eq!(status, absent_status, "{hidden}");
        assert_eq!(hidden["error"]["kind"], absent["error"]["kind"], "{hidden}");
        assert_eq!(
            hidden.to_string().replace(other, ABSENT),
            absent.to_string()
        );
    }

    // What one arranges is not the other's.
    let prefs = "api/v1/shell/prefs";
    let theme = json!({ "theme": "cyberpunk" });
    let (status, saved) = call(lab, Method::PUT, prefs, &house.ana, Some(theme)).await;
    assert_eq!(status, 200, "{saved}");
    assert!(get_as(lab, prefs, &house.ana).await.1.contains("cyberpunk"));
    let (status, theirs) = get_as(lab, prefs, &house.bo).await;
    assert_eq!(status, 200, "{theirs}");
    assert!(!theirs.contains("cyberpunk"), "{theirs}");
    house.unedited();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_members_see_their_own_app_and_the_media_they_share() {
    each_sees_their_own("access-members", "member").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_viewers_see_their_own_app_and_the_media_they_share() {
    each_sees_their_own("access-viewers", "viewer").await;
}

/// The events a stream sends until one of them is about `subject` as
/// `health`, that one included.
async fn told_until(stream: &mut reqwest::Response, subject: &str, health: &str) -> String {
    let wanted = (
        format!("\"subject\":\"{subject}\""),
        format!("\"to\":\"{health}\""),
    );
    let mut told = String::new();
    tokio::time::timeout(Duration::from_secs(45), async {
        while !told
            .lines()
            .any(|line| line.contains(&wanted.0) && line.contains(&wanted.1))
        {
            let chunk = stream.chunk().await.unwrap().expect("the stream goes on");
            told.push_str(&String::from_utf8_lossy(&chunk));
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never told of {subject} {health}: {told}"));
    told
}

/// The events as `token` is told of them from now on.
async fn events_of(lab: &Lab, token: &str) -> reqwest::Response {
    let stream = reqwest::Client::new()
        .get(format!("{}/api/v1/events/stream", lab.url()))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status().as_u16(), 200);
    stream
}

/// Waits for a sample of health taken since the last change of settings.
async fn sampled(lab: &Lab) {
    let samples = || async {
        let path = format!("api/v1/history/{CINEMA}");
        let (status, body) = get_as(lab, &path, OPERATOR_TOKEN).await;
        assert_eq!(status, 200, "{body}");
        body.matches("\"up\"").count()
    };
    let before = samples().await;
    eventually("a sample of health", Duration::from_secs(30), || async {
        (samples().await > before).then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_service_that_fails_is_told_only_to_whom_it_is_granted() {
    // The health of services is told to viewers, not to members.
    let house = House::start("access-health", "viewer").await;
    let lab = &house.lab;
    let path = "api/v1/notifications/subscriptions";
    for token in [&house.ana, &house.bo] {
        let topics = json!({ "topics": ["health"] });
        let (status, body) = call(lab, Method::PUT, path, token, Some(topics)).await;
        assert_eq!(status, 200, "{body}");
    }
    let mut streams = Vec::new();
    for token in [VIEWER_TOKEN, house.ana.as_str(), house.bo.as_str()] {
        streams.push(events_of(lab, token).await);
    }
    // It is where the changes are counted from.
    sampled(lab).await;

    for id in [NOTES, CINEMA] {
        house.down.lock().unwrap().insert(id.to_string());
    }
    let bo = &house.bo;
    let told = eventually("bo is told of both", Duration::from_secs(40), || async {
        let (_, notes) = get_as(lab, "api/v1/notifications", bo).await;
        (notes.contains(NOTES) && notes.contains(CINEMA)).then_some(notes)
    })
    .await;
    assert!(!told.contains(DIARY), "{told}");
    // Both came of one sample, or of two in a row; a third is after them.
    house.down.lock().unwrap().clear();
    for (stream, names) in streams.iter_mut().zip([false, false, true]) {
        let told = told_until(stream, CINEMA, "up").await;
        assert_eq!(told.contains(NOTES), names, "{told}");
    }
    let ana = &house.ana;
    let notes = eventually("ana is told", Duration::from_secs(10), || async {
        let (_, notes) = get_as(lab, "api/v1/notifications", ana).await;
        notes.contains(CINEMA).then_some(notes)
    })
    .await;
    assert!(!notes.contains(NOTES), "{notes}");
    for token in [VIEWER_TOKEN, ana.as_str()] {
        let (status, events) = get_as(lab, "api/v1/events?limit=500", token).await;
        assert_eq!(status, 200, "{events}");
        assert!(events.contains(CINEMA), "{events}");
        assert!(!events.contains(NOTES), "{events}");
    }
    house.unedited();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_that_is_open_follows_a_rule_that_is_saved() {
    let house = House::start("access-stream", "viewer").await;
    let lab = &house.lab;
    grant(lab, "service", NOTES, "ana", "read").await;
    let mut anas = events_of(lab, &house.ana).await;
    let mut bos = events_of(lab, &house.bo).await;
    sampled(lab).await;
    let fail = |ids: &[&str]| {
        let mut down = house.down.lock().unwrap();
        *down = ids.iter().map(ToString::to_string).collect();
    };
    fail(&[NOTES]);
    told_until(&mut bos, NOTES, "down").await;
    fail(&[]);
    told_until(&mut bos, NOTES, "up").await;

    grant(lab, "service", NOTES, "bo", "none").await;
    sampled(lab).await;
    fail(&[NOTES, CINEMA]);
    // Ana, who still has it, says when it was told that it failed again: the
    // return of the other comes after that.
    told_until(&mut anas, NOTES, "up").await;
    told_until(&mut anas, NOTES, "down").await;
    let mut told = told_until(&mut bos, CINEMA, "down").await;
    fail(&[]);
    told += &told_until(&mut bos, CINEMA, "up").await;
    assert!(!told.contains(NOTES), "{told}");
    house.unedited();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_sees_its_owners_app_only_where_the_rule_says_agents() {
    let house = House::start("access-agent", "viewer").await;
    let lab = &house.lab;
    let agent = json!({ "name": "bo-helper", "kind": "agent", "role": "viewer" });
    let path = "api/v1/credentials";
    let (status, issued) = call(lab, Method::POST, path, &house.bo, Some(agent)).await;
    assert_eq!(status, 201, "{issued}");
    let issued: Value = serde_json::from_str(&issued).unwrap();
    let agent = issued["token"].as_str().unwrap();

    let address = format!("{}/{NOTES}", house.upstream);
    for allowed in [false, true] {
        if allowed {
            let rule = json!({ "kind": "service", "id": NOTES, "agents": true });
            set(lab, "access_set", rule).await;
        }
        for path in ["api/v1/context", "api/v1/context?detail=full"] {
            let (status, context) = get_as(lab, path, agent).await;
            assert_eq!(status, 200, "{context}");
            assert_eq!(context.contains(NOTES), allowed, "{path}: {context}");
            assert_eq!(context.contains(&address), allowed, "{path}: {context}");
            assert!(!context.contains(DIARY), "{path}: {context}");
        }
        let (_, services) = get_as(lab, "api/v1/services", agent).await;
        assert_eq!(services.contains(NOTES), allowed, "{services}");
        let tool = json!({ "name": "services", "arguments": {} });
        let (_, services) = mcp(lab, agent, "tools/call", tool).await;
        assert_eq!(services.contains(NOTES), allowed, "{services}");
        assert!(!services.contains(DIARY), "{services}");
    }
    house.unedited();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_program_that_changes_settings_neither_touches_nor_reads_what_is_hidden() {
    let house = House::start("access-helper", "viewer").await;
    let lab = &house.lab;
    let agent = json!({ "name": "helper", "kind": "agent", "role": "operator" });
    let path = "api/v1/credentials";
    let (status, issued) = call(lab, Method::POST, path, OPERATOR_TOKEN, Some(agent)).await;
    assert_eq!(status, 201, "{issued}");
    let issued: Value = serde_json::from_str(&issued).unwrap();
    let agent = issued["token"].as_str().unwrap();

    // Hidden or never there: one answer, and nothing happens.
    let now = version(lab).await;
    let app = "diary-ana-app";
    for (action, id, arguments) in [
        ("app_remove", app, json!({ "id": app })),
        ("app_disable", app, json!({ "id": app })),
        (
            "settings_service_remove",
            DIARY,
            json!({ "id": DIARY, "version": now }),
        ),
        (
            "access_set",
            app,
            json!({ "kind": "app", "id": app, "agents": true, "version": now }),
        ),
    ] {
        let absent: Value =
            serde_json::from_str(&arguments.to_string().replace(id, ABSENT)).unwrap();
        let (status, hidden) = act_as(lab, action, agent, arguments, false).await;
        let (absent_status, absent) = act_as(lab, action, agent, absent, false).await;
        assert_eq!((status, absent_status), (404, 404), "{action}: {hidden}");
        for said in ["kind", "message", "needs", "hint"] {
            let hidden = hidden[said].to_string().replace(id, ABSENT);
            assert_eq!(hidden, absent[said].to_string(), "{action}");
        }
    }
    let path = format!("api/v1/apps/installed/{app}");
    let (status, answer) = call(lab, Method::DELETE, &path, agent, None).await;
    assert_eq!(status, 404, "{answer}");
    let (status, still) = get_as(lab, &path, &house.ana).await;
    assert_eq!(status, 200, "{still}");
    assert_eq!(version(lab).await, now);

    // The rule it makes for a service of ana's is read by an operator in
    // person; the program reads that a rule changed, and that it did it.
    let atlas = json!({
        "id": "atlas", "adapter": "web", "url": format!("http://{}/atlas", house.upstream),
        "private_to": "ana", "version": now,
    });
    for dry_run in [true, false] {
        let (status, answer) =
            act_as(lab, "settings_service_set", agent, atlas.clone(), dry_run).await;
        assert_eq!(status, 200, "{answer}");
        let answer = answer.to_string();
        assert!(answer.contains("\"key\":\"access\""), "{answer}");
        assert!(!answer.contains("access.services"), "{answer}");
    }
    let rule = "access.services.atlas: ";
    let (_, whole) = get_as(lab, "api/v1/audit?actor=helper", OPERATOR_TOKEN).await;
    assert!(whole.contains(rule) && whole.contains("ana"), "{whole}");
    let (status, own) = get_as(lab, "api/v1/audit?limit=1000", agent).await;
    assert_eq!(status, 200, "{own}");
    assert!(own.contains("\"target\":\"access\""), "{own}");
    assert!(!own.contains("access."), "{own}");
    house.unedited();
}

/// Lets a program in as `<person>/tv`, the way the person does it: from
/// their own browser, on the page that shows the code.
async fn television(lab: &Lab, person: &str) -> String {
    let cookie = browser_of(lab, person).await;
    let (device_code, code) = ask_to_sign_in(lab).await;
    let (status, asking) = page(lab, &format!("device?code={code}"), &cookie).await;
    assert_eq!(status, 200, "{asking}");
    let csrf = hidden(&asking, "csrf").expect("the form that approves");
    let approved = reqwest::Client::new()
        .post(format!("{}/device", lab.url()))
        .header(header::COOKIE, &cookie)
        .header(header::ORIGIN, lab.url())
        .form(&[
            ("code", code.as_str()),
            ("role", "member"),
            ("name", "tv"),
            ("decision", "approve"),
            ("csrf", &csrf),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status().as_u16(), 200);
    let (status, credential) = collect(lab, &device_code).await;
    assert_eq!(status, 200, "{credential}");
    assert_eq!(credential["name"], format!("{person}/tv"));
    credential["access_token"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_television_plays_what_its_person_is_granted_until_it_is_taken_away() {
    let house = House::start("access-tv", "member").await;
    let lab = &house.lab;
    let (ana, bo) = (television(lab, "ana").await, television(lab, "bo").await);
    for token in [&ana, &bo] {
        assert_eq!(catalog(lab, token).await, [CINEMA]);
        let items = format!("api/v1/media/catalog/{CINEMA}/1");
        let (status, items) = get_as(lab, &items, token).await;
        assert_eq!(status, 200, "{items}");
        assert!(items.contains("A Film"), "{items}");
    }
    let mut film = playing(lab, &ana).await;
    let (status, ticket) = play(lab, &bo).await;
    assert_eq!(status, 200, "{ticket}");

    // ---- Changes that are not about it: both go on.
    for theme in ["cyberpunk", "auto"] {
        set(lab, "settings_interface_set", json!({ "theme": theme })).await;
        let part = reqwest::Client::new()
            .get(format!("{}{}", lab.url(), ticket["path"].as_str().unwrap()))
            .header(header::COOKIE, ticket["cookie"].as_str().unwrap())
            .header(header::RANGE, "bytes=1000-1999")
            .send()
            .await
            .unwrap();
        assert_eq!(part.status().as_u16(), 206);
        assert_eq!(part.bytes().await.unwrap().len(), 1000);
    }
    // Past anything that was sent before the changes.
    let mut read = 0;
    while read < FILM_BYTES / 8 {
        let bytes = film.chunk().await.unwrap().expect("the film goes on");
        read += bytes.len() as u64;
    }

    // ---- Taken from ana alone.
    let granted = version(lab).await;
    grant(lab, "service", CINEMA, "ana", "none").await;
    assert_eq!(catalog(lab, &ana).await, Vec::<String>::new());
    assert_eq!(play(lab, &ana).await.0, 404);
    let ended = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            match film.chunk().await {
                Ok(Some(bytes)) => read += bytes.len() as u64,
                Ok(None) => break false,
                Err(_) => break true,
            }
        }
    })
    .await
    .expect("the stream ends");
    assert!(ended && read < FILM_BYTES, "cut short: {ended}, {read}");
    assert_eq!(catalog(lab, &bo).await, [CINEMA]);
    drop(playing(lab, &bo).await);
    for path in ["api/v1/settings", "settings/services"] {
        let (status, settings) = get_as(lab, path, OPERATOR_TOKEN).await;
        assert_eq!(status, 200, "{settings}");
        assert!(settings.contains(CINEMA), "{path}: {settings}");
    }

    // ---- Given back from History.
    set(lab, "settings_restore", json!({ "to": granted })).await;
    assert_eq!(catalog(lab, &ana).await, [CINEMA]);
    drop(playing(lab, &ana).await);
    house.unedited();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_rules_a_viewer_is_answered_the_same_after_an_unrelated_change() {
    let (upstream, _) = fake_products().await;
    let secrets = TempDir::new("access-none-secrets");
    let token_file = secrets.path().join("cinema.token");
    std::fs::write(&token_file, "a-token-of-the-media-server").unwrap();
    let lab = Lab::start_with(
        "access-none",
        LabOptions {
            extra: format!(
                "[[services]]\nid = \"wiki\"\nadapter = \"web\"\ncategory = \"apps\"\n\
                 url = \"http://{upstream}/wiki\"\n\n\
                 [[services]]\nid = \"{CINEMA}\"\nadapter = \"plex\"\n\
                 url = \"http://{upstream}/{CINEMA}\"\ntoken_file = {token}\n\n\
                 [[apps]]\nname = \"Recipes\"\nurl = \"http://{upstream}/recipes\"\n",
                token = toml_string(&token_file.display().to_string()),
            ),
            ..LabOptions::default()
        },
    )
    .await;
    set(&lab, "settings_interface_set", json!({ "shell": true })).await;
    let answers = || async {
        let mut answers = Vec::new();
        for path in [
            "shell",
            "services",
            "apps",
            "api/v1/services",
            "api/v1/apps",
            "api/v1/media",
            "api/v1/media/catalog",
            "api/v1/sections",
            "api/v1/ui/services",
            "api/v1/ui/apps",
            "api/v1/ui/media",
            "api/v1/infra/topology",
        ] {
            let (status, body) = get_as(&lab, path, VIEWER_TOKEN).await;
            assert_eq!(status, 200, "{path}: {body}");
            answers.push((path, body));
        }
        let tool = json!({ "name": "services", "arguments": {} });
        answers.push(("mcp", mcp(&lab, VIEWER_TOKEN, "tools/call", tool).await.1));
        answers
    };
    let before = answers().await;
    for named in ["wiki", CINEMA] {
        assert!(before[3].1.contains(named), "{}", before[3].1);
    }
    let same = |after: Vec<(&str, String)>, what: &str| {
        for ((path, before), (_, after)) in before.iter().zip(after) {
            let at = before
                .bytes()
                .zip(after.bytes())
                .take_while(|(before, after)| before == after)
                .count();
            let around = |text: &str| {
                let part = text.bytes().skip(at.saturating_sub(80)).take(400);
                String::from_utf8_lossy(&part.collect::<Vec<u8>>()).into_owned()
            };
            assert!(
                *before == after,
                "{path}, after {what}, from byte {at}: {} / {}",
                around(before),
                around(&after),
            );
        }
    };
    set(
        &lab,
        "people_add",
        json!({ "name": "ana", "role": "member" }),
    )
    .await;
    same(answers().await, "a person was added");
    // Nor by the first rule there is: a service added is its adder's alone.
    let service = json!({
        "id": NOTES, "adapter": "web", "url": format!("http://{upstream}/{NOTES}"),
    });
    set(&lab, "settings_service_set", service).await;
    let (_, services) = get_as(&lab, "api/v1/services", OPERATOR_TOKEN).await;
    assert!(services.contains(NOTES), "{services}");
    same(answers().await, "a private service was added");
}

// ------------------------------------------- what a rule lets a person do

/// A Home Assistant with a light and a lock, and a media server under
/// `/cinema` and `/annex`: the calls that change something, as they came.
async fn house_and_media(
    State(asked): State<Arc<Mutex<Vec<String>>>>,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let path = uri.path();
    if let Some(service) = path.strip_prefix("/api/services/") {
        asked.lock().unwrap().push(service.to_string());
        return axum::Json(json!([])).into_response();
    }
    match path {
        "/api/states" => axum::Json(json!([
            { "entity_id": "light.kitchen", "state": "off",
              "attributes": { "friendly_name": "Kitchen light" } },
            { "entity_id": "lock.front_door", "state": "locked",
              "attributes": { "friendly_name": "Front door" } }
        ]))
        .into_response(),
        "/api/template" => json!({
            "areas": ["Kitchen"],
            "entities": [["light.kitchen", "Kitchen", "d1"], ["lock.front_door", "Kitchen", "d2"]]
        })
        .to_string()
        .into_response(),
        _ => {
            let uri = path.replacen("/annex", "/cinema", 1).parse().unwrap();
            products(State(Down::default()), uri, headers).await
        }
    }
}

/// The calls the screen `body` offers with a button or a form.
fn offered(body: &str) -> Vec<Value> {
    fn walk(value: &Value, found: &mut Vec<Value>) {
        match value {
            Value::Object(fields) => {
                if let Some(command) = fields.get("command").filter(|one| one.is_object()) {
                    found.push(command.clone());
                }
                fields.values().for_each(|value| walk(value, found));
            }
            Value::Array(values) => values.iter().for_each(|value| walk(value, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    walk(&serde_json::from_str(body).unwrap(), &mut found);
    found
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_granted_to_operate_one_service_acts_there_and_nowhere_else() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let router = axum::Router::new()
        .fallback(house_and_media)
        .with_state(asked.clone());
    let upstream = serve(router).await;
    let secrets = TempDir::new("access-acts-secrets");
    let token_file = secrets.path().join("token");
    std::fs::write(&token_file, "a-token-of-the-house").unwrap();
    let token = toml_string(&token_file.display().to_string());
    let lab = Lab::start_with(
        "access-acts",
        LabOptions {
            extra: format!(
                "[[services]]\nid = \"house\"\nadapter = \"home-assistant\"\n\
                 url = \"http://{upstream}\"\ntoken_file = {token}\n\n\
                 [[services]]\nid = \"{CINEMA}\"\nadapter = \"plex\"\n\
                 url = \"http://{upstream}/{CINEMA}\"\ntoken_file = {token}\n\n\
                 [[services]]\nid = \"annex\"\nadapter = \"plex\"\n\
                 url = \"http://{upstream}/annex\"\ntoken_file = {token}\n\n\
                 [home]\nallow = [\"light.*\", \"lock.front_door\"]\n\n\
                 [[sections]]\nid = \"home\"\nicon = \"home\"\norder = 15\n\
                 audience = \"member\"\n\
                 names = {{ en = \"Home\", es = \"Casa\", pt = \"Casa\" }}\n\n\
                 [access.services.house]\n[access.services.{CINEMA}]\n\
                 [access.services.annex]\n",
            ),
            ..LabOptions::default()
        },
    )
    .await;
    for name in ["ana", "bo", "cy"] {
        let person = json!({ "name": name, "role": "member" });
        set(&lab, "people_add", person).await;
    }
    for (service, person, may) in [
        ("house", "ana", "operate"),
        ("house", "bo", "read"),
        (CINEMA, "ana", "operate"),
        (CINEMA, "bo", "read"),
        ("annex", "ana", "read"),
    ] {
        grant(&lab, "service", service, person, may).await;
    }
    // In their browsers: signed in as themselves.
    let (ana, bo) = (browser_of(&lab, "ana").await, browser_of(&lab, "bo").await);
    let cy = browser_of(&lab, "cy").await;
    let send = |cookie: &str, path: &str, body: Value| {
        let (cookie, path) = (cookie.to_string(), path.to_string());
        let lab = &lab;
        async move {
            let (_, home) = page(lab, "account", &cookie).await;
            let csrf = hidden(&home, "csrf").expect("a form of the page");
            let response = reqwest::Client::new()
                .post(format!("{}/{path}", lab.url()))
                .header(header::COOKIE, cookie)
                .header(header::ORIGIN, lab.url())
                .header("x-csrf-token", csrf)
                .json(&body)
                .send()
                .await
                .unwrap();
            (response.status().as_u16(), response.text().await.unwrap())
        }
    };
    let run = |id: &str, arguments: Value, dry_run: bool| {
        (
            format!("api/v1/actions/{id}"),
            json!({ "arguments": arguments, "dry_run": dry_run }),
        )
    };
    let light = json!({ "device": "light.kitchen", "action": "on" });
    let lock = json!({ "device": "lock.front_door", "action": "off", "confirm": true });

    // The screen offers ana the light and not the lock; bo and cy nothing.
    let screen = |cookie: String| {
        let lab = &lab;
        async move { page(lab, "api/v1/home/ui", &cookie).await }
    };
    let (status, shown) = screen(ana.clone()).await;
    assert_eq!(status, 200, "{shown}\n{}", lab.server_log());
    let buttons = offered(&shown);
    assert_eq!(buttons.len(), 1, "{buttons:?} {shown}");
    assert!(buttons[0].to_string().contains("light.kitchen"));
    let (status, shown) = screen(bo.clone()).await;
    assert_eq!(status, 200, "{shown}");
    assert!(shown.contains("Kitchen light"), "{shown}");
    assert_eq!(offered(&shown), Vec::<Value>::new());
    assert!(!screen(cy.clone()).await.1.contains("Kitchen light"));

    // Its own button, the API of the home, and the catalogue.
    let command = json!({ "command": buttons[0] });
    let (path, body) = run("home_act", light.clone(), false);
    let ways = [
        ("api/v1/commands".to_string(), command),
        ("api/v1/home/actions".to_string(), light.clone()),
        (path, body),
    ];
    for (path, body) in &ways {
        for other in [&bo, &cy] {
            let (status, answer) = send(other, path, body.clone()).await;
            assert_eq!(status, 403, "{path}: {answer}");
        }
        assert!(asked.lock().unwrap().is_empty());
        let (status, answer) = send(&ana, path, body.clone()).await;
        assert_eq!(status, 200, "{path}: {answer}");
        assert_eq!(
            asked.lock().unwrap().drain(..).collect::<Vec<_>>(),
            ["light/turn_on"]
        );
    }

    // A lock, a restart, the settings, a network service: refused.
    let restart = json!({ "source": "cluster", "scope": "web", "kind": "service", "name": "x" });
    let rule = json!({ "kind": "service", "id": "annex", "person": "ana", "may": "operate",
        "version": version(&lab).await });
    for (id, arguments, dry_run) in [
        ("home_act", lock.clone(), false),
        ("restart_workload", restart.clone(), false),
        ("restart_workload", restart, true),
        ("access_set", rule.clone(), false),
        ("access_set", rule, true),
        (
            "exposure_declare",
            json!({ "service": "annex", "reach": "house" }),
            false,
        ),
        ("networking_speedtest", json!({}), false),
    ] {
        let (path, body) = run(id, arguments, dry_run);
        let (status, answer) = send(&ana, &path, body).await;
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(status, 403, "{id}: {answer}");
        assert_eq!(answer["kind"], "forbidden", "{id}: {answer}");
    }
    let (_, answer) = send(&ana, "api/v1/home/actions", lock).await;
    assert!(
        answer.contains("only an operator may act on it"),
        "{answer}"
    );
    assert!(asked.lock().unwrap().is_empty());

    // Watching on a player: tried on the source she operates, not on the one
    // she reads, nor by who only reads it.
    let watch = |source: &str| json!({ "source": source, "item": "2", "player": "tv" });
    for (who, source, wanted) in [
        (&ana, CINEMA, 200),
        (&ana, "annex", 403),
        (&ana, ABSENT, 403),
        (&bo, CINEMA, 403),
        (&cy, CINEMA, 403),
    ] {
        let (path, body) = run("media_watch", watch(source), true);
        let (status, answer) = send(who, &path, body).await;
        assert_eq!(status, wanted, "{source}: {answer}");
        assert_eq!(
            answer.contains("\"would_run\":true"),
            wanted == 200,
            "{answer}"
        );
    }

    // No screen opens to her that does not open to who was granted nothing.
    for module in [
        "overview",
        "services",
        "apps",
        "media",
        "infra",
        "storage",
        "network",
        "networking",
        "security",
        "pool",
    ] {
        let target = json!({ "kind": "module", "module": module });
        let (hers, answer) = send(&ana, "api/v1/ui/open", target.clone()).await;
        let (nobodys, _) = send(&cy, "api/v1/ui/open", target).await;
        assert_eq!(hers, nobodys, "{module}: {answer}");
    }
    for path in [
        "api/v1/actions",
        "api/v1/audit",
        "api/v1/settings",
        "api/v1/infra",
    ] {
        let (status, answer) = page(&lab, path, &ana).await;
        assert_eq!(status, 403, "{path}: {answer}");
    }
}

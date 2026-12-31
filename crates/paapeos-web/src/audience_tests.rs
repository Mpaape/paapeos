//! Members and audiences (ADR 22) over HTTP: a member walks the whole route
//! catalog and reaches only the routes opened to members, so a new route
//! cannot leak to members by being forgotten; what those routes answer is
//! cut to the member's audience by the use cases.

use super::*;
use crate::routes::{catalog, Access};
use axum::body::Body;
use axum::http::Request;
use paapeos_app::apps::{Apps, AppsSettings};
use paapeos_app::{ActionLimit, Providers};
use paapeos_core::config::AppPlatform;
use paapeos_core::ports::ManualClock;
use paapeos_store::MemoryStore;
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

const OPERATOR: &str = "paapeos_operator-token-0123456789abcdef";
const VIEWER: &str = "paapeos_viewer-token-0123456789abcdef";
const MEMBER: &str = "paapeos_member-token-0123456789abcdef";
const LINK: &str = include_str!("../../paapeos-core/src/apps/manifest/fixtures/link.toml");

/// Every route a member may call. Opening a route to members means adding
/// it here, on purpose, with its use case cut to their audience.
const FOR_MEMBERS: &[(&str, &str)] = &[
    // The projects' pages (ADR 37): the use case shows them to a member
    // only through their declared section.
    ("GET", "/projects"),
    ("GET", "/projects/{service}/{owner}/{name}"),
    // Films and series (ADR 64): their use cases read the sources of the
    // member's view and no other.
    ("GET", "/media/titles"),
    ("GET", "/media/titles/{source}/{library}"),
    ("GET", "/media/title/{source}/{item}"),
    ("GET", "/media/requests"),
    ("GET", "/media/ask"),
    ("GET", "/media/ask/{source}/{item}"),
    // The places of a person's own conversation and decks, with their
    // buttons (ADR 32): their use cases show each person only theirs.
    ("GET", "/files/search"),
    ("GET", "/files/{source}"),
    ("GET", "/messages/{inbox}/thread"),
    ("GET", "/study/decks/{deck}"),
    ("GET", "/study/decks/{deck}/manage"),
    ("GET", "/study/decks/{deck}/cards/{card}"),
    ("GET", "/study/decks/{deck}/review"),
    ("GET", "/notifications"),
    ("GET", "/sections/{id}"),
    // A screen of an app's own (ADR 87): an app they do not see is not there.
    ("GET", "/apps/{id}/screens/{widget}"),
    // A user's own password (ADR 89): of nobody else, and never by a token.
    ("GET", "/password"),
    ("POST", "/password"),
    // And their own second factor (ADR 90), by the same rule.
    ("GET", "/second-factor"),
    ("POST", "/second-factor"),
    ("POST", "/logout"),
    ("GET", "/sessions"),
    // Whether this device answers requests (ADR 86): its holder's choice.
    ("POST", "/sessions/approves"),
    ("POST", "/sessions/revoke"),
    // A person's own programs (ADR 52): the use case shows and revokes
    // only theirs.
    ("GET", "/credentials"),
    ("POST", "/credentials"),
    ("POST", "/credentials/revoke"),
    ("GET", "/device"),
    ("POST", "/device"),
    // The buttons of the household's screens (ADR 31): the use case of
    // each action decides.
    ("POST", "/actions/command"),
    ("POST", "/api/v1/reports"),
    ("GET", "/api/v1/whoami"),
    // A person lets their own devices in (ADR 86): the use case shows and
    // answers only the requests that are theirs, and the caller's session is
    // asked for.
    ("GET", "/api/v1/device/requests"),
    ("GET", "/api/v1/device/requests/{id}"),
    ("POST", "/api/v1/device/requests/{id}"),
    ("POST", "/api/v1/device/approvals/{id}/undo"),
    ("POST", "/api/v1/device/offer"),
    ("DELETE", "/api/v1/device/offer"),
    ("POST", "/api/v1/device/approve"),
    ("POST", "/api/v1/device/lookup"),
    // An application that a rule grants them, opened on their own telephone.
    ("POST", "/api/v1/session/application"),
    ("GET", "/api/v1/sessions"),
    ("DELETE", "/api/v1/sessions/{id}"),
    ("GET", "/api/v1/credentials"),
    ("POST", "/api/v1/credentials"),
    ("DELETE", "/api/v1/credentials/{id}"),
    ("POST", "/api/v1/actions/{id}"),
    ("GET", "/api/v1/operations/{id}"),
    // What a rule of access grants them (ADR 49): their view holds nothing
    // else, so without a rule each of these is empty.
    ("GET", "/api/v1/apps"),
    ("GET", "/api/v1/media/requests/search"),
    ("GET", "/api/v1/media/requests"),
    ("GET", "/api/v1/media/search"),
    ("POST", "/api/v1/media/requests/{source}"),
    ("GET", "/api/v1/media/requests/{source}/title/{item}"),
    ("DELETE", "/api/v1/media/requests/{source}/{request}"),
    ("GET", "/api/v1/media/requests/{source}/picture/{item}"),
    ("GET", "/api/v1/media/catalog"),
    ("GET", "/api/v1/media/home"),
    ("GET", "/api/v1/media/catalog/{source}/titles/{library}"),
    ("GET", "/api/v1/media/catalog/{source}/title/{item}"),
    ("GET", "/api/v1/media/catalog/{source}/picture/{item}"),
    ("GET", "/api/v1/media/catalog/{source}/pictures"),
    ("GET", "/api/v1/media/catalog/{source}/{library}"),
    ("POST", "/api/v1/media/catalog/{source}/play"),
    ("GET", "/api/v1/media/players"),
    ("POST", "/api/v1/media/catalog/{source}/watch"),
    ("GET", "/api/v1/media/watch/{id}"),
    ("GET", "/api/v1/media/subtitles"),
    ("POST", "/api/v1/media/subtitles/{source}"),
    ("GET", "/api/v1/services"),
    ("GET", "/api/v1/ui/{module}"),
    ("GET", "/api/v1/sections"),
    ("GET", "/api/v1/sections/{id}/apps"),
    // A personal section (ADR 25): its use case shows a member only what
    // its audience and its readers admit them to.
    ("GET", "/api/v1/sections/{id}/data"),
    ("GET", "/api/v1/sections/{id}/screen"),
    ("GET", "/api/v1/apps/installed/{id}/screens/{widget}"),
    // What an app shows a person and what they send it (ADR 87): the use case
    // asks what a button of the app asks.
    ("GET", "/api/v1/apps/installed/{id}/pictures/{picture}"),
    ("GET", "/api/v1/apps/search"),
    // A person's own requests from installed apps: each sees only theirs.
    ("GET", "/api/v1/apps/requests"),
    // A person's own notifications (ADR 44): where a member is told of a
    // device let in as them.
    ("GET", "/api/v1/notifications"),
    ("POST", "/api/v1/notifications/read"),
    // And what they choose to be told of: the use case refuses a topic whose
    // events they could not read (ADR 63).
    ("GET", "/api/v1/notifications/subscriptions"),
    ("PUT", "/api/v1/notifications/subscriptions"),
    // The visual shell (ADR 27): a member arranges their own screen, and
    // sees in it only what is in their audience.
    // The menu (ADR 92) holds only the places its reader is shown.
    ("GET", "/api/v1/menu"),
    ("GET", "/api/v1/shell/prefs"),
    ("PUT", "/api/v1/shell/prefs"),
    ("GET", "/api/v1/shell/themes"),
    ("POST", "/api/v1/shell/themes/check"),
    ("POST", "/api/v1/ui/open"),
    ("POST", "/api/v1/qr"),
    ("POST", "/api/v1/commands"),
    // The household (ADR 31): the home and the games through their
    // declared sections, a person's own messages and decks.
    ("GET", "/api/v1/home"),
    ("GET", "/api/v1/home/ui"),
    ("POST", "/api/v1/home/actions"),
    ("GET", "/api/v1/games"),
    ("GET", "/api/v1/games/ui"),
    ("GET", "/api/v1/games/library"),
    ("GET", "/api/v1/games/library/ui"),
    ("GET", "/api/v1/games/{service}/{id}/cover"),
    ("GET", "/api/v1/games/{service}/covers"),
    ("GET", "/api/v1/games/consoles"),
    // Sending a game to a television (ADR 50): the use case lists only
    // those the caller may send to, and a television reads and answers only
    // what was sent to its own session.
    ("GET", "/api/v1/games/televisions"),
    ("GET", "/api/v1/games/sent"),
    ("POST", "/api/v1/games/sent/{id}"),
    ("GET", "/api/v1/games/play"),
    ("GET", "/api/v1/games/computers"),
    ("GET", "/api/v1/games/computers/ui"),
    ("GET", "/games/library"),
    ("GET", "/games/computers/{id}/play"),
    ("GET", "/games/play"),
    ("GET", "/games/send"),
    ("GET", "/games/converters/{id}"),
    // The projects through their declared section (ADR 37).
    ("GET", "/api/v1/projects"),
    ("GET", "/api/v1/projects/ui"),
    ("GET", "/api/v1/projects/{service}/{owner}/{name}"),
    // A person's own files and the shared ones (ADR 36): the use case
    // shows each person only theirs.
    ("GET", "/api/v1/files"),
    ("GET", "/api/v1/files/ui"),
    ("GET", "/api/v1/files/search"),
    ("GET", "/api/v1/files/archive"),
    ("PUT", "/api/v1/files/sent"),
    ("GET", "/api/v1/files/recent"),
    ("GET", "/api/v1/files/{source}"),
    ("GET", "/api/v1/files/{source}/item"),
    ("GET", "/api/v1/files/{source}/content"),
    ("GET", "/api/v1/files/{source}/thumb"),
    ("GET", "/api/v1/files/{source}/trash"),
    ("GET", "/api/v1/files/{source}/uploads"),
    ("GET", "/api/v1/files/{source}/uploads/{upload}"),
    ("PUT", "/api/v1/files/{source}/uploads/{upload}"),
    ("GET", "/api/v1/messages"),
    ("GET", "/api/v1/messages/ui"),
    ("GET", "/api/v1/messages/{inbox}/thread"),
    ("GET", "/api/v1/messages/{inbox}/thread/ui"),
    ("POST", "/api/v1/messages/{inbox}/read"),
    ("POST", "/api/v1/messages/{inbox}/reply"),
    // The programs an operator asked the server to keep (ADR 59) are for
    // every device of the house: they have no audience to cut to.
    ("GET", "/api/v1/updates/programs"),
    ("GET", "/api/v1/updates/programs/{key}"),
    ("GET", "/api/v1/updates/programs/{key}/files/{platform}"),
    ("GET", "/api/v1/study"),
    ("GET", "/api/v1/study/ui"),
    ("POST", "/api/v1/study/decks"),
    ("DELETE", "/api/v1/study/decks/{id}"),
    ("GET", "/api/v1/study/decks/{id}/cards"),
    ("POST", "/api/v1/study/decks/{id}/cards"),
    ("GET", "/api/v1/study/decks/{id}/due"),
    ("GET", "/api/v1/study/decks/{id}/due/ui"),
    ("POST", "/api/v1/study/cards/{id}/review"),
    ("PUT", "/api/v1/study/cards/{id}"),
    ("DELETE", "/api/v1/study/cards/{id}"),
    ("POST", "/mcp"),
    ("GET", "/shell"),
    ("GET", "/shell/theme.css"),
    // A screen's figure (ADR 88): refused as the screen itself is.
    ("GET", "/shell/figure"),
    // A person's own photos (ADR 29, 31): their use case shows each person
    // only theirs.
    ("GET", "/api/v1/studio/photos"),
    ("GET", "/api/v1/studio/photos/ui"),
    ("GET", "/api/v1/studio/photos/search"),
    ("GET", "/api/v1/studio/photos/{service}/{id}/thumbnail"),
];

/// A lab in token mode with an operator, a viewer and a member, the app
/// platform on, a `home` section shown to members, and one service that is
/// also listed among the apps, with no rule of access.
fn lab() -> Router {
    let raw = format!(
        "mode = \"token\"\n\
         [[tokens]]\nname = \"phone\"\nrole = \"operator\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"tv\"\nrole = \"viewer\"\nsha256 = \"{}\"\n\
         [[tokens]]\nname = \"kid\"\nrole = \"member\"\nsha256 = \"{}\"\n",
        auth::hash_token(OPERATOR),
        auth::hash_token(VIEWER),
        auth::hash_token(MEMBER),
    );
    let auth_settings: auth::AuthSettings = toml::from_str(&raw).unwrap();
    let store = Arc::new(MemoryStore::default());
    let home: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"home\"\nicon = \"home\"\norder = 5\naudience = \"member\"\nnames = { en = \"Home\", es = \"Casa\", pt = \"Casa\" }\n",
    )
    .unwrap();
    let ops: paapeos_core::sections::SectionDeclaration = toml::from_str(
        "id = \"ops\"\nicon = \"apps\"\norder = 6\naudience = \"operator\"\nnames = { en = \"Ops\", es = \"Ops\", pt = \"Ops\" }\n",
    )
    .unwrap();
    let sections = SectionCatalog::new(vec![home, ops]).unwrap();
    let apps = Apps::new(
        store.clone(),
        store.clone(),
        Arc::new(ManualClock::new(1_000_000)),
        AppsSettings {
            platform: AppPlatform {
                enabled: true,
                allowed_hosts: vec!["wiki.example.com".into()],
            },
            sections: sections.clone(),
            adapters: Vec::new(),
            services: Vec::new(),
            core: "0.10.0".parse().unwrap(),
            limit: Duration::from_secs(1),
            action_limit: ActionLimit::default(),
        },
    );
    let wiki = paapeos_core::config::Config::from_toml(
        "[[services]]\nid = \"wiki\"\nadapter = \"web\"\nurl = \"http://127.0.0.1:1/wiki\"\n\
         category = \"apps\"\n",
    )
    .unwrap();
    let (_, services) =
        paapeos_providers::registry::build(&wiki.services, &Default::default()).unwrap();
    let service = Service::new(
        Providers::default(),
        wiki.declared_apps(),
        Duration::from_millis(200),
    )
    .with_services(services)
    .with_audit(store.clone())
    .with_apps(Arc::new(apps));
    router(AppState {
        service: Arc::new(service),
        adapters: Vec::new(),
        config: Config::default(),
        server: ServerSettings::default(),
        auth: Auth::from_settings(&auth_settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), false)
            .with_credentials(store.clone(), store.clone()),
        i18n: I18n::load().unwrap(),
        sections,
        version: "test",
    })
}

async fn call(
    router: &Router,
    method: &str,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"));
    let body = match body {
        Some(body) => {
            request = request.header("content-type", "application/json");
            Body::from(body.to_string())
        }
        None => Body::empty(),
    };
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// `path` with every `{parameter}` filled in.
fn filled(path: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in path.chars() {
        match c {
            '{' => inside = true,
            '}' => {
                inside = false;
                out.push_str(match out.rsplit('/').nth(1) {
                    Some("ui") => "infra",
                    Some("sections") => "home",
                    _ => "1",
                });
            }
            _ if inside => {}
            _ => out.push(c),
        }
    }
    out
}

#[tokio::test]
async fn a_member_reaches_only_the_routes_opened_to_members() {
    let lab = lab();
    let opened: Vec<(&str, &str)> = catalog()
        .iter()
        .filter(|route| route.members)
        .map(|route| (route.method, route.path))
        .collect();
    assert_eq!(
        opened,
        FOR_MEMBERS.to_vec(),
        "the routes opened to members changed: list them in FOR_MEMBERS, on purpose"
    );
    for route in catalog() {
        if route.members || route.access == Access::Public {
            continue;
        }
        let path = filled(route.path);
        let (status, body) = call(&lab, route.method, &path, MEMBER, None).await;
        // The one exception: `/` leads a member to their home.
        if (route.method, route.path) == ("GET", "/") {
            assert_eq!(status, StatusCode::SEE_OTHER);
            continue;
        }
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "a member got {status} from {} {path}: {body}",
            route.method
        );
    }
    // Named in ADR 22.
    for path in [
        "/api/v1/inventory",
        "/context.md",
        "/api/v1/audit",
        "/infra/topology",
        "/api/v1/infra/topology",
        "/api/v1/ui/infra/topology",
    ] {
        let (status, _) = call(&lab, "GET", path, MEMBER, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        let (status, _) = call(&lab, "GET", path, VIEWER, None).await;
        assert_eq!(status, StatusCode::OK, "{path} is still read by a viewer");
    }
}

#[tokio::test]
async fn what_a_member_reaches_is_cut_to_their_audience() {
    let lab = lab();
    let (status, me) = call(&lab, "GET", "/api/v1/whoami", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (me["role"].as_str(), me["kind"].as_str()),
        (Some("member"), Some("person"))
    );

    let ids = |sections: &Value| -> Vec<String> {
        sections["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|section| section["id"].as_str().unwrap().to_string())
            .collect()
    };
    let (_, sections) = call(&lab, "GET", "/api/v1/sections", MEMBER, None).await;
    assert_eq!(ids(&sections), vec!["home".to_string()]);
    let (_, sections) = call(&lab, "GET", "/api/v1/sections", VIEWER, None).await;
    assert!(ids(&sections).contains(&"infra".to_string()));
    assert!(!ids(&sections).contains(&"ops".to_string()));
    let (_, sections) = call(&lab, "GET", "/api/v1/sections", OPERATOR, None).await;
    assert!(ids(&sections).contains(&"ops".to_string()));

    // Two apps in the household's section: one for members, one for
    // operators.
    for (id, audience) in [("chores", "member"), ("router", "operator")] {
        let manifest = LINK
            .replace(
                "section = \"apps\"",
                &format!("section = \"home\"\naudience = \"{audience}\""),
            )
            .replace("id = \"wiki\"", &format!("id = \"{id}\""))
            .replace("name = \"Wiki\"", &format!("name = \"{id}\""));
        let (status, body) = call(
            &lab,
            "POST",
            "/api/v1/apps/installed",
            OPERATOR,
            Some(json!({ "manifest": manifest })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    let titles = |screen: &Value| -> Vec<String> {
        screen["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|block| block["cards"].as_array())
            .flatten()
            .map(|card| card["title"].as_str().unwrap().to_string())
            .collect()
    };
    let (status, screen) = call(&lab, "GET", "/api/v1/sections/home/apps", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK, "{screen}");
    assert_eq!(titles(&screen), vec!["chores".to_string()]);
    let (_, screen) = call(&lab, "GET", "/api/v1/sections/home/apps", OPERATOR, None).await;
    assert_eq!(titles(&screen).len(), 2);
    let (status, _) = call(&lab, "GET", "/api/v1/sections/infra/apps", MEMBER, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a section not shown is none");
    let (status, _) = call(&lab, "GET", "/api/v1/sections/ops/apps", VIEWER, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Services, apps and media are theirs only as far as a rule grants
    // them: with none, each answer is empty.
    let (status, services) = call(&lab, "GET", "/api/v1/services", MEMBER, None).await;
    assert_eq!((status, &services), (StatusCode::OK, &json!([])));
    let (status, apps) = call(&lab, "GET", "/api/v1/apps", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!apps.to_string().contains("wiki"), "{apps}");
    let (status, catalog) = call(&lab, "GET", "/api/v1/media/catalog", MEMBER, None).await;
    assert_eq!((status, &catalog["sources"]), (StatusCode::OK, &json!([])));
    let (status, home) = call(&lab, "GET", "/api/v1/media/home", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK, "{home}");
    assert_eq!(home, json!({ "shelves": [], "sources": [] }));
    let search = "/api/v1/media/requests/search?q=film";
    let (status, found) = call(&lab, "GET", search, MEMBER, None).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found, json!({ "sources": [], "can_request": false }));
    let (status, everywhere) = call(&lab, "GET", "/api/v1/media/search?q=film", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK, "{everywhere}");
    assert_eq!(everywhere, json!({ "house": [], "ask": found }));
    let (status, followed) = call(&lab, "GET", "/api/v1/media/requests", MEMBER, None).await;
    assert_eq!(status, StatusCode::OK, "{followed}");
    assert_eq!(
        followed,
        json!({ "can_request": false, "items": [], "errors": [] })
    );
    let subtitles = "/api/v1/media/subtitles?kind=film&tmdb=603";
    let (status, found) = call(&lab, "GET", subtitles, MEMBER, None).await;
    assert_eq!((status, found), (StatusCode::OK, json!({ "sources": [] })));
    for path in ["/api/v1/services", "/api/v1/apps"] {
        let (_, viewed) = call(&lab, "GET", path, VIEWER, None).await;
        assert!(viewed.to_string().contains("wiki"), "{path}: {viewed}");
    }

    // A module's screen is for viewers, through the use case too.
    let (status, _) = call(&lab, "GET", "/api/v1/ui/infra", MEMBER, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = call(
        &lab,
        "POST",
        "/api/v1/ui/open",
        MEMBER,
        Some(json!({ "kind": "module", "module": "overview" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // The applications, and trusting the device, are for everybody.
    for (kind, title) in [
        ("programs", "Install paapeOS"),
        ("trust", "The server's certificate"),
    ] {
        let place = Some(json!({ "kind": kind }));
        let (status, screen) = call(&lab, "POST", "/api/v1/ui/open", MEMBER, place).await;
        assert_eq!((status, &screen["title"]), (StatusCode::OK, &json!(title)));
    }
    // A command is carried out for an operator only; a member's is refused.
    let (status, _) = call(
        &lab,
        "POST",
        "/api/v1/commands",
        MEMBER,
        Some(json!({ "command": { "kind": "restart_workload", "kind_of": "Deployment" } })),
    )
    .await;
    assert!(status.is_client_error(), "{status}");

    // MCP lists and calls only the tools shown to members.
    let (_, listed) = call(
        &lab,
        "POST",
        "/mcp",
        MEMBER,
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert_eq!(names, vec!["sections"]);
    let tool = |name: &str| json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name } });
    let (_, inventory) = call(&lab, "POST", "/mcp", MEMBER, Some(tool("inventory"))).await;
    assert_eq!(inventory["result"]["isError"], true, "{inventory}");
    let (_, context) = call(&lab, "POST", "/mcp", MEMBER, Some(tool("lab_context"))).await;
    assert_eq!(context["result"]["isError"], true, "{context}");
    let (_, sections) = call(&lab, "POST", "/mcp", MEMBER, Some(tool("sections"))).await;
    assert_eq!(
        ids(&sections["result"]["structuredContent"]),
        vec!["home".to_string()]
    );
}

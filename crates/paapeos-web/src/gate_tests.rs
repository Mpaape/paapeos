//! The pages of signing in and of approving (ADR 86): what each says in each
//! state, whom a verification code is long for, and the way in the server's
//! own command has.

use super::*;
use paapeos_core::presentation::i18n::Lang;

const LOCAL: &str = "10.0.0.7:4000";
const OUTSIDE: &str = "203.0.113.9:4000";
const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn lines() -> Vec<auth::CommandLine> {
    let line = |on, line: &str| auth::CommandLine {
        on,
        line: line.to_string(),
    };
    vec![
        line(
            auth::Installation::Cluster,
            "kubectl exec -it -n lab deploy/paapeos -- paaped approve",
        ),
        line(auth::Installation::Service, "sudo paaped approve"),
    ]
}

/// A server with the command's key, whose people are `roster`.
async fn gate(store: &Arc<MemoryStore>, raw: &str, roster: &str) -> Router {
    let with = |auth: Auth| {
        auth.with_credentials(store.clone(), store.clone())
            .with_command(auth::ServerCommand {
                key: Some(KEY.to_string()),
                own_address: None,
                lines: lines(),
            })
    };
    server_of(store, raw, with, roster, Providers::default()).await
}

const NEW: &str = "mode = \"token\"\n";

async fn page(server: &Router, peer: &str, path: &str, cookie: &str) -> Answer {
    let headers = [("cookie", cookie), SECURE_PAGE];
    call_from(server, peer, "GET", path, &headers, "").await
}

async fn asks(server: &Router, peer: &str, body: &str, more: &[(&str, &str)]) -> Answer {
    let mut headers = vec![FORM, SECURE_PAGE, ("user-agent", PHONE)];
    headers.extend_from_slice(more);
    call_from(server, peer, "POST", "/login/device", &headers, body).await
}

fn waiting(answer: &Answer) -> String {
    answer
        .cookie(auth::DEVICE_LOGIN_COOKIE)
        .unwrap_or_else(|| panic!("a request: {}", answer.body))
        .0
}

#[tokio::test]
async fn the_sign_in_page_is_of_the_state_the_server_is_in() {
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, NEW, "").await;
    // Nobody was ever here.
    let new = page(&server, LOCAL, "/login", "").await.body;
    assert!(new.contains("Initial setup") && new.contains("No administrator registered."));
    assert!(new.contains("data-ask"), "it asks by itself");
    let from_outside = page(&server, OUTSIDE, "/login", "").await.body;
    assert!(from_outside.contains("Initial setup"));
    // A token of the file is no sign that its holder came.
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, &both_tokens(), "").await;
    let never = page(&server, LOCAL, "/login", "").await.body;
    assert!(
        never.contains("No administrator has signed in yet."),
        "{never}"
    );
    // Anybody but an administrator changes nothing.
    sign_in(&server, VIEWER, TV, true).await;
    assert!(page(&server, LOCAL, "/login", "")
        .await
        .body
        .contains("Initial setup"));
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    let ordinary = page(&server, LOCAL, "/login", "").await.body;
    assert!(ordinary.contains("Sign in with another device"));
    assert!(ordinary.contains("name=\"name\"") && !ordinary.contains("data-ask"));
    // Known after a restart, from the store.
    let again = gate(&store, &both_tokens(), "").await;
    assert!(page(&again, LOCAL, "/login", "")
        .await
        .body
        .contains("Initial setup"));
    // Nobody who could approve is signed in: said inside only.
    let csrf = csrf_in(&page(&server, LOCAL, "/sessions", &phone).await.body);
    let headers = [("cookie", phone.as_str()), FORM];
    call(
        &server,
        "POST",
        "/logout",
        &headers,
        &format!("csrf={csrf}"),
    )
    .await;
    let none = page(&server, LOCAL, "/login", "").await.body;
    assert!(none.contains("No signed-in device to approve."), "{none}");
    assert!(none.contains("Notify the administrator"));
    assert!(none.contains("href=\"/login?with=server\"") && !none.contains("name=\"name\""));
    let outside = page(&server, OUTSIDE, "/login", "").await.body;
    assert!(!outside.contains("No signed-in device"), "{outside}");
    assert!(outside.contains("name=\"name\""));
}

#[tokio::test]
async fn an_administrator_who_came_before_is_remembered_by_the_store() {
    let store = Arc::new(MemoryStore::default());
    let build = || {
        let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(store.clone(), store.clone(), true)
            .with_credentials(store.clone(), store.clone())
    };
    let first = build();
    first.remember_setup().await;
    assert!(first.in_setup());
    first.open_session(VIEWER, TV, true).await.unwrap();
    assert!(first.in_setup(), "a viewer sets nothing up");
    first.open_session(OPERATOR, PHONE, true).await.unwrap();
    assert!(!first.in_setup());
    let second = build();
    second.remember_setup().await;
    assert!(!second.in_setup());
    // A server from before the note was kept finds it in its sessions.
    paapeos_core::ports::StateStore::delete(store.as_ref(), "auth/administrator-entered")
        .await
        .unwrap();
    let third = build();
    third.remember_setup().await;
    assert!(!third.in_setup());
    // Its administrator had signed out, or only ever used a program: what
    // they did is in the audit log.
    let forget = || async {
        paapeos_core::ports::StateStore::delete(store.as_ref(), "auth/administrator-entered")
            .await
            .unwrap();
        for one in paapeos_core::ports::SessionStore::sessions(store.as_ref())
            .await
            .unwrap()
        {
            paapeos_core::ports::SessionStore::remove(store.as_ref(), &one.id)
                .await
                .unwrap();
        }
    };
    forget().await;
    let signed_out = build();
    signed_out.remember_setup().await;
    assert!(!signed_out.in_setup());
    // What anybody else did says nothing.
    let members = Arc::new(MemoryStore::default());
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let of_members = || {
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(members.clone(), members.clone(), true)
            .with_credentials(members.clone(), members.clone())
    };
    of_members().open_session(VIEWER, TV, true).await.unwrap();
    let again = of_members();
    again.remember_setup().await;
    assert!(again.in_setup());
    // A store that cannot be read is no sign of a new server, nor of one
    // that nobody could let a device in to.
    let broken = Arc::new(Flaky::default());
    broken
        .unreadable
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let settings: auth::AuthSettings = toml::from_str(&both_tokens()).unwrap();
    let blind =
        Auth::from_settings(&settings)
            .unwrap()
            .with_sessions(broken.clone(), broken.clone(), true);
    blind.remember_setup().await;
    assert!(!blind.in_setup());
    assert_eq!(blind.door(true).await, auth::Door::Ordinary);
    // In open mode there is nothing to set up.
    let open = Auth::default().with_sessions(store.clone(), store.clone(), true);
    assert!(!open.in_setup());
}

#[tokio::test]
async fn the_code_is_short_only_for_who_is_certainly_near() {
    let digits = |peer: &'static str, headers: Vec<(&'static str, &'static str)>| async move {
        let store = Arc::new(MemoryStore::default());
        let server = gate(&store, &both_tokens(), "").await;
        let asked = asks(&server, peer, "name=Bo", &headers).await;
        let shown = page(&server, peer, "/login/device", &waiting(&asked)).await;
        verification_in(&shown.body).len()
    };
    assert_eq!(digits(LOCAL, vec![]).await, 2);
    assert_eq!(digits("[fd00::7]:4000", vec![]).await, 2);
    assert_eq!(digits(OUTSIDE, vec![]).await, 6);
    // Somebody forwards for others and is no proxy of ours.
    assert_eq!(
        digits(LOCAL, vec![("x-forwarded-for", "10.0.0.9")]).await,
        6
    );
    assert_eq!(digits(LOCAL, vec![("forwarded", "for=10.0.0.9")]).await, 6);
    // Nor does it say for whom.
    assert_eq!(digits(LOCAL, vec![("x-forwarded-proto", "https")]).await, 6);
    assert_eq!(digits(LOCAL, vec![("via", "1.1 proxy")]).await, 6);
    // A header says that the client is elsewhere.
    assert_eq!(digits(LOCAL, vec![("x-real-ip", "203.0.113.9")]).await, 6);
}

#[test]
fn a_proxy_that_is_ours_says_who_is_near() {
    let inside = |peer: &str, headers: &[(&str, &str)]| {
        let server = ServerSettings {
            trusted_proxies: vec![paapeos_core::exposure::Network::parse("10.0.0.1").unwrap()],
            ..ServerSettings::default()
        };
        let state = Arc::new(AppState {
            service: Arc::new(Service::new(
                Providers::default(),
                Vec::new(),
                Duration::from_millis(1),
            )),
            adapters: Vec::new(),
            config: Config::default(),
            server,
            auth: Auth::default(),
            i18n: I18n::load().unwrap(),
            sections: paapeos_core::sections::SectionCatalog::default(),
            version: "test",
        });
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name: header::HeaderName = name.parse().unwrap();
            map.append(name, value.parse().unwrap());
        }
        controllers::device::inside_of(&state, &map, Some(peer.parse().unwrap()))
    };
    let proxy = "10.0.0.1:5000";
    let for_ = |address: &'static str| ("x-forwarded-for", address);
    assert!(inside(proxy, &[for_("192.168.77.9")]));
    assert!(!inside(proxy, &[for_("203.0.113.9")]));
    // The proxy names nobody: it cannot be told who asks.
    assert!(!inside(proxy, &[]) && !inside(proxy, &[for_("unknown")]));
    // What the client wrote itself only makes its own code longer.
    assert!(!inside(proxy, &[for_("203.0.113.9, 192.168.77.9")]));
    // An inner proxy that saw only the outer one, whose own header is kept.
    let kept = [for_("10.42.0.3"), ("edge-connecting-ip", "2001:db8::9")];
    assert!(!inside(proxy, &kept));
    let kept = [for_("10.42.0.3"), ("x-real-ip", "10.42.0.3")];
    assert!(inside(proxy, &kept));
}

#[tokio::test]
async fn a_new_member_from_near_is_let_in_with_one_tap_and_nobody_else() {
    let store = Arc::new(MemoryStore::default());
    let roster = "[people.ana]\nrole = \"member\"\ndisplay = \"Ana Lima\"\n";
    let server = gate(&store, &both_tokens(), roster).await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    for (at, (name, set, one_tap)) in [
        ("Bo", "", true),
        ("Bo", "&who=new&role=viewer", false),
        ("Bo", "&who=new&role=operator", false),
        ("Bo", "&who=me&role=member", true),
        ("Bo", "&who=person:ana", false),
        // Whose name exists is that person, and typed.
        ("ana lima", "", false),
        // The approver, with their own role.
        ("Phone", "", false),
    ]
    .into_iter()
    .enumerate()
    {
        // A place asks five times a minute at most: each case is another.
        let peer = format!("10.0.1.{at}:4000");
        let asked = asks(&server, &peer, &format!("name={name}"), &[]).await;
        let cookie = waiting(&asked);
        let code = cookie.split_once('=').unwrap().1.split('.').nth(2).unwrap();
        let shown = page(&server, LOCAL, &format!("/device?code={code}{set}"), &phone).await;
        let case = format!("{name}{set}: {}", shown.body);
        assert_eq!(
            shown.body.matches("name=\"choice\"").count(),
            if one_tap { 3 } else { 0 },
            "{case}"
        );
        assert_eq!(shown.body.contains("name=\"typed\""), !one_tap, "{case}");
        let right = verification_in(&page(&server, LOCAL, "/login/device", &cookie).await.body);
        if one_tap {
            assert!(
                shown.body.contains(&format!("aria-label=\"{right}\"")),
                "{case}"
            );
        } else {
            // Told as a button, in a field or by itself; an icon may be as
            // wide as the code says.
            for told in ["aria-label=\"@\"", "value=\"@\"", ">@<"] {
                let told = told.replace('@', &right);
                assert!(!shown.body.contains(&told), "never told: {case}");
            }
        }
        let headers = [("cookie", cookie.as_str()), FORM, SECURE_PAGE];
        call_from(
            &server,
            LOCAL,
            "POST",
            "/login/device",
            &headers,
            "cancel=on",
        )
        .await;
    }
}

#[tokio::test]
async fn the_newest_request_is_shown_and_the_others_counted() {
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, &both_tokens(), "").await;
    let (phone, _) = sign_in(&server, OPERATOR, PHONE, true).await;
    for (peer, name) in [
        ("10.0.0.11:1", "Ada"),
        ("10.0.0.12:1", "Bea"),
        ("10.0.0.13:1", "Cid"),
    ] {
        waiting(&asks(&server, peer, &format!("name={name}"), &[]).await);
    }
    let first = page(&server, LOCAL, "/device", &phone).await.body;
    assert!(
        first.contains("Cid \u{b7} new user") && first.contains("2 more"),
        "{first}"
    );
    assert!(first.contains("10.0.0.13") && first.contains("local network"));
    let next = first.split("href=\"/device?code=").nth(2).unwrap();
    let next = next.split('"').next().unwrap();
    let second = page(&server, LOCAL, &format!("/device?code={next}"), &phone)
        .await
        .body;
    assert!(second.contains("Bea \u{b7} new user") && second.contains("2 more"));
    // Looking is no answer: all three still wait.
    let again = page(&server, LOCAL, "/device", &phone).await.body;
    assert!(again.contains("Cid \u{b7} new user"));
}

#[tokio::test]
async fn a_new_server_shows_the_line_and_the_page_says_how_it_stands() {
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, NEW, "").await;
    // A name is asked for later, once the server let it in.
    let asked = asks(&server, LOCAL, "", &[]).await;
    let cookie = waiting(&asked);
    let shown = page(&server, LOCAL, "/login/device", &cookie).await.body;
    let code = verification_in(&shown);
    assert_eq!(code.len(), 2);
    for part in [
        "Initial setup",
        "Run on a computer with access to the cluster",
        "kubectl exec -it -n lab deploy/paapeos -- paaped approve",
        &format!("Waiting for approval \u{b7} code {code}"),
        "data-waits=\"waiting\"",
    ] {
        assert!(shown.contains(part), "{part}: {shown}");
    }
    let every = page(&server, LOCAL, "/login/device?every=on", &cookie)
        .await
        .body;
    assert!(every.contains("sudo paaped approve") && every.contains("Command by installation"));
    // Opened again, the same request is shown.
    let again = page(&server, LOCAL, "/login", &cookie).await;
    assert_eq!(again.location(), "/login/device");
    let state = page(&server, LOCAL, "/login/device/state", &cookie).await;
    assert_eq!(state.json()["state"], "waiting");
    let none = page(&server, LOCAL, "/login/device/state", "").await;
    assert_eq!(none.json()["state"], "none");
    // Naming oneself is for who was let in, and only from this site.
    let headers = [("cookie", cookie.as_str()), FORM];
    let early = call_from(
        &server,
        LOCAL,
        "POST",
        "/login/administrator",
        &headers,
        "name=Eve",
    )
    .await;
    assert_eq!(early.location(), "/login/device");
    let foreign = [
        ("cookie", cookie.as_str()),
        FORM,
        ("host", "lab.test"),
        ("origin", "https://elsewhere.example.org"),
    ];
    let foreign = call_from(
        &server,
        LOCAL,
        "POST",
        "/login/administrator",
        &foreign,
        "name=Eve",
    );
    assert_eq!(foreign.await.status, StatusCode::FORBIDDEN);
    // A browser that keeps no cookie does not ask for ever.
    let lost = page(&server, LOCAL, "/login/device?sent=1", "").await.body;
    assert!(
        lost.contains("Cookies blocked") && !lost.contains("data-ask"),
        "{lost}"
    );
}

const REQUESTS: &str = "/local/v1/requests";

#[tokio::test]
async fn the_servers_command_is_answered_on_this_machine_with_its_key_only() {
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, &both_tokens(), "").await;
    let key = format!("Local {KEY}");
    let near = "127.0.0.1:5000";
    let right = [("authorization", key.as_str())];
    let answer = call_from(&server, near, "GET", REQUESTS, &right, "").await;
    assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
    assert_eq!(answer.json()["setup"], true);
    let unknown = call_from(&server, near, "GET", "/local/v1/nothing", &right, "").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    let wrong = format!("Local {}", KEY.replace('0', "1"));
    let bearer = format!("Bearer {OPERATOR}");
    let as_bearer = format!("Bearer {KEY}");
    let forwarded = [
        ("authorization", key.as_str()),
        ("x-forwarded-for", "127.0.0.1"),
    ];
    let forwarded_too = [
        ("authorization", key.as_str()),
        ("forwarded", "for=127.0.0.1"),
    ];
    for (peer, headers) in [
        (LOCAL, &right[..]),
        (OUTSIDE, &right[..]),
        (near, &forwarded[..]),
        (near, &forwarded_too[..]),
        (near, &[][..]),
        (near, &[("authorization", wrong.as_str())][..]),
        (near, &[("authorization", bearer.as_str())][..]),
    ] {
        let refused = call_from(&server, peer, "GET", REQUESTS, headers, "").await;
        assert_eq!(refused.status, StatusCode::NOT_FOUND, "{peer} {headers:?}");
        assert!(!refused.body.contains("setup"), "{}", refused.body);
    }
    // The key is no token, and the server's own probe is nobody here.
    let headers = [("authorization", as_bearer.as_str())];
    let refused = call_from(&server, near, "GET", REQUESTS, &headers, "").await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    let me = call_from(&server, near, "GET", "/api/v1/whoami", &right, "").await;
    assert_eq!(me.status, StatusCode::UNAUTHORIZED);
    let probe = [("user-agent", "paapeos/0.15")];
    let probe = call_from(&server, near, "GET", REQUESTS, &probe, "").await;
    assert_eq!(
        (probe.status, probe.body.as_str()),
        (StatusCode::NO_CONTENT, "")
    );
}

#[tokio::test]
async fn the_command_lets_a_user_in_with_their_own_role_and_only_once() {
    let store = Arc::new(MemoryStore::default());
    let roster = "[people.ana]\nrole = \"member\"\n";
    let server = gate(&store, &both_tokens(), roster).await;
    sign_in(&server, OPERATOR, PHONE, true).await;
    let near = "127.0.0.1:5000";
    let key = format!("Local {KEY}");
    let post = |path: &'static str, body: Value| {
        let (server, key) = (server.clone(), key.clone());
        async move {
            let headers = [("authorization", key.as_str())];
            call_from(&server, near, "POST", path, &headers, &body.to_string()).await
        }
    };
    let cookie = waiting(&asks(&server, LOCAL, "server=on", &[]).await);
    let shown = page(&server, LOCAL, "/login/device", &cookie).await.body;
    assert!(shown.contains("Approve from the server"), "{shown}");
    let code = verification_in(&shown);
    // Nothing is let in before its code.
    let headers = [("authorization", key.as_str())];
    let listed = call_from(&server, near, "GET", REQUESTS, &headers, "")
        .await
        .json();
    let id = listed["requests"][0]["id"].as_str().unwrap().to_string();
    let ana = serde_json::json!({"id": id, "user": "ana"});
    let early = post("/local/v1/approve", ana.clone()).await;
    assert_eq!(early.status, StatusCode::GONE, "{}", early.body);
    let answered = post(
        "/local/v1/answer",
        serde_json::json!({"code": code, "listed": [id]}),
    )
    .await;
    assert_eq!(answered.status, StatusCode::OK, "{}", answered.body);
    // This server has had its first administrator: nobody else becomes it.
    let first = post("/local/v1/approve", serde_json::json!({"id": id})).await;
    assert_eq!(first.status, StatusCode::FORBIDDEN, "{}", first.body);
    let done = post("/local/v1/approve", ana.clone()).await;
    assert_eq!(done.status, StatusCode::NO_CONTENT, "{}", done.body);
    let twice = post("/local/v1/approve", ana).await;
    assert_eq!(twice.status, StatusCode::GONE);
    let entered = page(&server, LOCAL, "/login/device", &cookie).await;
    let (session, set) = entered.cookie(auth::SESSION_COOKIE).expect("signed in");
    assert!(set.contains("Max-Age"), "remembered: {set}");
    let me = whoami(&server, ("cookie", &session)).await.json();
    assert_eq!(
        (&me["name"], &me["role"]),
        (&"ana".into(), &"member".into())
    );
    let audit = store.recent(20).await.unwrap();
    assert!(audit
        .iter()
        .any(|event| event.action == "device.approve_local"
            && event.actor == "server"
            && event.target.contains("for ana as member")));
}

#[tokio::test]
async fn whoever_comes_second_is_not_made_the_first_administrator() {
    let store = Arc::new(MemoryStore::default());
    let server = gate(&store, &both_tokens(), "").await;
    let cookie = waiting(&asks(&server, LOCAL, "", &[]).await);
    let shown = page(&server, LOCAL, "/login/device", &cookie).await.body;
    let key = format!("Local {KEY}");
    let headers = [("authorization", key.as_str())];
    let near = "127.0.0.1:5000";
    let code = serde_json::json!({ "code": verification_in(&shown) }).to_string();
    let answered = call_from(&server, near, "POST", "/local/v1/answer", &headers, &code).await;
    let id = serde_json::json!({ "id": answered.json()["id"] }).to_string();
    let let_in = call_from(&server, near, "POST", "/local/v1/approve", &headers, &id).await;
    assert_eq!(let_in.status, StatusCode::NO_CONTENT, "{}", let_in.body);
    let names = page(&server, LOCAL, "/login/device", &cookie).await.body;
    assert!(names.contains("Create the administrator"), "{names}");
    // Another one came in with a token meanwhile.
    sign_in(&server, OPERATOR, PHONE, true).await;
    let headers = [("cookie", cookie.as_str()), FORM, SECURE_PAGE];
    let late = call_from(
        &server,
        LOCAL,
        "POST",
        "/login/administrator",
        &headers,
        "name=Eve",
    )
    .await;
    assert_eq!(late.location(), "/login/device");
    let over = page(&server, LOCAL, "/login/device", &cookie).await.body;
    assert!(
        over.contains("Request expired") && !over.contains("Create the administrator"),
        "{over}"
    );
}

/// The sentences of these pages: who they are for has no use for the words
/// of the mechanism, and reads them once.
#[test]
fn the_sentences_are_short_and_name_no_mechanism() {
    let i18n = I18n::load().unwrap();
    let keys: Vec<String> = include_str!("../../../locales/en.toml")
        .lines()
        .filter_map(|line| line.strip_prefix('"')?.split('"').next())
        .filter(|key| {
            ["setup.", "wait.", "end.", "none.", "approve."]
                .iter()
                .any(|part| key.starts_with(part))
                || [
                    "auth.title",
                    "auth.with_provider",
                    "auth.with_provider_lead",
                    "auth.with_device",
                    "auth.device_lead",
                    "auth.name",
                    "auth.get_app",
                    "auth.applications",
                    "auth.back",
                    "auth.session_ended",
                    "auth.not_saved",
                    "auth.signed_out_here",
                ]
                .contains(key)
        })
        .map(str::to_string)
        .collect();
    assert!(keys.len() > 60, "{keys:?}");
    for lang in Lang::ALL {
        for key in &keys {
            let text = i18n.t(lang, key);
            assert_ne!(text, key, "{lang:?}");
            let low = text.to_lowercase();
            for word in [
                "token",
                "session",
                "sessão",
                "sesión",
                "sessao",
                "credential",
                "credencia",
                "credencial",
                "api",
                "bearer",
                "house",
                "casa",
                "hogar",
            ] {
                let there = low
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|part| part == word);
                assert!(!there, "{lang:?} {key}: {text}");
            }
            for sentence in text.split(". ") {
                let words = sentence.split_whitespace().filter(|word| *word != "\u{b7}");
                assert!(words.count() <= 12, "{lang:?} {key}: {text}");
            }
        }
    }
}

/// The application is offered to the browser of a phone with Android, on the
/// page of signing in and in every state of it; to nobody else, and not where a
/// code has to be read.
#[tokio::test]
async fn the_application_is_offered_to_a_phone_before_it_looks_for_it() {
    const OFFER: &str = "class=\"offer\" href=\"/get?now=1\"";
    let android = "Mozilla/5.0 (Linux; Android 16; K) Chrome/143.0.0.0 Mobile Safari/537.36";
    let read = |server: Router, agent: &'static str, path: &'static str| async move {
        let headers = [SECURE_PAGE, ("user-agent", agent)];
        call_from(&server, LOCAL, "GET", path, &headers, "")
            .await
            .body
    };
    let new = gate(&Arc::new(MemoryStore::default()), NEW, "").await;
    let set_up = gate(&Arc::new(MemoryStore::default()), &both_tokens(), "").await;
    sign_in(&set_up, OPERATOR, PHONE, true).await;
    for (server, path) in [
        (&new, "/login"),
        (&set_up, "/login"),
        (&set_up, "/login?with=token"),
        (&set_up, "/login?with=device"),
    ] {
        let shown = read(server.clone(), android, path).await;
        assert_eq!(shown.matches(OFFER).count(), 1, "{path}: {shown}");
        assert!(!shown.contains("data-hour"), "one thing there: {path}");
    }
    for agent in [
        // The window an application on the phone holds.
        "Mozilla/5.0 (Linux; Android 16; K; wv) Version/4.0 Chrome/143.0.0.0 Mobile Safari/537.36",
        // A television, and a computer.
        "Mozilla/5.0 (Linux; Android 14; TV) Chrome/143.0.0.0 Safari/537.36",
        "Mozilla/5.0 (X11; Linux x86_64; rv:143.0) Gecko/20100101 Firefox/143.0",
        "Mozilla/5.0 (iPhone; CPU iPhone OS 26_0 like Mac OS X) Mobile Safari/604.1",
    ] {
        let shown = read(set_up.clone(), agent, "/login").await;
        assert!(
            !shown.contains(OFFER) && shown.contains("data-hour"),
            "{agent}"
        );
    }
    // Waiting, the place is the code's.
    let asked = asks(&set_up, LOCAL, "name=Bo", &[("user-agent", android)]).await;
    let waits = page(&set_up, LOCAL, "/login/device", &waiting(&asked)).await;
    assert!(!waits.body.contains(OFFER), "{}", waits.body);
}

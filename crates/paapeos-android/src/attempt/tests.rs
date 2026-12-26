//! Whole attempts, against a server of the test's own that asks for a
//! sign-in.

use super::*;
use axum::extract::{RawForm, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use paapeos_core::session::CodeSignIn;
use paapeos_desktop::vault::MemoryVault;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

const SECRET: &str = "a long walk home";
const CREDENTIAL: &str = "paapeos_device_a_b";
/// How long what happens at once may take here, on a busy computer. The
/// server's rule of polling is ten minutes, so nothing else is in time.
const AT_ONCE: Duration = Duration::from_secs(30);

/// What the server knows, and what it was asked.
#[derive(Default)]
struct Known {
    /// Its user Bo has a password.
    password: bool,
    /// And a second factor.
    second: bool,
    /// Somebody approved the request that waits.
    approved: bool,
    /// The version of this client it hands out.
    android: Option<String>,
    /// The oldest client it serves.
    min_client: Option<&'static str>,
    /// The requests to be let in, as they came.
    asked: Vec<String>,
    /// The passwords that came.
    typed: Vec<PasswordSignIn>,
}

type Server = Arc<Mutex<Known>>;

fn credential() -> Json<Value> {
    Json(json!({
        "access_token": CREDENTIAL, "token_type": "Bearer", "expires_in": 3600,
        "session": "s1", "name": "bo", "role": "member"
    }))
}

async fn whoami(headers: HeaderMap) -> (StatusCode, Json<Value>) {
    let token = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
    if token == Some(&format!("Bearer {CREDENTIAL}")) {
        let me = json!({ "mode": "token", "signed_in": true, "name": "bo", "role": "member" });
        return (StatusCode::OK, Json(me));
    }
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "sign in" })),
    )
}

async fn version(State(server): State<Server>) -> Json<Value> {
    let server = server.lock().unwrap();
    let features = if server.password {
        json!(["password", "pool"])
    } else {
        json!(["pool"])
    };
    Json(json!({
        "name": "paapeos", "version": "0.17.0", "api": 1, "features": features,
        "min_client": server.min_client, "android": server.android,
    }))
}

async fn password_sent(
    State(server): State<Server>,
    Json(ask): Json<PasswordSignIn>,
) -> (StatusCode, Json<Value>) {
    let mut server = server.lock().unwrap();
    server.typed.push(ask.clone());
    if !server.password {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "not_offered" })),
        );
    }
    if (ask.name.as_str(), ask.password.as_str()) == ("Bo", SECRET) && server.second {
        let asks = json!({ "error": "second_factor", "ticket": "the ticket" });
        return (StatusCode::UNAUTHORIZED, Json(asks));
    }
    if (ask.name.as_str(), ask.password.as_str()) == ("Bo", SECRET) {
        return (StatusCode::OK, credential());
    }
    let wrong = json!({ "error": "wrong_password" });
    (StatusCode::UNAUTHORIZED, Json(wrong))
}

async fn code_sent(Json(ask): Json<CodeSignIn>) -> (StatusCode, Json<Value>) {
    assert_eq!(ask.ticket, "the ticket");
    let error = match ask.code.as_str() {
        "123456" => return (StatusCode::OK, credential()),
        "late" => "sign_in_over",
        _ => "wrong_code",
    };
    (StatusCode::UNAUTHORIZED, Json(json!({ "error": error })))
}

async fn code(State(server): State<Server>, RawForm(form): RawForm) -> Json<Value> {
    let mut server = server.lock().unwrap();
    server.asked.push(String::from_utf8(form.to_vec()).unwrap());
    Json(json!({
        "device_code": format!("r{}.secret", server.asked.len()),
        "user_code": "BCDF-GHJK", "verification_code": "47",
        "verification_uri": "https://paapeos.example.org/device",
        "verification_uri_complete": "https://paapeos.example.org/device?code=BCDF-GHJK",
        "expires_in": 900, "interval": 600
    }))
}

async fn token(State(server): State<Server>) -> (StatusCode, Json<Value>) {
    if server.lock().unwrap().approved {
        return (StatusCode::OK, credential());
    }
    let waits = json!({ "error": "authorization_pending" });
    (StatusCode::BAD_REQUEST, Json(waits))
}

/// A phone and the server it signs in to.
struct Lab {
    server: Server,
    entry: Entry,
    vault: MemoryVault,
    directory: tempfile::TempDir,
}

impl Lab {
    async fn new(password: bool) -> Lab {
        let server = Server::default();
        server.lock().unwrap().password = password;
        let app = Router::new()
            .route("/api/v1/whoami", get(whoami))
            .route("/api/v1/version", get(version))
            .route("/api/v1/session/password", post(password_sent))
            .route("/api/v1/session/code", post(code_sent))
            .route("/api/v1/device/code", post(code))
            .route("/api/v1/device/token", post(token))
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Lab {
            server,
            entry: crate::entry::parse(&address).unwrap(),
            vault: MemoryVault::default(),
            directory: tempfile::TempDir::with_prefix("paapeos-android-attempt-").unwrap(),
        }
    }

    fn url(&self) -> String {
        self.entry.server.to_string()
    }

    fn attempt(&self, way: Way, kept: Option<&str>) -> Attempt {
        Attempt {
            entry: self.entry.clone(),
            given: Given::Asked,
            way,
            kept: kept.map(Into::into),
            now: false,
        }
    }

    async fn sign_in(&self, attempt: Attempt) -> Result<Came, Problem> {
        let wake = Wake::default();
        let (show, tell) = (|_| {}, |_| {});
        let came = sign_in(
            attempt,
            &self.vault,
            self.directory.path(),
            &wake,
            show,
            tell,
        );
        tokio::time::timeout(AT_ONCE, came).await.expect("at once")
    }

    /// The same, with what the client heard on the way, in its order: the
    /// newer versions, and the places of the pages shown. A person looks at
    /// each page.
    async fn heard(&self, attempt: Attempt) -> (Result<Came, Problem>, Vec<String>) {
        let heard = Mutex::new(Vec::new());
        let say = |what: String| heard.lock().unwrap().push(what);
        let wake = Wake::default();
        let came = sign_in(
            attempt,
            &self.vault,
            self.directory.path(),
            &wake,
            |screen| {
                say(screen.place().to_owned());
                wake.now();
            },
            |newer| say(newer.version.to_string()),
        );
        let came = tokio::time::timeout(AT_ONCE, came).await.expect("at once");
        (came, heard.into_inner().unwrap())
    }

    /// Asks for approval as Bo, and ends the application as Android does:
    /// with no word to it, while the code is on the screen.
    async fn ended_while_it_waits(&self) {
        let shown = Notify::new();
        let wake = Wake::default();
        let attempt = self.attempt(Way::Device("Bo".into()), None);
        let waits = sign_in(
            attempt,
            &self.vault,
            self.directory.path(),
            &wake,
            |screen| {
                assert!(matches!(screen, Screen::Approval { .. }), "{screen:?}");
                shown.notify_one();
            },
            |_| {},
        );
        tokio::select! {
            ended = waits => panic!("{ended:?}"),
            shown = tokio::time::timeout(AT_ONCE, shown.notified()) => shown.expect("the code"),
        }
    }

    /// The page that asks for a password with this name in it.
    fn page(&self, name: &str, refused: Option<Refused>) -> Came {
        Came::To(Box::new(Screen::Password {
            url: self.url(),
            name: name.into(),
            refused,
            now: false,
        }))
    }
}

fn typed(name: &str, password: &str) -> Way {
    Way::Password(PasswordSignIn {
        name: name.into(),
        password: password.into(),
        device: "paapeOS Android".into(),
    })
}

#[tokio::test]
async fn a_name_and_a_password_open_the_shell_with_no_other_device() {
    let lab = Lab::new(true).await;
    // The name of the last time waits in its field, and is sent to nobody.
    let asked = lab.sign_in(lab.attempt(Way::Known, Some("Bo"))).await;
    assert_eq!(asked.unwrap(), lab.page("Bo", None));
    assert!(lab.server.lock().unwrap().asked.is_empty());
    // From here on the address needs no typing again.
    let remembered = || place::load(lab.directory.path());
    assert_eq!(remembered(), Some(lab.entry.server.clone()));

    let wrong = lab
        .sign_in(lab.attempt(typed("Bo", "a short one"), None))
        .await;
    assert_eq!(wrong.unwrap(), lab.page("Bo", Some(Refused::Wrong)));
    assert_eq!(lab.vault.load(&lab.url()).unwrap(), None);

    let right = lab.sign_in(lab.attempt(typed("Bo", SECRET), None)).await;
    assert_eq!(right.unwrap(), Came::In(Some(CREDENTIAL.into())));
    assert_eq!(
        lab.vault.load(&lab.url()).unwrap().as_deref(),
        Some(CREDENTIAL)
    );
    let next = lab.sign_in(lab.attempt(Way::Known, None)).await;
    assert_eq!(next.unwrap(), Came::In(Some(CREDENTIAL.into())));

    // Sent once each time, and kept nowhere: the name is.
    assert_eq!(lab.server.lock().unwrap().typed.len(), 2);
    assert_eq!(
        place::load_name(lab.directory.path()).as_deref(),
        Some("Bo")
    );
    for file in std::fs::read_dir(lab.directory.path()).unwrap() {
        let path = file.unwrap().path();
        let kept = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(
            !kept.contains("walk") && !kept.contains("short"),
            "{path:?}"
        );
    }
}

#[tokio::test]
async fn a_server_where_nobody_has_a_password_is_signed_in_to_as_before() {
    let lab = Lab::new(false).await;
    let name = |name: &str| {
        Came::To(Box::new(Screen::Name {
            url: lab.url(),
            name: name.into(),
            wrong: false,
        }))
    };
    let asked = lab.sign_in(lab.attempt(Way::Known, None)).await;
    assert_eq!(asked.unwrap(), name(""));
    let asked = lab.sign_in(lab.attempt(Way::Asked, Some("Bo"))).await;
    assert_eq!(asked.unwrap(), name("Bo"));
    // The last one was taken back while the page was open.
    let asked = lab.sign_in(lab.attempt(typed("Bo", SECRET), None)).await;
    assert_eq!(asked.unwrap(), name("Bo"));
    assert!(lab.server.lock().unwrap().asked.is_empty());
    // With the name of the last time it asks to be let in by itself.
    lab.server.lock().unwrap().approved = true;
    let wake = Wake::default();
    let shown = Mutex::new(Vec::new());
    let came = sign_in(
        lab.attempt(Way::Known, Some("Bo")),
        &lab.vault,
        lab.directory.path(),
        &wake,
        |screen| {
            shown.lock().unwrap().push(screen);
            // The person comes back to the application.
            wake.now();
        },
        |_| {},
    );
    let came = tokio::time::timeout(AT_ONCE, came).await.expect("at once");
    assert_eq!(came.unwrap(), Came::In(Some(CREDENTIAL.into())));
    let shown = shown.into_inner().unwrap();
    assert!(
        matches!(&shown[..], [Screen::Approval { verification: Some(code), .. }] if code == "47"),
        "{shown:?}"
    );
    let asked = lab.server.lock().unwrap().asked.clone();
    assert!(
        asked.len() == 1 && asked[0].contains("name=Bo"),
        "{asked:?}"
    );
}

#[tokio::test]
async fn a_request_is_not_lost_when_android_ends_the_application() {
    for password in [false, true] {
        let lab = Lab::new(password).await;
        lab.ended_while_it_waits().await;
        assert_eq!(
            place::load(lab.directory.path()).as_ref(),
            Some(&lab.entry.server)
        );
        // Approved while the application is not there. Its next start goes to
        // the same server, and collects what was approved.
        lab.server.lock().unwrap().approved = true;
        let start = Attempt {
            given: Given::Remembered,
            ..lab.attempt(Way::Known, Some("Bo"))
        };
        let came = lab.sign_in(start).await.unwrap();
        assert_eq!(came, Came::In(Some(CREDENTIAL.into())));
        assert_eq!(
            lab.vault.load(&lab.url()).unwrap().as_deref(),
            Some(CREDENTIAL)
        );
        assert_eq!(lab.server.lock().unwrap().asked.len(), 1, "no other code");
        assert_eq!(auth::waiting(&lab.url(), &lab.vault), None);
    }
}

#[tokio::test]
async fn a_request_the_person_gave_up_does_not_come_back() {
    let lab = Lab::new(true).await;
    lab.ended_while_it_waits().await;
    assert!(auth::waiting(&lab.url(), &lab.vault).is_some());
    // Cancel: it is forgotten, and the page asks who signs in.
    auth::give_up(&lab.url(), &lab.vault);
    for way in [Way::Asked, Way::Known] {
        let asked = lab.sign_in(lab.attempt(way, Some("Bo"))).await;
        assert_eq!(asked.unwrap(), lab.page("Bo", None));
    }
    // Nor does it after another way in.
    lab.ended_while_it_waits().await;
    lab.sign_in(lab.attempt(typed("Bo", SECRET), None))
        .await
        .unwrap();
    assert_eq!(auth::waiting(&lab.url(), &lab.vault), None);
}

/// Any page may hold a link of a server. Whoever follows one sees the address
/// before anything asks for a password.
#[tokio::test]
async fn a_link_leads_to_the_address_before_a_password_is_asked_for() {
    let lab = Lab::new(true).await;
    let linked = Attempt {
        given: Given::Linked,
        ..lab.attempt(Way::Known, Some("Bo"))
    };
    assert_eq!(
        lab.sign_in(linked).await.unwrap(),
        Came::To(Box::new(Screen::Address {
            value: lab.url(),
            problem: None,
        }))
    );
    assert_eq!(place::load(lab.directory.path()), None);
    let server = lab.server.lock().unwrap();
    assert!(server.asked.is_empty() && server.typed.is_empty());
}

#[tokio::test]
async fn a_newer_client_is_told_before_anybody_is_asked_who_they_are() {
    let lab = Lab::new(true).await;
    let hands_out = |version: &str| {
        lab.server.lock().unwrap().android = Some(version.to_owned());
    };
    let known = || lab.attempt(Way::Known, None);
    // Nothing newer: an older server says nothing at all.
    assert_eq!(lab.heard(known()).await.1, [""; 0]);
    let own = crate::update::own_version().to_string();
    for same_or_older in [own.as_str(), "0.0.1", "not a version"] {
        hands_out(same_or_older);
        assert_eq!(lab.heard(known()).await.1, [""; 0], "{same_or_older}");
    }
    hands_out("99.1.0");
    let (came, heard) = lab.heard(known()).await;
    assert_eq!(came.unwrap(), lab.page("", None));
    assert_eq!(heard, ["99.1.0"]);
    // Any page may hold a link to a server: that one's word is not taken.
    let mut linked = known();
    linked.given = Given::Linked;
    assert_eq!(lab.heard(linked).await.1, [""; 0]);
    // Before the page that waits, too.
    lab.server.lock().unwrap().approved = true;
    let (came, heard) = lab.heard(lab.attempt(Way::Device("Bo".into()), None)).await;
    assert_eq!(came.unwrap(), Came::In(Some(CREDENTIAL.into())));
    assert_eq!(heard, ["99.1.0", "sign_in"]);
    // Whoever is signed in is offered it by the shell.
    assert_eq!(lab.heard(known()).await.1, [""; 0]);
}

#[tokio::test]
async fn a_server_that_no_longer_serves_this_client_says_which_one_it_hands_out() {
    let lab = Lab::new(false).await;
    {
        let mut server = lab.server.lock().unwrap();
        server.min_client = Some("99.0.0");
        server.android = Some("99.1.0".into());
    }
    let (came, heard) = lab.heard(lab.attempt(Way::Device("Bo".into()), None)).await;
    let problem = came.unwrap_err();
    assert!(
        matches!(problem, Problem::Failed(_) | Problem::Server { .. }),
        "{problem:?}"
    );
    assert_eq!(heard, ["99.1.0"]);
}

/// The authenticator app is on the same telephone: the person leaves for it,
/// and Android may end the application meanwhile.
#[tokio::test]
async fn a_code_after_the_password_is_not_lost_when_android_ends_the_application() {
    let lab = Lab::new(true).await;
    lab.server.lock().unwrap().second = true;
    let asked = lab
        .sign_in(lab.attempt(typed("Bo", SECRET), None))
        .await
        .unwrap();
    let Came::To(screen) = &asked else {
        panic!("{asked:?}")
    };
    let Screen::Code { asks, refused, .. } = &**screen else {
        panic!("{screen:?}")
    };
    assert_eq!((asks.name.as_str(), refused), ("Bo", &None));
    assert_eq!(lab.vault.load(&lab.url()).unwrap(), None);
    // The next start has the same page, and the password is asked by none.
    let start = || Attempt {
        given: Given::Remembered,
        ..lab.attempt(Way::Known, Some("Bo"))
    };
    assert_eq!(lab.sign_in(start()).await.unwrap(), asked);
    let with = |code: &str, recovery| {
        let way = Way::Code {
            asks: asks.clone(),
            typed: TypedCode(code.into()),
            recovery,
        };
        lab.attempt(way, None)
    };
    let wrong = lab.sign_in(with("BCDF-GHJK", true)).await.unwrap();
    let again = Screen::Code {
        url: lab.url(),
        asks: asks.clone(),
        recovery: true,
        refused: Some(CodeRefused::Wrong),
    };
    assert_eq!(wrong, Came::To(Box::new(again)));
    let right = lab.sign_in(with("123456", false)).await.unwrap();
    assert_eq!(right, Came::In(Some(CREDENTIAL.into())));
    assert_eq!(auth::asks_code(&lab.url(), &lab.vault), None);
    assert_eq!(lab.server.lock().unwrap().typed.len(), 1);

    // Over at the server: the password is typed again, now and at the next
    // start. Whoever went back is asked too.
    logout(&lab);
    lab.sign_in(lab.attempt(typed("Bo", SECRET), None))
        .await
        .unwrap();
    let over = lab.sign_in(with("late", false)).await.unwrap();
    assert_eq!(over, lab.page("Bo", Some(Refused::Over)));
    assert_eq!(
        lab.sign_in(start()).await.unwrap(),
        lab.page("Bo", None),
        "nothing waits any more"
    );
}

fn logout(lab: &Lab) {
    auth::logout(&lab.url(), &lab.vault).unwrap();
}

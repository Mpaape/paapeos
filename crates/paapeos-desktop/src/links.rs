//! Where an address opens: in the shell's own window, in a window of
//! paapeOS for a service the server declares, or in the system's browser.
//!
//! Only the server says what is a service: the addresses it lists in
//! `GET /api/v1/services` (their `url`) and `GET /api/v1/apps`. An address
//! opens in a window of its own only when it has the same scheme, host and
//! port as one of them and lies under its path; anything else goes to the
//! browser, and an address that is neither the web, mail nor the key of an
//! authenticator app is refused.

use crate::download::is_download;
use paapeos_client::Url;
use paapeos_core::forward_auth::ENTER;
use paapeos_core::model::App;
use paapeos_core::service::ServiceStatus;
use paapeos_core::session::ApplicationSignIn;
use std::sync::atomic::{AtomicBool, Ordering};

/// The path of the shell's link that signs this device out. The shell draws it
/// only for a client; the server serves nothing there, and no client asks it.
pub const SIGN_OUT: &str = "/shell/client/sign-out";

/// The path of the shell's link that changes the server, like [`SIGN_OUT`].
pub const CHANGE_SERVER: &str = "/shell/client/server";

/// The page of the server to which an application behind the reverse proxy
/// sends whoever has to sign in (ADR 85).
const CONTINUE: &str = "/login/continue";

/// The scheme of the address that hands a key to an authenticator app.
pub const AUTHENTICATOR: &str = "otpauth";

/// A service or web app the server declares, that opens in a window of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredApp {
    /// Its name, the window's title.
    pub name: String,
    /// Where it answers: the window opens here, and only addresses under it
    /// open in this window.
    pub url: Url,
    /// Names the shell's logos may be filed under, most likely first: the
    /// adapter and the id of a service, then its name.
    pub logo_names: Vec<String>,
}

impl DeclaredApp {
    /// Whether `address` lies under this app: same scheme, host and port,
    /// and a path under the app's own.
    #[must_use]
    pub fn covers(&self, address: &Url) -> bool {
        same_origin(&self.url, address) && under(self.url.path(), address.path())
    }

    /// The same app at `https`, when it was declared at `http` and at the port
    /// that goes without saying: a machine's other ports are other programs.
    fn over_tls(&self) -> Option<DeclaredApp> {
        if self.url.scheme() != "http" || self.url.port().is_some() {
            return None;
        }
        let mut url = self.url.clone();
        url.set_scheme("https").ok()?;
        Some(DeclaredApp {
            url,
            ..self.clone()
        })
    }

    /// Whether `address` is on this app's origin, where its window may go.
    #[must_use]
    pub fn same_origin(&self, address: &Url) -> bool {
        same_origin(&self.url, address)
    }
}

/// What the server declares.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    apps: Vec<DeclaredApp>,
}

impl Declared {
    /// The services and web apps the server listed. An entry without an
    /// address, with one that is not `http` or `https`, that carries a user
    /// name or password, or that is the server itself, is left out. One at
    /// `http` and at its usual port is also what its host answers at `https`:
    /// the server opens an application behind its sign-in there alone (ADR 92).
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_desktop::links::Declared;
    /// use paapeos_client::Url;
    ///
    /// let server = Url::parse("https://paapeos.homelab.example/")?;
    /// let declared = Declared::from_lists(&server, &[], &[]);
    /// assert!(declared.is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn from_lists(server: &Url, services: &[ServiceStatus], apps: &[App]) -> Declared {
        let mut found = Vec::new();
        for status in services {
            let info = &status.service;
            let mut logo_names = vec![info.adapter.clone(), info.id.clone()];
            logo_names.push(logo_name(&info.name));
            // Its own address, and the host that opens it in its place.
            let own = [info.url.as_deref(), status.found.opens.as_deref()];
            found.extend(
                own.into_iter()
                    .flatten()
                    .filter_map(acceptable)
                    .map(|url| DeclaredApp {
                        name: info.name.clone(),
                        url,
                        logo_names: unique(logo_names.clone()),
                    }),
            );
        }
        for app in apps {
            let own = [Some(app.url.as_str()), app.found.opens.as_deref()];
            found.extend(
                own.into_iter()
                    .flatten()
                    .filter_map(acceptable)
                    .map(|url| DeclaredApp {
                        name: app.name.clone(),
                        url,
                        logo_names: unique(vec![logo_name(&app.name)]),
                    }),
            );
        }
        let safer: Vec<DeclaredApp> = found.iter().filter_map(DeclaredApp::over_tls).collect();
        found.extend(safer);
        found.retain(|app| !same_origin(&app.url, server));
        Declared { apps: found }
    }

    /// Whether the server declares nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// The declared app that covers `address`: the one with the longest
    /// path when several do.
    #[must_use]
    pub fn find(&self, address: &Url) -> Option<&DeclaredApp> {
        self.apps
            .iter()
            .filter(|app| app.covers(address))
            .max_by_key(|app| app.url.path().len())
    }
}

/// Where an address opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// The server's own page, in the shell's window, at this path (with its
    /// query).
    Shell(String),
    /// A declared service or web app, in a window of its own, at this
    /// address.
    App {
        /// The app.
        app: DeclaredApp,
        /// The address to open in its window.
        address: Url,
    },
    /// Play on a gaming computer: the server's page
    /// `/games/computers/{id}/play?app=N`. It names what to play by the
    /// computer's id and the app's place in its list, never a host or a
    /// command; the program reads those from the API.
    Play {
        /// The computer's id.
        computer: String,
        /// The app's place among the computer's apps.
        app: usize,
    },
    /// The file at this path of the server (with its query), which the program
    /// downloads itself.
    Download(String),
    /// Sign this device out, once the person confirms it.
    SignOut,
    /// Ask for another server's address.
    ChangeServer,
    /// The system's browser (or mail program, or authenticator app).
    Browser(Url),
    /// Nothing: not an address a person should be sent to.
    Refused,
}

/// Where `address`, a link the shell or a service window follows, opens.
/// `server` is the server's address, `local` the origin the shell is drawn
/// from inside the program.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::links::{decide, Declared, Destination};
/// use paapeos_client::Url;
///
/// let server = Url::parse("https://paapeos.homelab.example/")?;
/// let local = Url::parse("paapeos://localhost/")?;
/// let nothing = Declared::default();
/// assert_eq!(
///     decide("https://paapeos.homelab.example/sessions", &server, &local, &nothing),
///     Destination::Shell("/sessions".into()),
/// );
/// assert!(matches!(
///     decide("https://example.org/", &server, &local, &nothing),
///     Destination::Browser(_),
/// ));
/// assert_eq!(decide("file:///etc/passwd", &server, &local, &nothing), Destination::Refused);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn decide(address: &str, server: &Url, local: &Url, declared: &Declared) -> Destination {
    let Ok(url) = Url::parse(address.trim()) else {
        return Destination::Refused;
    };
    if same_origin(&url, local) || same_origin(&url, server) && under(server.path(), url.path()) {
        let base = if same_origin(&url, local) {
            "/"
        } else {
            server.path()
        };
        let rest = url
            .path()
            .get(base.trim_end_matches('/').len()..)
            .unwrap_or_default();
        let mut path = if rest.starts_with('/') {
            rest.to_string()
        } else {
            format!("/{rest}")
        };
        if let Some(query) = url.query() {
            path.push('?');
            path.push_str(query);
        }
        return own_step(&path).unwrap_or(Destination::Shell(path));
    }
    match url.scheme() {
        "http" | "https" => {}
        "mailto" => return Destination::Browser(plain_mail(url)),
        // The key of a second factor (ADR 90), for the authenticator app.
        AUTHENTICATOR if url.host_str() == Some("totp") => return Destination::Browser(url),
        _ => return Destination::Refused,
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Destination::Refused;
    }
    match declared.find(&url) {
        Some(app) => Destination::App {
            app: app.clone(),
            address: url,
        },
        None => Destination::Browser(url),
    }
}

/// What the program does itself at `path`, a path and query of the server,
/// instead of showing the server's page. `None` for a page.
#[must_use]
pub fn own_step(path: &str) -> Option<Destination> {
    match path.split(['?', '#']).next().unwrap_or_default() {
        SIGN_OUT => Some(Destination::SignOut),
        CHANGE_SERVER => Some(Destination::ChangeServer),
        _ if is_download(path) => Some(Destination::Download(path.to_string())),
        _ => play_of(path),
    }
}

/// The play page's path, with an app, as a [`Destination::Play`]. Without an
/// app there is nothing to start, and the page itself is shown.
fn play_of(path: &str) -> Option<Destination> {
    let (path, query) = path.split_once('?')?;
    let computer = path
        .strip_prefix("/games/computers/")?
        .strip_suffix("/play")?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if computer.is_empty() || !computer.chars().all(plain) {
        return None;
    }
    let app = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("app="))?;
    Some(Destination::Play {
        computer: computer.to_string(),
        app: app.parse().ok()?,
    })
}

/// How the engine asked to show an address in a service's window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// The window itself would go there (a link, `location`, a meta
    /// refresh, a redirect; on Linux and macOS a frame inside it too).
    Navigation(Gesture),
    /// The page asked for a new window (`target=_blank`, `window.open`).
    NewWindow(Gesture),
}

/// Whether a person's gesture started a request, as far as the engine says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    /// A click or a key: `WebView2` says so (`IsUserInitiated`).
    Person,
    /// The page's own script, a timer or a refresh: `WebView2` says so.
    Page,
    /// The engine does not say (`WebKitGTK` and `WKWebView` through `wry`).
    Unknown,
}

/// What a service's window does with an address it is asked to show.
// A step is decided and used at once, never kept: its size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Show it here, in the service's window.
    Stay,
    /// Neither show it nor open it anywhere.
    Cancel,
    /// Not here: open it there.
    Open(Destination),
}

/// What a service's window does with `address`: it stays on its own origin
/// (and on the blank, `srcdoc` and same-origin `blob:` documents its frames
/// use); anything else is cancelled unless a person asked for a new window, which
/// opens as a link of the shell would, except that the shell's own pages
/// open in the browser, never inside a service's window, and the local
/// origin is refused. A page never sends the person anywhere on its own:
/// no browser tab, no window, no mail program opens without a gesture.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::links::{in_service, Ask, Declared, Gesture, Step};
/// use paapeos_client::Url;
///
/// let server = Url::parse("https://paapeos.homelab.example/")?;
/// let local = Url::parse("paapeos://localhost/")?;
/// let declared = Declared::default();
/// let app = paapeos_desktop::links::DeclaredApp {
///     name: "Grafana".into(),
///     url: Url::parse("https://grafana.homelab.example/")?,
///     logo_names: Vec::new(),
/// };
/// let away = "https://example.org/";
/// let page = Ask::Navigation(Gesture::Page);
/// assert_eq!(in_service(&app, away, page, &server, &local, &declared), Step::Cancel);
/// let click = Ask::NewWindow(Gesture::Person);
/// assert!(matches!(in_service(&app, away, click, &server, &local, &declared), Step::Open(_)));
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn in_service(
    app: &DeclaredApp,
    address: &str,
    ask: Ask,
    server: &Url,
    local: &Url,
    declared: &Declared,
) -> Step {
    let Ok(url) = Url::parse(address.trim()) else {
        // What cannot be read cannot be checked: it goes nowhere.
        return Step::Cancel;
    };
    let (gesture, new_window) = match ask {
        Ask::Navigation(gesture) => (gesture, false),
        Ask::NewWindow(gesture) => (gesture, true),
    };
    if !new_window && frame_document(app, &url) {
        return Step::Stay;
    }
    if !new_window || gesture != Gesture::Person {
        return Step::Cancel;
    }
    if app.same_origin(&url) {
        // A window the service opens on its own origin is another window
        // of the same service.
        return if new_window {
            Step::Open(Destination::App {
                app: app.clone(),
                address: url,
            })
        } else {
            Step::Stay
        };
    }
    Step::Open(match decide(address, server, local, declared) {
        // A service's page starts no program, saves no file with the
        // device's credential and signs nobody out.
        Destination::Shell(_)
        | Destination::Play { .. }
        | Destination::Download(_)
        | Destination::SignOut
        | Destination::ChangeServer => {
            if same_origin(&url, local) {
                Destination::Refused
            } else {
                Destination::Browser(url)
            }
        }
        // Only paapeOS hands out a key, on its own page.
        Destination::Browser(url) if url.scheme() == AUTHENTICATOR => Destination::Refused,
        other => other,
    })
}

/// What the window of `app` asks to be let in with, when the application sent
/// it to sign in at `server`: `address` is the server's own page for that, and
/// the page to come back to is of the application itself. `None` for any other
/// address, which the window may not show.
///
/// The window never shows a page of the server, nor holds its credential: the
/// program asks for it (`POST /api/v1/session/application`), and loads the
/// answer when it is an [`entrance`] of the same application.
///
/// # Examples
///
/// ```
/// use paapeos_desktop::links::{sign_in_asked, DeclaredApp};
/// use paapeos_client::Url;
///
/// let server = Url::parse("https://paapeos.homelab.example/")?;
/// let app = DeclaredApp {
///     name: "Tasks".into(),
///     url: Url::parse("https://tasks.homelab.example/")?,
///     logo_names: Vec::new(),
/// };
/// let page = "https://paapeos.homelab.example/login/continue?try=abc&to=https%3A//";
/// let own = sign_in_asked(&app, &format!("{page}tasks.homelab.example/week"), &server);
/// assert_eq!(own.unwrap().to, "https://tasks.homelab.example/week");
/// assert!(sign_in_asked(&app, &format!("{page}notes.homelab.example/"), &server).is_none());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn sign_in_asked(app: &DeclaredApp, address: &str, server: &Url) -> Option<ApplicationSignIn> {
    let url = Url::parse(address.trim()).ok()?;
    let page = url.path().strip_prefix(server.path().trim_end_matches('/'));
    if !same_origin(&url, server) || page != Some(CONTINUE) {
        return None;
    }
    // A window that keeps no cookie would go round for ever.
    if url.query_pairs().any(|(key, _)| key == "problem") {
        return None;
    }
    let attempt = said_once(&url, "try")?;
    let to = way_back(app, &url)?;
    Some(ApplicationSignIn { to, attempt })
}

/// The page of `app` that its window was opening, when the application sent it
/// to sign in at `address` and the program cannot answer there: the page is of
/// a server that this device knows by another address, or says that the window
/// kept no cookie. The person may still sign in for it in their browser.
///
/// ```
/// use paapeos_desktop::links::{sign_in_elsewhere, DeclaredApp};
/// use paapeos_client::Url;
///
/// let app = DeclaredApp {
///     name: "Tasks".into(),
///     url: Url::parse("https://tasks.homelab.example/")?,
///     logo_names: Vec::new(),
/// };
/// let page = "https://other.homelab.example/login/continue?try=abc&to=https%3A//";
/// let own = sign_in_elsewhere(&app, &format!("{page}tasks.homelab.example/week"));
/// assert_eq!(own.as_deref(), Some("https://tasks.homelab.example/week"));
/// assert_eq!(sign_in_elsewhere(&app, &format!("{page}evil.example/")), None);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[must_use]
pub fn sign_in_elsewhere(app: &DeclaredApp, address: &str) -> Option<String> {
    let url = acceptable(address)?;
    url.path()
        .ends_with(CONTINUE)
        .then(|| way_back(app, &url))?
}

/// The page to come back to that `url`, a page to sign in at, names: of `app`
/// alone.
fn way_back(app: &DeclaredApp, url: &Url) -> Option<String> {
    let to = said_once(url, "to")?;
    app.same_origin(&acceptable(&to)?).then_some(to)
}

/// What the query of `url` says of `name`; one that is there twice says
/// nothing.
fn said_once(url: &Url, name: &str) -> Option<String> {
    let mut values = url.query_pairs().filter(|(key, _)| key == name);
    let (_, value) = values.next()?;
    values.next().is_none().then(|| value.into_owned())
}

/// What a service's window has shown, as far as the program sees. The engines
/// do not agree on the address of a window whose first page was stopped on its
/// way, so the program keeps account itself of where it let the window go.
#[derive(Debug)]
pub struct Shown {
    opening: Url,
    entered: AtomicBool,
    page: AtomicBool,
    asked: AtomicBool,
}

impl Shown {
    /// Of a window that is opening `address`.
    #[must_use]
    pub fn new(address: &Url) -> Shown {
        Shown {
            opening: address.clone(),
            entered: AtomicBool::new(false),
            page: AtomicBool::new(false),
            asked: AtomicBool::new(false),
        }
    }

    /// The window is let go on to `address`. Its first address, which some
    /// engines ask about too, and the way in with a ticket are no page yet;
    /// whatever follows a ticket is.
    pub fn goes_to(&self, address: &str) {
        let Ok(url) = Url::parse(address.trim()) else {
            return;
        };
        if url.path() == ENTER {
            self.entered.store(true, Ordering::SeqCst);
        } else if self.entered.load(Ordering::SeqCst)
            || matches!(url.scheme(), "http" | "https") && url != self.opening
        {
            self.page.store(true, Ordering::SeqCst);
        }
    }

    /// Whether it has shown nothing yet.
    #[must_use]
    pub fn nothing(&self) -> bool {
        !self.page.load(Ordering::SeqCst)
    }

    /// Whether this is the first time that it asks to be let in, with nothing
    /// shown: that is still the opening that the person asked for, and counts
    /// for no other.
    pub fn first_ask(&self) -> bool {
        !self.asked.swap(true, Ordering::SeqCst) && self.nothing()
    }
}

/// `address`, which the server answered to [`sign_in_asked`], when the window
/// of `app` may go there: the path of its own host that takes a ticket.
#[must_use]
pub fn entrance(app: &DeclaredApp, address: &str) -> Option<Url> {
    let url = acceptable(address)?;
    (url.scheme() == "https" && app.same_origin(&url) && url.path() == ENTER).then_some(url)
}

/// Whether `url` is a document a service's window shows in place: its own
/// origin, a blank or `srcdoc` frame, or a `blob:` of its own origin.
fn frame_document(app: &DeclaredApp, url: &Url) -> bool {
    match url.scheme() {
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        "blob" => Url::parse(url.path()).is_ok_and(|inner| app.same_origin(&inner)),
        _ => app.same_origin(url),
    }
}

/// How many windows and browser tabs may open in a while: a page, the
/// shell's or a service's, cannot open them without end.
#[derive(Debug, Clone)]
pub struct Pace {
    most: usize,
    per: std::time::Duration,
    opened: std::collections::VecDeque<std::time::Instant>,
}

impl Pace {
    /// At most `most` openings in any span of `per`.
    #[must_use]
    pub fn new(most: usize, per: std::time::Duration) -> Pace {
        Pace {
            most,
            per,
            opened: std::collections::VecDeque::new(),
        }
    }

    /// Whether one more may open at `now`; counts it when it may.
    pub fn allow(&mut self, now: std::time::Instant) -> bool {
        while self
            .opened
            .front()
            .is_some_and(|first| now.saturating_duration_since(*first) >= self.per)
        {
            self.opened.pop_front();
        }
        if self.opened.len() >= self.most {
            return false;
        }
        self.opened.push_back(now);
        true
    }
}

/// How an address is told in a message: its origin only, since a path or
/// a query can carry a secret (a token in a link, a reset code).
#[must_use]
pub fn shown(url: &Url) -> String {
    let origin = url.origin();
    if origin.is_tuple() {
        origin.ascii_serialization()
    } else {
        format!("a {}: address", url.scheme())
    }
}

/// A `mailto:` address with only its recipient, `subject` and `body`: a
/// page must not make the mail program attach a file (`attach=`) or copy
/// someone in.
fn plain_mail(mut url: Url) -> Url {
    let kept: Vec<&str> = url
        .query()
        .unwrap_or_default()
        .split('&')
        .filter(|pair| {
            let name = pair.split('=').next().unwrap_or_default();
            name.eq_ignore_ascii_case("subject") || name.eq_ignore_ascii_case("body")
        })
        .collect();
    let query = kept.join("&");
    url.set_query((!query.is_empty()).then_some(query.as_str()));
    url
}

fn acceptable(text: &str) -> Option<Url> {
    let url = Url::parse(text.trim()).ok()?;
    let fine = matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none();
    fine.then_some(url)
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

/// Whether `path` is `base` or lies under it, by whole segments.
fn under(base: &str, path: &str) -> bool {
    let base = base.trim_end_matches('/');
    path == base || path.starts_with(&format!("{base}/"))
}

/// A name as the shell's logo files are named: lower case, letters and
/// digits only.
fn logo_name(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn unique(names: Vec<String>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for name in names {
        let name = name.trim().to_ascii_lowercase();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            && !kept.contains(&name)
        {
            kept.push(name);
        }
    }
    kept
}

#[cfg(test)]
mod tests;

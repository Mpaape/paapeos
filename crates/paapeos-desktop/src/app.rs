//! The windows: the shell's, drawn from the local origin through the
//! proxy, the program's own pages in it before the shell opens, and one
//! window per service the person opens. Every rule is in the library; this
//! module only wires them to `tao` and `wry`.

use crate::{icon, outside};
use paapeos_cli::trust::store::Authority;
use paapeos_client::reports;
use paapeos_client::{Client, Url};
use paapeos_core::failure::{self, Report};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::session::{ApplicationSignIn, PasswordSignIn};
use paapeos_desktop::attempt::Owed;
use paapeos_desktop::config::{is_loopback, typed_address, Options, Settings};
use paapeos_desktop::download::{self, Cancel, Saved};
use paapeos_desktop::failure::{Desk, Failure};
use paapeos_desktop::links::{
    decide, in_service, sign_in_asked, sign_in_elsewhere, Ask, Declared, DeclaredApp, Destination,
    Pace, Shown, Step,
};
use paapeos_desktop::page::{
    bar_action, message_from, native_navigation, progress, render, service_areas, service_bar_page,
    take_native_navigation, BarAction, BarRect, Download, Message, Play, Screen, OWN_PAGE,
};
use paapeos_desktop::place::{Area, Placement};
use paapeos_desktop::profile;
use paapeos_desktop::proxy::{
    admit, local_origin, Answer, Incoming, Proxy, Texts, SCHEME, SHELL_WEBVIEW,
};
use paapeos_desktop::signin::{
    self, AsksCode, CodeError, Credential, PasswordError, Refused, SignInError, SignedOut,
    Standing, Start, TypedCode, Wake,
};
use paapeos_desktop::stream::{self, Next, Places};
use paapeos_desktop::vault::{Keeper, Kept, SystemVault};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Fullscreen, Window, WindowBuilder, WindowId};
use wry::{
    http, NewWindowResponse, PageLoadEvent, PermissionResponse, WebContext, WebView, WebViewBuilder,
};

/// How long the shell's requests may take: longer than the command's, a
/// page waits for its slowest service.
const PAGE_TIMEOUT: Duration = Duration::from_secs(30);

/// How many windows and browser tabs may open in ten seconds: more than a
/// person clicks, fewer than a page that opens them in a loop.
const OPENINGS: usize = 5;

/// How often a computer being woken is asked about again, and for how long:
/// a little more than the longest wait the server allows.
const PLAY_EVERY: Duration = Duration::from_secs(3);
const PLAY_LONGEST: Duration = Duration::from_secs(16 * 60);

/// What the program's tasks and handlers ask the window's loop to do.
#[derive(Debug)]
enum UserEvent {
    /// Show one of the program's own pages.
    Show(Screen),
    /// The server's certificate is signed by an authority this computer does
    /// not know: the one it says is the house's, to compare.
    Untrusted(Authority),
    /// What an attempt to reach the server came to, for the attempt of this
    /// number.
    Reached(u64, Box<UserEvent>),
    /// What became of sending a report.
    Reported(Result<(), paapeos_client::ClientError>),
    /// Signed in, or no sign-in needed: open the shell.
    Shell(Option<Credential>),
    /// Signed in; the vault could not keep the credential.
    SignedInForThisRun(Credential),
    /// What the server declares, read again.
    Declared(Declared),
    /// The server refused a request of the shell.
    Refused,
    /// The shell of the attempt of this number no longer stands with the
    /// server as it did when it opened.
    Checked(u64, Standing),
    /// A program page's message.
    Message(Message),
    /// Load this path of the shell in the main window.
    Load(String),
    /// Somewhere a link of the shell should go.
    Go(Destination),
    /// Somewhere a service's window sends a person who asked.
    FromService(Destination),
    /// A service's logo, found for its window.
    Logo(WindowId, Vec<u8>),
    /// The bar of a service's window asked to return to paapeOS or to close it.
    ServiceBar(WindowId, BarAction),
    /// The application of a service's window sent it to sign in here.
    SignIn(WindowId, DeclaredApp, ApplicationSignIn),
    /// Where that window goes on to; without an answer, the page it was
    /// opening is for the system's browser.
    Entrance(WindowId, Result<Url, String>),
    /// What became of reading a computer to play on, for the page of this
    /// number.
    Play(u64, Next),
    /// How far a download got, unless it was cancelled: what arrived, of how
    /// much.
    Progress(Cancel, u64, Option<u64>),
    /// How a download ended.
    Downloaded(Cancel, Result<Saved, download::Failure>),
    /// This device signed out.
    SignedOut(Option<SignedOut>),
}

/// Each shell webview has its own credential-bearing proxy slot. A retired
/// webview's callbacks cannot see the proxy of the next server.
type ProxySlot = Arc<RwLock<Option<Arc<Proxy>>>>;

/// What the handlers read, from whichever thread calls them.
struct Shared {
    server: RwLock<Option<Url>>,
    declared: RwLock<Declared>,
    proxy: RwLock<ProxySlot>,
    /// The program's own page is being shown: the web view may go to it.
    own_page: AtomicBool,
    /// The exact native document the program is about to load.
    native_pending: RwLock<Option<String>>,
    /// The program's own page has loaded: the document it replaced is gone,
    /// and only now may the page speak to the program.
    own_loaded: AtomicBool,
    events: Mutex<EventLoopProxy<UserEvent>>,
}

impl Shared {
    fn send(&self, event: UserEvent) {
        let events = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = events.send_event(event);
    }

    fn server(&self) -> Option<Url> {
        read(&self.server).clone()
    }

    fn declared(&self) -> Declared {
        read(&self.declared).clone()
    }

    fn proxy(&self) -> Option<Arc<Proxy>> {
        read(&read(&self.proxy)).clone()
    }
}

fn read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn next_proxy_slot(previous: &RwLock<ProxySlot>) -> ProxySlot {
    *write(&read(previous)) = None;
    Arc::new(RwLock::new(None))
}

/// A service's window: the client's bar and the service's page, in two web
/// views of their own.
struct AppWindow {
    webview: WebView,
    bar: WebView,
    window: Window,
    shown: Arc<Shown>,
}

impl AppWindow {
    /// Keeps the bar at the top of the window and the page under it, as high
    /// as what is left.
    fn fit(&self) {
        let scale = self.window.scale_factor();
        let size = self.window.inner_size().to_logical::<f64>(scale);
        let areas = service_areas(size.width, size.height);
        let _ = self.bar.set_bounds(rect(areas.bar));
        let _ = self.webview.set_bounds(rect(areas.page));
    }
}

/// A rectangle of the client's window for `wry`.
fn rect(area: BarRect) -> wry::Rect {
    wry::Rect {
        position: LogicalPosition::new(area.x, area.y).into(),
        size: LogicalSize::new(area.width, area.height).into(),
    }
}

/// The shell that is open.
struct Session {
    /// `None` on a server that lets everybody in.
    credential: Option<Credential>,
}

/// How a server that asks for a sign-in is signed in to.
enum Way {
    /// As the server offers: a page asks for a name and a password, or a code
    /// is shown for another device to approve.
    Offered,
    /// With what the person typed on that page.
    Password(PasswordSignIn),
    /// With the code typed for the sign-in that waits for one, a recovery
    /// code when the last says so.
    Code(AsksCode, TypedCode, bool),
    /// With another device, which the person chose.
    Device,
}

/// The program's state, owned by the window's loop.
struct App {
    settings: Settings,
    url: Option<String>,
    runtime: tokio::runtime::Runtime,
    shared: Arc<Shared>,
    keeper: Arc<Keeper>,
    i18n: Arc<I18n>,
    lang: Lang,
    window: Window,
    webview: WebView,
    _context: WebContext,
    /// Where the web views keep their data.
    profiles: PathBuf,
    /// The shell's folder now: one per server (`profile::shell_dir`).
    shell_profile: PathBuf,
    /// The services' windows' own context: the local scheme is never
    /// registered on it, so no service page can reach the forwarder.
    services: WebContext,
    apps: HashMap<WindowId, AppWindow>,
    waiting: Option<Credential>,
    /// `None` until the shell opens, and from when it is left for good: what
    /// the server refuses then says nothing.
    session: Option<Session>,
    /// The server began to ask for a sign-in while its shell was open.
    asks_now: bool,
    /// The sign-in whose page asks for a code, and whether for a recovery code.
    code: Option<(AsksCode, bool)>,
    /// The house's authority on the page that asks to compare it.
    offered: Option<Authority>,
    normal: Placement,
    /// The number of the last attempt to reach the server: what an older one
    /// comes to is ignored.
    attempt: u64,
    /// That attempt is not over yet.
    connecting: bool,
    /// The attempt itself, to end it.
    trying: Option<tokio::task::JoinHandle<()>>,
    /// Has its wait for an approval ask the server at once.
    wake: Wake,
    /// The name last typed, for the page that asks for it again.
    name: String,
    /// What an attempt came to while the person looks at a report.
    held: Option<UserEvent>,
    desk: Desk,
    checking: Arc<AtomicBool>,
    /// Windows and browser tabs open at a bounded pace, whatever a page
    /// asks: the shell's links on one count, the services' on another, so
    /// a service cannot use up the shell's.
    pace: Pace,
    service_pace: Pace,
    /// The number of the page now shown: a computer read for an earlier one
    /// starts nothing.
    page: Arc<AtomicU64>,
    /// What the person last asked to play: the computer and the app's place.
    play: Option<(String, usize)>,
    /// The file the person last asked to download, by its path on the server.
    file: String,
    /// Stops the download under way. What a stopped one still says is
    /// ignored by it.
    download: Cancel,
}

/// Opens paapeOS. Returns only when it cannot start; the window's loop
/// ends the process itself.
pub fn run(options: &Options, settings: Settings) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?;
    let i18n = Arc::new(I18n::load().map_err(|error| error.to_string())?);
    let lang = settings.language();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let shared = Arc::new(Shared {
        server: RwLock::new(None),
        declared: RwLock::new(Declared::default()),
        proxy: RwLock::new(Arc::new(RwLock::new(None))),
        own_page: AtomicBool::new(true),
        native_pending: RwLock::new(None),
        own_loaded: AtomicBool::new(false),
        events: Mutex::new(event_loop.create_proxy()),
    });

    let window_file = settings.window_file();
    let kept = Placement::load(&window_file).unwrap_or(Placement {
        x: 0,
        y: 0,
        width: 1280,
        height: 800,
        maximized: false,
        fullscreen: false,
    });
    let screens: Vec<Area> = event_loop
        .available_monitors()
        .map(|monitor| {
            let scale = monitor.scale_factor();
            let position = monitor.position().to_logical::<i32>(scale);
            let size = monitor.size().to_logical::<u32>(scale);
            Area {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect();
    let fitted = kept.fit(&screens);
    let mut builder = WindowBuilder::new()
        .with_title("paapeOS")
        .with_window_icon(icon::own())
        .with_inner_size(LogicalSize::new(fitted.size.0, fitted.size.1))
        .with_min_inner_size(LogicalSize::new(
            paapeos_desktop::place::MIN_WIDTH,
            paapeos_desktop::place::MIN_HEIGHT,
        ))
        .with_maximized(fitted.maximized);
    if let Some((x, y)) = fitted.position {
        builder = builder.with_position(LogicalPosition::new(x, y));
    }
    if fitted.fullscreen || options.fullscreen {
        builder = builder.with_fullscreen(Some(Fullscreen::Borderless(None)));
    }
    let window = builder
        .build(&event_loop)
        .map_err(|error| format!("cannot open a window: {error}"))?;

    let profiles = settings
        .profiles()
        .ok_or("this system names no local data directory; pass --data-dir")?;
    let shell_profile = match settings
        .url
        .as_deref()
        .and_then(|url| settings.client_config(url).ok())
    {
        Some(config) => profile::shell_dir(&profiles, config.base()),
        None => profile::first_run_dir(&profiles),
    };
    let services_profile = profile::services_dir(&profiles);
    for dir in [&shell_profile, &services_profile] {
        profile::prepare(dir)
            .map_err(|error| format!("cannot prepare {}: {error}", dir.display()))?;
    }
    let mut context = WebContext::new(Some(shell_profile.clone()));
    let webview = main_webview(
        &window,
        &mut context,
        &shared,
        read(&shared.proxy).clone(),
        runtime.handle().clone(),
    )
    .map_err(|error| format!("cannot start the system's webview: {error}"))?;

    let mut app = App {
        url: settings.url.clone(),
        settings,
        runtime,
        shared,
        keeper: Arc::new(Keeper::new(Box::new(SystemVault))),
        i18n,
        lang,
        window,
        webview,
        _context: context,
        shell_profile,
        services: WebContext::new(Some(services_profile)),
        apps: HashMap::new(),
        waiting: None,
        session: None,
        asks_now: false,
        code: None,
        offered: None,
        normal: Placement {
            x: fitted.position.map_or(0, |p| p.0),
            y: fitted.position.map_or(0, |p| p.1),
            width: fitted.size.0,
            height: fitted.size.1,
            maximized: false,
            fullscreen: false,
        },
        attempt: 0,
        connecting: false,
        trying: None,
        wake: Wake::default(),
        name: String::new(),
        held: None,
        desk: Desk::open(
            reports::App::new(
                failure::Client::Desktop,
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
            ),
            Some(profiles.join("reports")),
        ),
        profiles,
        checking: Arc::new(AtomicBool::new(false)),
        pace: Pace::new(OPENINGS, Duration::from_secs(10)),
        service_pace: Pace::new(OPENINGS, Duration::from_secs(10)),
        page: Arc::default(),
        play: None,
        file: String::new(),
        download: Cancel::default(),
    };
    app.begin();

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(event) => app.on_event(event, target),
            Event::WindowEvent {
                window_id, event, ..
            } if window_id == app.window.id() => match event {
                WindowEvent::CloseRequested => {
                    app.save_place(&window_file);
                    *control_flow = ControlFlow::Exit;
                }
                WindowEvent::Moved(_) | WindowEvent::Resized(_) => app.track_place(),
                // Whoever comes back may have approved this device meanwhile.
                WindowEvent::Focused(true) => app.wake.now(),
                _ => {}
            },
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resized(_),
                ..
            } => {
                if let Some(service) = app.apps.get(&window_id) {
                    service.fit();
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                app.apps.remove(&window_id);
            }
            _ => {}
        }
    })
}

/// The shell's webview: the local scheme answered by the proxy, links
/// decided by the rules, and the program's pages' messages read.
fn main_webview(
    window: &Window,
    context: &mut WebContext,
    shared: &Arc<Shared>,
    slot: ProxySlot,
    runtime: tokio::runtime::Handle,
) -> wry::Result<WebView> {
    let protocol = shared.clone();
    let navigation = shared.clone();
    let new_window = shared.clone();
    let messages = shared.clone();
    let loads = shared.clone();
    let builder = WebViewBuilder::new_with_web_context(context)
        .with_id(SHELL_WEBVIEW)
        .with_asynchronous_custom_protocol(SCHEME.into(), move |webview, request, responder| {
            let address = request.uri().to_string();
            let incoming = Incoming::from_http(request);
            // Only the shell's own web view, only to and from the local
            // origin, and a write only with its Origin: anything else
            // would act with the device's credential.
            let admitted = admit(
                webview,
                &incoming.method,
                &address,
                &incoming.headers,
                &local_origin(),
            );
            if admitted.is_err() {
                responder.respond(respond(&Answer {
                    status: 403,
                    headers: Vec::new(),
                    body: Vec::new(),
                    refused: false,
                }));
                return;
            }
            let Some(proxy) = read(&slot).clone() else {
                responder.respond(respond(&Answer {
                    status: 503,
                    headers: Vec::new(),
                    body: Vec::new(),
                    refused: false,
                }));
                return;
            };
            let shared = protocol.clone();
            runtime.spawn(async move {
                let answer = proxy.forward(incoming).await;
                if answer.refused {
                    shared.send(UserEvent::Refused);
                }
                responder.respond(respond(&answer));
            });
        })
        .with_navigation_handler(move |url| {
            if take_native_navigation(&mut write(&navigation.native_pending), &url) {
                return true;
            }
            if url == OWN_PAGE && !cfg!(windows) {
                return navigation.own_page.load(Ordering::SeqCst);
            }
            let local = local_origin();
            let Some(server) = navigation.server() else {
                return false;
            };
            match decide(&url, &server, &local, &navigation.declared()) {
                Destination::Shell(path) => {
                    if url.starts_with(local.as_str()) {
                        return true;
                    }
                    navigation.send(UserEvent::Load(path));
                    false
                }
                other => {
                    navigation.send(UserEvent::Go(other));
                    false
                }
            }
        })
        .with_new_window_req_handler(move |url, _| {
            let local = local_origin();
            if let Some(server) = new_window.server() {
                match decide(&url, &server, &local, &new_window.declared()) {
                    Destination::Shell(path) => new_window.send(UserEvent::Load(path)),
                    other => new_window.send(UserEvent::Go(other)),
                }
            }
            NewWindowResponse::Deny
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, PageLoadEvent::Finished)
                && url == OWN_PAGE
                && loads.own_page.load(Ordering::SeqCst)
            {
                loads.own_loaded.store(true, Ordering::SeqCst);
            }
        })
        .with_ipc_handler(move |request: http::Request<String>| {
            // Only the program's own pages may speak, once loaded: the
            // shell and the services have nothing to say to the program.
            let page = request.uri().to_string();
            let loaded = messages.own_loaded.load(Ordering::SeqCst);
            if let Some(message) = message_from(&page, loaded, request.body()) {
                messages.send(UserEvent::Message(message));
            }
        })
        .with_permission_handler(refuse_permission)
        .with_devtools(cfg!(debug_assertions));
    build(builder, window)
}

/// No page, the shell's or a service's, gets the camera, the microphone,
/// the place, notifications, the clipboard or any other permission: the
/// program asks nobody and grants nothing.
fn refuse_permission(_: wry::PermissionKind) -> PermissionResponse {
    PermissionResponse::Deny
}

#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
))]
fn build(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    match window.default_vbox() {
        Some(vbox) => builder.build_gtk(vbox),
        None => Err(wry::Error::InitScriptError),
    }
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
)))]
fn build(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    builder.build(window)
}

/// A child web view of `window`, at the bounds it was given.
#[cfg(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
))]
fn build_child(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    use tao::platform::unix::WindowExtUnix;
    use wry::WebViewBuilderExtUnix;
    match window.default_vbox() {
        Some(vbox) => builder.build_gtk(vbox),
        None => Err(wry::Error::InitScriptError),
    }
}

/// A child web view of `window`, at the bounds it was given.
#[cfg(not(any(
    target_os = "linux",
    target_os = "dragonfly",
    target_os = "freebsd",
    target_os = "netbsd",
    target_os = "openbsd",
)))]
fn build_child(builder: WebViewBuilder<'_>, window: &Window) -> wry::Result<WebView> {
    builder.build_as_child(window)
}

fn respond(answer: &Answer) -> http::Response<Vec<u8>> {
    let mut response = http::Response::builder().status(answer.status);
    for (name, value) in &answer.headers {
        response = response.header(name.as_str(), value.as_str());
    }
    response
        .body(answer.body.clone())
        .unwrap_or_else(|_| http::Response::new(Vec::new()))
}

impl App {
    /// Offers what waits from an earlier start, then goes to the server.
    /// Without a server nothing could be sent, so nothing is offered.
    fn begin(&mut self) {
        match self.url.clone() {
            Some(url) => match self.desk.offer() {
                Some(sheet) => self.show(Screen::Report(sheet)),
                None => self.connect(url, false),
            },
            None => self.show(Screen::Address {
                value: String::new(),
                problem: None,
            }),
        }
    }

    fn show(&mut self, screen: Screen) {
        match &screen {
            Screen::Failure(failure) => {
                if !self.desk.failed(failure) {
                    return;
                }
            }
            Screen::Report(_) => {}
            other => self.desk.visit(place_of(other)),
        }
        self.code = match &screen {
            Screen::Code { asks, recovery, .. } => Some((asks.clone(), *recovery)),
            _ => None,
        };
        self.page.fetch_add(1, Ordering::SeqCst);
        self.shared.own_loaded.store(false, Ordering::SeqCst);
        self.shared.own_page.store(true, Ordering::SeqCst);
        self.window.set_title("paapeOS");
        let html = render(&screen, &self.i18n, self.lang);
        *write(&self.shared.native_pending) = Some(native_navigation(&html, cfg!(windows)));
        if let Err(error) = self.webview.load_html(&html) {
            eprintln!("paapeos-desktop: cannot show a page: {error}");
        }
    }

    /// The page of a code again, for the other kind of it.
    fn other_code(&mut self, recovery: bool) {
        if let (Some(url), Some((asks, _))) = (self.url.clone(), self.code.take()) {
            self.show(Screen::Code {
                url,
                asks,
                recovery,
                refused: None,
            });
        }
    }

    fn text(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    /// Reaches the server at `url`, and signs in when it must. `quietly`,
    /// the page stays as it is until there is something else to say.
    fn connect(&mut self, url: String, quietly: bool) {
        self.connect_by(url, quietly, Way::Offered);
    }

    /// The same, signing in by `way`. While one attempt is under way there is
    /// no other: a password is not sent twice.
    fn connect_by(&mut self, url: String, quietly: bool, way: Way) {
        if self.connecting {
            if !quietly {
                self.show(Screen::Connecting { url });
            }
            return;
        }
        let config = match self.settings.client_config(&url) {
            Ok(config) => config,
            Err(error) => {
                return self.show(Screen::Problem {
                    message: error.to_string(),
                });
            }
        };
        if let Err(message) = self.use_shell_profile(config.base()) {
            return self.show(Screen::Problem { message });
        }
        if !quietly {
            self.show(Screen::Connecting { url });
        }
        let ca = match &self.settings.ca_cert {
            Some(path) => std::fs::read(path).ok(),
            None => None,
        };
        let server = config.base().clone();
        let texts = Texts::new(&self.i18n, self.lang);
        let proxy = Proxy::new(server.clone(), local_origin(), ca, PAGE_TIMEOUT)
            .map(|proxy| proxy.with_texts(texts));
        let proxy = match proxy {
            Ok(proxy) if is_loopback(&server) => Arc::new(proxy.without_system_proxy()),
            Ok(proxy) => Arc::new(proxy),
            Err(message) => return self.show(Screen::Problem { message }),
        };
        *write(&self.shared.server) = Some(server.clone());
        *write(&read(&self.shared.proxy)) = Some(proxy.clone());
        let shared = self.shared.clone();
        let keeper = self.keeper.clone();
        self.session = None;
        self.connecting = true;
        self.attempt += 1;
        let attempt = self.attempt;
        let now = self.asks_now;
        let name = self.name.clone();
        self.wake = Wake::default();
        let wake = self.wake.clone();
        // The task may panic: the attempt ends all the same.
        let owed = {
            let shared = shared.clone();
            let ended = Failure::inside(failure::Client::Desktop, "connecting", server.as_str());
            Owed::new(UserEvent::Show(Screen::Failure(ended)), move |end| {
                shared.send(UserEvent::Reached(attempt, Box::new(end)));
            })
        };
        let denied = self.text("desktop.denied");
        let mismatch = self.text("end.mismatch");
        let expired = self.text("desktop.expired");
        let shell_off = self.text("desktop.shell_off");
        self.trying = Some(self.runtime.spawn(async move {
            let failed = |place: &'static str, error: paapeos_client::ClientError| {
                let client = failure::Client::Desktop;
                match Failure::met(client, place, server.as_str(), &error) {
                    Some(failure) => Screen::Failure(failure),
                    None => Screen::Problem {
                        message: error.to_string(),
                    },
                }
            };
            let problem = |message: &str| Screen::Problem {
                message: message.to_string(),
            };
            let asks = |refused| {
                UserEvent::Show(Screen::Password {
                    url: server.to_string(),
                    name: name.clone(),
                    refused,
                    now,
                })
            };
            let signed_in = |credential| match signin::finish(&config, &keeper, &credential) {
                Kept::InTheVault => UserEvent::Shell(Some(credential)),
                Kept::ForThisRun => UserEvent::SignedInForThisRun(credential),
            };
            let outcome = async {
                let chosen = matches!(way, Way::Device);
                let code = |asks, recovery, refused| {
                    UserEvent::Show(Screen::Code {
                        url: server.to_string(),
                        asks,
                        recovery,
                        refused,
                    })
                };
                match way {
                    Way::Code(waits, typed, recovery) => {
                        return match signin::with_code(&config, &waits, typed).await {
                            Ok(credential) => Ok(signed_in(credential)),
                            Err(CodeError::Refused(refused)) => {
                                Ok(code(waits, recovery, Some(refused)))
                            }
                            Err(CodeError::Over) => Ok(asks(Some(Refused::Over))),
                            Err(CodeError::Client(error)) => Err(failed("sign_in", error)),
                        };
                    }
                    Way::Password(ask) => match signin::with_password(&config, ask).await {
                        Ok(credential) => return Ok(signed_in(credential)),
                        Err(PasswordError::Refused(refused)) => return Ok(asks(Some(refused))),
                        Err(PasswordError::AsksCode(waits)) => return Ok(code(waits, false, None)),
                        Err(PasswordError::Client(error)) => return Err(failed("sign_in", error)),
                        // Nobody has one any more: what it offers now follows.
                        Err(PasswordError::NotOffered) => {}
                    },
                    Way::Offered | Way::Device => {}
                }
                let start = match signin::start(&config, &keeper).await {
                    Ok(start) => start,
                    Err(error) => {
                        // An authority nobody told this computer of is asked
                        // for once more, with no credential, and only its
                        // fingerprint is believed: by a person.
                        let given = if error.untrusted_authority() {
                            Client::unverified_authority(&config).await.ok()
                        } else {
                            None
                        };
                        return given
                            .and_then(|given| Authority::of(&given.pem))
                            .map(UserEvent::Untrusted)
                            .ok_or_else(|| failed("connecting", error));
                    }
                };
                // A server whose shell is off answers 404: say so, rather
                // than open a blank window.
                if proxy.shell_is_off().await {
                    return Err(problem(&shell_off));
                }
                match start {
                    Start::Open => Ok(UserEvent::Shell(None)),
                    Start::SignedIn { credential, .. } => Ok(UserEvent::Shell(Some(credential))),
                    Start::SignIn { password: true } if !chosen => Ok(asks(None)),
                    Start::SignIn { password } => {
                        let client = Client::new(config.clone())
                            .map_err(|error| failed("sign_in", error))?;
                        let pending = signin::ask(&client, &signin::device_name())
                            .await
                            .map_err(|error| failed("sign_in", error))?;
                        let page = UserEvent::Show(Screen::SignIn {
                            user_code: pending.user_code.clone(),
                            verification: pending.verification.clone(),
                            verification_uri: pending.verification_uri.clone(),
                            qr_svg: pending.qr_svg.clone(),
                            expires_in: pending.expires_in,
                            now,
                            password,
                        });
                        shared.send(UserEvent::Reached(attempt, Box::new(page)));
                        let credential =
                            signin::wait(&client, &pending, &wake)
                                .await
                                .map_err(|error| match error {
                                    SignInError::Denied => problem(&denied),
                                    SignInError::Mismatch => problem(&mismatch),
                                    SignInError::Expired => problem(&expired),
                                    SignInError::Client(error) => failed("sign_in", error),
                                    other => problem(&other.to_string()),
                                })?;
                        Ok(signed_in(credential))
                    }
                }
            }
            .await;
            owed.answer(outcome.unwrap_or_else(UserEvent::Show));
        }));
    }

    /// Ends the attempt under way: it would come back over the page, and what
    /// a person gave up must not sign in behind it.
    fn give_up(&mut self) {
        self.attempt += 1;
        self.connecting = false;
        if let Some(trying) = self.trying.take() {
            trying.abort();
        }
    }

    fn on_event(&mut self, event: UserEvent, target: &EventLoopWindowTarget<UserEvent>) {
        match event {
            UserEvent::Reached(attempt, reached) => {
                if attempt != self.attempt {
                    return;
                }
                // Only the code to approve comes before the end of one.
                self.connecting = matches!(*reached, UserEvent::Show(Screen::SignIn { .. }));
                if self.desk.is_open() {
                    self.held = Some(*reached);
                } else {
                    self.on_event(*reached, target);
                }
            }
            UserEvent::Reported(result) => {
                if let Some(sheet) = self.desk.answered(result) {
                    self.show(Screen::Report(sheet));
                }
            }
            UserEvent::Show(screen) => self.show(screen),
            UserEvent::Untrusted(authority) => {
                self.show(Screen::Untrusted {
                    url: self.url.clone().unwrap_or_default(),
                    fingerprint: authority.fingerprint.clone(),
                });
                self.offered = Some(authority);
            }
            UserEvent::Shell(credential) => self.open_shell(credential),
            UserEvent::SignedInForThisRun(credential) => {
                self.waiting = Some(credential);
                self.show(Screen::Kept { run_only: true });
            }
            UserEvent::Declared(declared) => *write(&self.shared.declared) = declared,
            UserEvent::Refused => self.confirm_revoked(),
            UserEvent::Checked(attempt, standing) => {
                if attempt != self.attempt || self.session.is_none() {
                    return;
                }
                self.asks_now = standing == Standing::AsksNow;
                if let Some(proxy) = self.shared.proxy() {
                    proxy.set_credential(None);
                }
                if let Some(url) = self.url.clone() {
                    self.connect(url, false);
                }
            }
            UserEvent::Message(message) => self.on_message(message, target),
            UserEvent::Load(path) => {
                let address = format!("{}{}", local_origin(), path.trim_start_matches('/'));
                if let Err(error) = self.webview.load_url(&address) {
                    eprintln!("paapeos-desktop: cannot open a page of the shell: {error}");
                }
            }
            UserEvent::Go(destination) => self.go(destination, false, target),
            UserEvent::FromService(destination) => self.go(destination, true, target),
            UserEvent::Logo(id, svg) => {
                if let (Some(app), Some(logo)) = (self.apps.get(&id), icon::from_svg(&svg)) {
                    app.window.set_window_icon(Some(logo));
                }
            }
            UserEvent::ServiceBar(id, action) => {
                self.apps.remove(&id);
                if action == BarAction::Back {
                    self.window.set_minimized(false);
                    self.window.set_focus();
                }
            }
            UserEvent::SignIn(id, app, asked) => self.sign_in_window(id, app, asked),
            UserEvent::Entrance(id, answer) => self.enter(id, answer),
            UserEvent::Play(page, next) => {
                if page == self.page.load(Ordering::SeqCst) {
                    self.on_play(next);
                }
            }
            UserEvent::Progress(cancel, done, total) => {
                if !cancel.is_cancelled() {
                    let _ = self.webview.evaluate_script(&progress(done, total));
                }
            }
            UserEvent::Downloaded(cancel, result) => {
                if !cancel.is_cancelled() {
                    self.on_downloaded(result);
                }
            }
            UserEvent::SignedOut(told) => {
                let _ = self.webview.clear_all_browsing_data();
                *write(&self.shared.declared) = Declared::default();
                self.show(Screen::Address {
                    value: self.url.clone().unwrap_or_default(),
                    problem: told.and_then(|told| told.text(&self.i18n, self.lang)),
                });
            }
        }
    }

    /// A request of the shell was refused: a credential is forgotten only
    /// when the server confirms it no longer accepts it (a single refusal
    /// may be a route the device may not call, or a passing fault), and a
    /// server that let everybody in is left only when it no longer does.
    fn confirm_revoked(&self) {
        let Some(session) = &self.session else {
            return;
        };
        if self.checking.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(Ok(config)) = self
            .url
            .as_deref()
            .map(|url| self.settings.client_config(url))
        else {
            self.checking.store(false, Ordering::SeqCst);
            return;
        };
        let keeper = self.keeper.clone();
        let credential = session.credential.clone();
        let (shared, checking, attempt) =
            (self.shared.clone(), self.checking.clone(), self.attempt);
        let owed = Owed::new(Standing::Same, move |standing| {
            if standing != Standing::Same {
                shared.send(UserEvent::Checked(attempt, standing));
            }
            checking.store(false, Ordering::SeqCst);
        });
        self.runtime.spawn(async move {
            let standing = signin::confirm_revoked(&config, credential.as_ref(), &keeper).await;
            owed.answer(standing.unwrap_or(Standing::Same));
        });
    }

    /// Sends the report the person looked at, with the program's own
    /// credential.
    fn send_report(&mut self, note: &str) {
        let Some((report, sheet)) = self.desk.send(note) else {
            return;
        };
        self.show(Screen::Report(sheet));
        let config = self
            .url
            .as_deref()
            .ok_or_else(|| self.text("cli.no_server"))
            .and_then(|url| {
                self.settings
                    .client_config(url)
                    .map_err(|error| error.to_string())
            });
        let (keeper, shared) = (self.keeper.clone(), self.shared.clone());
        self.runtime.spawn(async move {
            let send = async {
                let mut config = config.map_err(paapeos_client::ClientError::Config)?;
                if let Some(credential) = keeper.load(config.base().as_str()) {
                    config = config.with_token(credential);
                }
                send(config, &report).await
            };
            shared.send(UserEvent::Reported(send.await));
        });
    }

    /// Leaves the report for what comes after it: what the server came to
    /// meanwhile, the failure it was about, or the start it was offered in.
    fn close_report(&mut self, discard: bool, target: &EventLoopWindowTarget<UserEvent>) {
        let failure = self.desk.close(discard);
        match (self.held.take(), failure) {
            (Some(reached), _) => self.on_event(reached, target),
            (None, Some(failure)) => self.show(Screen::Failure(failure)),
            (None, None) => self.begin(),
        }
    }

    fn on_message(&mut self, message: Message, target: &EventLoopWindowTarget<UserEvent>) {
        match message {
            Message::Address(typed) => match typed_address(&typed) {
                Ok(url) => {
                    if let Err(error) = self.settings.remember_url(&url) {
                        eprintln!("paapeos-desktop: {error}");
                    }
                    self.url = Some(url.clone());
                    self.asks_now = false;
                    self.connect(url, false);
                }
                Err(refused) => {
                    let problem = refused.text(&self.i18n, self.lang, &typed);
                    self.show(Screen::Address {
                        value: typed,
                        problem: Some(problem),
                    });
                }
            },
            Message::Retry => match self.url.clone() {
                Some(url) => self.connect(url, false),
                None => self.show(Screen::Address {
                    value: String::new(),
                    problem: None,
                }),
            },
            Message::KeepTrying => {
                if let Some(url) = self.url.clone() {
                    self.connect(url, true);
                }
            }
            Message::Report => {
                if let Some(sheet) = self.desk.ask() {
                    self.show(Screen::Report(sheet));
                }
            }
            Message::ReportSend(note) => self.send_report(&note),
            Message::ReportClose => self.close_report(false, target),
            Message::ReportDiscard => self.close_report(true, target),
            Message::ChangeAddress => self.change_server(),
            Message::Password(ask) => {
                self.name.clone_from(&ask.name);
                if let Some(url) = self.url.clone() {
                    let device = signin::device_name();
                    let ask = PasswordSignIn { device, ..ask };
                    self.connect_by(url, true, Way::Password(ask));
                }
            }
            Message::Code(typed) => {
                // Taken: another press sends nothing.
                if let (Some(url), Some((asks, recovery))) = (self.url.clone(), self.code.take()) {
                    self.connect_by(url, true, Way::Code(asks, typed, recovery));
                }
            }
            Message::WithRecovery => self.other_code(true),
            Message::WithApp => self.other_code(false),
            Message::WithDevice => {
                if let Some(url) = self.url.clone() {
                    self.connect_by(url, false, Way::Device);
                }
            }
            Message::WithPassword => {
                self.give_up();
                self.show(Screen::Password {
                    url: self.url.clone().unwrap_or_default(),
                    name: self.name.clone(),
                    refused: None,
                    now: self.asks_now,
                });
            }
            Message::Trust => {
                if let (Some(url), Some(authority)) = (self.url.clone(), self.offered.take()) {
                    match self.settings.trust(&url, &authority) {
                        Ok(()) => self.connect(url, false),
                        Err(error) => self.show(Screen::Problem {
                            message: error.to_string(),
                        }),
                    }
                }
            }
            Message::Continue => {
                if let Some(credential) = self.waiting.take() {
                    self.open_shell(Some(credential));
                }
            }
            Message::Back => self.load_shell(),
            Message::PlayAgain => self.play(),
            Message::SignOut => self.sign_out(),
            Message::DownloadRetry => self.download(),
            Message::DownloadCancel => {
                self.download.cancel();
                self.load_shell();
            }
            // Of the phone's page: here the file is in the person's folder.
            Message::DownloadOpen | Message::DownloadSend => {}
        }
    }

    /// Asks for a server's address. The credential of the present one stays
    /// in the vault: typing its address again opens it.
    fn change_server(&mut self) {
        self.give_up();
        self.session = None;
        self.asks_now = false;
        if let Some(proxy) = self.shared.proxy() {
            proxy.set_credential(None);
        }
        self.show(Screen::Address {
            value: self.url.clone().unwrap_or_default(),
            problem: None,
        });
    }

    /// Signs this device out, now that the person confirmed it.
    fn sign_out(&mut self) {
        // First, so that no request of the shell under way is refused with it
        // and asks for a new sign-in.
        self.session = None;
        if let Some(proxy) = self.shared.proxy() {
            proxy.set_credential(None);
        }
        self.show(Screen::SignOut { doing: true });
        let config = self
            .url
            .as_deref()
            .and_then(|url| self.settings.client_config(url).ok());
        let (keeper, shared) = (self.keeper.clone(), self.shared.clone());
        self.runtime.spawn(async move {
            let told = match config {
                Some(config) => signin::sign_out(&config, &keeper).await,
                None => None,
            };
            shared.send(UserEvent::SignedOut(told));
        });
    }

    /// Downloads the file last asked for, with the program's own credential,
    /// to the person's folder of downloads.
    fn download(&mut self) {
        let name = download::name_in(&self.file);
        let Some(folder) = dirs::download_dir().or_else(dirs::home_dir) else {
            let message = self.text("desktop.download.nowhere");
            let state = Download::Failed { message };
            return self.show(Screen::Download { name, state });
        };
        let Some(Ok(mut config)) = self
            .url
            .as_deref()
            .map(|url| self.settings.client_config(url))
        else {
            return;
        };
        if let Some(credential) = self.keeper.load(config.base().as_str()) {
            config = config.with_token(credential);
        }
        self.download.cancel();
        let cancel = Cancel::default();
        self.download = cancel.clone();
        self.show(Screen::Download {
            name,
            state: Download::Running,
        });
        let (file, shared) = (self.file.clone(), self.shared.clone());
        self.runtime.spawn(async move {
            let result = match Client::new(config) {
                Ok(client) => {
                    let tell = |done, total| {
                        shared.send(UserEvent::Progress(cancel.clone(), done, total));
                    };
                    download::fetch(&client, &file, &folder, None, &cancel, tell).await
                }
                Err(error) => Err(error.into()),
            };
            shared.send(UserEvent::Downloaded(cancel, result));
        });
    }

    fn on_downloaded(&mut self, result: Result<Saved, download::Failure>) {
        let (name, state) = match result {
            Ok(saved) => {
                let folder = saved.path.parent().unwrap_or(&saved.path);
                let folder = folder.display().to_string();
                (saved.name, Download::Saved { folder })
            }
            Err(failure) => {
                let message = failure.text(&self.i18n, self.lang);
                let name = download::name_in(&self.file);
                (name, Download::Failed { message })
            }
        };
        self.show(Screen::Download { name, state });
    }

    fn open_shell(&mut self, credential: Option<Credential>) {
        let Some(proxy) = self.shared.proxy() else {
            return;
        };
        proxy.set_credential(credential.as_ref().map(|c| c.expose().to_string()));
        self.asks_now = false;
        self.session = Some(Session {
            credential: credential.clone(),
        });
        self.load_shell();
        self.read_declared(credential);
    }

    /// Draws the shell in the main window, in place of a program's page.
    fn load_shell(&mut self) {
        self.desk.visit("shell");
        self.page.fetch_add(1, Ordering::SeqCst);
        self.shared.own_page.store(false, Ordering::SeqCst);
        *write(&self.shared.native_pending) = None;
        self.shared.own_loaded.store(false, Ordering::SeqCst);
        let address = format!("{}shell", local_origin());
        if let Err(error) = self.webview.load_url(&address) {
            eprintln!("paapeos-desktop: cannot open the shell: {error}");
        }
    }

    /// Reads the computer to play on with the program's own credential, and
    /// while it is being woken asks again, until it can be played or cannot.
    fn play(&mut self) {
        let (Some((computer, app)), Some(proxy)) = (self.play.clone(), self.shared.proxy()) else {
            return;
        };
        self.show(Screen::Play {
            computer: String::new(),
            state: Play::Waiting,
        });
        let number = self.page.load(Ordering::SeqCst);
        let page = self.page.clone();
        let shared = self.shared.clone();
        let unread = self.text("desktop.play.unread");
        self.runtime.spawn(async move {
            let started = std::time::Instant::now();
            let mut waiting = None;
            // Leaving the page ends the wait.
            while page.load(Ordering::SeqCst) == number {
                let answer = proxy
                    .forward(Incoming {
                        method: "GET".into(),
                        path: "/api/v1/games/computers".into(),
                        headers: Vec::new(),
                        body: Vec::new(),
                    })
                    .await;
                if answer.refused {
                    shared.send(UserEvent::Refused);
                }
                let next = match serde_json::from_slice(&answer.body) {
                    Ok(view) if answer.status == 200 => stream::next(&view, &computer, app),
                    // One answer lost in a wait does not end it.
                    _ => waiting
                        .clone()
                        .unwrap_or_else(|| Next::Failed(unread.clone())),
                };
                if matches!(next, Next::Wait { .. }) && started.elapsed() < PLAY_LONGEST {
                    waiting = Some(next);
                    tokio::time::sleep(PLAY_EVERY).await;
                    continue;
                }
                shared.send(UserEvent::Play(number, next));
                return;
            }
        });
    }

    /// Shows how far playing got, and starts the program when it can.
    fn on_play(&mut self, next: Next) {
        let (computer, state) = match next {
            // A wait that ran out of time: it is still off.
            Next::Wait { computer } | Next::Off { computer } => (computer, Play::Off),
            Next::Failed(message) => (String::new(), Play::Failed { message }),
            Next::Unlisted => {
                let message = self.text("desktop.play.unlisted");
                (String::new(), Play::Failed { message })
            }
            Next::NoApp { computer } => {
                let message = self.text("desktop.play.no_app");
                (computer, Play::Failed { message })
            }
            Next::Other { computer, program } => (
                computer,
                Play::Failed {
                    message: self
                        .text("desktop.play.other")
                        .replace("{program}", &program),
                },
            ),
            Next::Start {
                computer,
                host,
                app,
            } => {
                let program = stream::PROGRAM.to_string();
                let state = match stream::launch(&Places::here(), &host, &app) {
                    Ok(()) => Play::Started { program },
                    Err(stream::LaunchError::Missing) => Play::Missing { program },
                    Err(stream::LaunchError::Refused(value)) => Play::Failed {
                        message: self
                            .text("desktop.play.refused")
                            .replace("{program}", &program)
                            .replace("{value}", &value),
                    },
                    Err(error) => Play::Failed {
                        message: self
                            .text("desktop.play.cannot")
                            .replace("{program}", &program)
                            .replace("{reason}", &error.to_string()),
                    },
                };
                (computer, state)
            }
        };
        self.show(Screen::Play { computer, state });
    }

    /// Reads what the server declares, for the links of the shell.
    fn read_declared(&self, credential: Option<Credential>) {
        let (Some(url), Some(server)) = (self.url.clone(), self.shared.server()) else {
            return;
        };
        let Ok(mut config) = self.settings.client_config(&url) else {
            return;
        };
        if let Some(credential) = credential {
            config = config.with_token(credential.expose());
        }
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let Ok(client) = Client::new(config) else {
                return;
            };
            let services = client.services().await.unwrap_or_default();
            let apps = match client.apps().await {
                Ok(paapeos_core::Section::Ready(apps)) => apps,
                _ => Vec::new(),
            };
            shared.send(UserEvent::Declared(Declared::from_lists(
                &server, &services, &apps,
            )));
        });
    }

    fn go(
        &mut self,
        destination: Destination,
        from_service: bool,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        match destination {
            Destination::Shell(path) => self.on_event(UserEvent::Load(path), target),
            Destination::App { app, address } => {
                if self.may_open(from_service) {
                    self.open_app(&app, &address, target);
                }
            }
            Destination::Browser(url) => {
                if self.may_open(from_service) {
                    outside::open(&url);
                }
            }
            Destination::Play { computer, app } => {
                if self.may_open(from_service) {
                    self.play = Some((computer, app));
                    self.play();
                }
            }
            // A service's window is never answered these (`links::in_service`).
            Destination::Download(_) | Destination::SignOut | Destination::ChangeServer
                if from_service => {}
            Destination::Download(path) => {
                if self.may_open(from_service) {
                    self.file = path;
                    self.download();
                }
            }
            Destination::SignOut => self.show(Screen::SignOut { doing: false }),
            Destination::ChangeServer => self.change_server(),
            Destination::Refused => {}
        }
    }

    /// Whether one more window or tab may open now, on the shell's count or
    /// the services'.
    fn may_open(&mut self, from_service: bool) -> bool {
        let pace = if from_service {
            &mut self.service_pace
        } else {
            &mut self.pace
        };
        pace.allow(std::time::Instant::now())
    }

    /// The shell's web view on `server`'s own folder: when it was on
    /// another server's (or on none), that one's data is cleared and the
    /// web view is made again on this one's, so nothing a page left on the
    /// local origin (a service worker, storage) carries from one server to
    /// another.
    fn use_shell_profile(&mut self, server: &Url) -> Result<(), String> {
        let wanted = profile::shell_dir(&self.profiles, server);
        if self.shell_profile == wanted {
            return Ok(());
        }
        profile::prepare(&wanted)
            .map_err(|error| format!("cannot prepare {}: {error}", wanted.display()))?;
        // Withdraw the old proxy before clearing its profile. Even a late
        // service worker request from that webview cannot see the next one.
        let slot = next_proxy_slot(&self.shared.proxy);
        if let Err(error) = self.webview.clear_all_browsing_data() {
            eprintln!("paapeos-desktop: cannot clear the last server's data: {error}");
        }
        let mut context = WebContext::new(Some(wanted.clone()));
        let webview = main_webview(
            &self.window,
            &mut context,
            &self.shared,
            slot.clone(),
            self.runtime.handle().clone(),
        )
        .map_err(|error| format!("cannot start the system's webview: {error}"))?;
        // The old web view goes first, then its context.
        self.webview = webview;
        self._context = context;
        self.shell_profile = wanted;
        *write(&self.shared.proxy) = slot;
        Ok(())
    }

    /// A window of its own for a declared service.
    fn open_app(
        &mut self,
        app: &DeclaredApp,
        address: &Url,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        let window = match WindowBuilder::new()
            .with_title(&app.name)
            .with_window_icon(icon::own())
            .with_inner_size(LogicalSize::new(1200, 800))
            .build(target)
        {
            Ok(window) => window,
            Err(error) => {
                eprintln!(
                    "paapeos-desktop: cannot open a window for {}: {error}",
                    app.name
                );
                return;
            }
        };
        let id = window.id();
        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f64>(scale);
        let areas = service_areas(size.width, size.height);
        let builder = WebViewBuilder::new_with_web_context(&mut self.services)
            .with_bounds(rect(areas.page))
            .with_permission_handler(refuse_permission)
            .with_devtools(cfg!(debug_assertions));
        let shown = Arc::new(Shown::new(address));
        // Where the engine says who started a navigation (WebView2), the
        // program asks it itself; elsewhere through `wry`, which does not say.
        #[cfg(not(windows))]
        let builder = {
            let navigation = self.shared.clone();
            let popups = self.shared.clone();
            let this = (app.clone(), shown.clone());
            let other = (app.clone(), shown.clone());
            builder
                .with_navigation_handler(move |url| {
                    service_step(
                        &navigation,
                        id,
                        &this,
                        &url,
                        Ask::Navigation(paapeos_desktop::links::Gesture::Unknown),
                    )
                })
                .with_new_window_req_handler(move |url, _| {
                    service_step(
                        &popups,
                        id,
                        &other,
                        &url,
                        Ask::NewWindow(paapeos_desktop::links::Gesture::Unknown),
                    );
                    NewWindowResponse::Deny
                })
        };
        let webview = match build(builder, &window) {
            Ok(webview) => webview,
            Err(error) => {
                eprintln!("paapeos-desktop: cannot open {}: {error}", app.name);
                return;
            }
        };
        #[cfg(windows)]
        {
            let shared = self.shared.clone();
            let this = (app.clone(), shown.clone());
            let watched = crate::gesture::watch(&webview, move |url, ask| {
                service_step(&shared, id, &this, &url, ask)
            });
            if let Err(error) = watched {
                eprintln!("paapeos-desktop: cannot guard {}: {error}", app.name);
                return;
            }
        }
        let bar_events = self.shared.clone();
        let bar_builder = WebViewBuilder::new_with_web_context(&mut self.services)
            .with_html(service_bar_page(&self.i18n, self.lang))
            .with_bounds(rect(areas.bar))
            .with_ipc_handler(move |request: http::Request<String>| {
                if let Some(action) = bar_action(request.body()) {
                    bar_events.send(UserEvent::ServiceBar(id, action));
                }
            })
            .with_permission_handler(refuse_permission);
        let bar = match build_child(bar_builder, &window) {
            Ok(bar) => bar,
            Err(error) => {
                eprintln!(
                    "paapeos-desktop: cannot open the bar of {}: {error}",
                    app.name
                );
                return;
            }
        };
        if let Err(error) = webview.load_url(address.as_str()) {
            eprintln!("paapeos-desktop: cannot open {}: {error}", app.name);
            return;
        }
        let service = AppWindow {
            webview,
            bar,
            window,
            shown,
        };
        service.fit();
        self.apps.insert(id, service);
        self.find_logo(id, app.logo_names.clone());
    }

    /// Asks the server to let the window `id` of `app` in as this device's
    /// person: the credential goes to the server alone, and the window is given
    /// what the server answers for it.
    fn sign_in_window(&mut self, id: WindowId, app: DeclaredApp, asked: ApplicationSignIn) {
        let credential = self
            .session
            .as_ref()
            .and_then(|session| session.credential.clone());
        let config = self
            .url
            .as_ref()
            .and_then(|url| self.settings.client_config(url).ok());
        let (Some(credential), Some(config)) = (credential, config) else {
            self.enter(id, Err(asked.to));
            return;
        };
        // The first time is part of the opening, which was counted.
        let first = self.apps.get(&id).is_some_and(|app| app.shown.first_ask());
        if !first && !self.may_open(true) {
            return;
        }
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            let config = config.with_token(credential.expose());
            let answer = signin::enter(config, &app, &asked).await;
            shared.send(UserEvent::Entrance(id, answer.ok_or(asked.to)));
        });
    }

    /// Sends the window `id` on to where it is let in. When it is not, and it
    /// has shown nothing yet, the page the person asked for is opened in the
    /// system's browser, where they may sign in; one that is showing a page
    /// opens nothing by itself.
    fn enter(&mut self, id: WindowId, answer: Result<Url, String>) {
        let Some(app) = self.apps.get(&id) else {
            return;
        };
        match answer {
            Ok(url) => {
                app.shown.goes_to(url.as_str());
                if app.webview.load_url(url.as_str()).is_err() {
                    eprintln!("paapeos-desktop: cannot sign the window in");
                }
            }
            Err(page) => {
                if !app.shown.nothing() {
                    return;
                }
                self.apps.remove(&id);
                if let Ok(url) = Url::parse(&page) {
                    outside::open(&url);
                }
            }
        }
    }

    /// Looks for the service's logo among the shell's, by its names.
    fn find_logo(&self, id: WindowId, names: Vec<String>) {
        let Some(proxy) = self.shared.proxy() else {
            return;
        };
        let shared = self.shared.clone();
        self.runtime.spawn(async move {
            for name in names {
                let answer = proxy
                    .forward(Incoming {
                        method: "GET".into(),
                        path: format!("/shell/logos/{name}.svg"),
                        headers: Vec::new(),
                        body: Vec::new(),
                    })
                    .await;
                let is_svg = answer
                    .headers
                    .iter()
                    .any(|(header, value)| header == "content-type" && value.contains("svg"));
                if answer.status == 200 && is_svg {
                    shared.send(UserEvent::Logo(id, answer.body));
                    return;
                }
            }
        });
    }

    /// Notes the window's size and place while it is neither maximised
    /// nor full screen, so those are what comes back.
    fn track_place(&mut self) {
        if self.window.is_maximized() || self.window.fullscreen().is_some() {
            return;
        }
        let scale = self.window.scale_factor();
        let size = self.window.inner_size().to_logical::<u32>(scale);
        self.normal.width = size.width;
        self.normal.height = size.height;
        if let Ok(position) = self.window.outer_position() {
            let position = position.to_logical::<i32>(scale);
            self.normal.x = position.x;
            self.normal.y = position.y;
        }
    }

    fn save_place(&mut self, path: &std::path::Path) {
        self.track_place();
        let place = Placement {
            maximized: self.window.is_maximized(),
            fullscreen: self.window.fullscreen().is_some(),
            ..self.normal
        };
        if let Err(error) = place.save(path) {
            eprintln!(
                "paapeos-desktop: cannot remember the window in {}: {error}",
                path.display()
            );
        }
    }
}

/// Sends `report` to the server `config` names.
async fn send(
    config: paapeos_client::ClientConfig,
    report: &Report,
) -> Result<(), paapeos_client::ClientError> {
    Client::new(config)?.report(report).await.map(|_| ())
}

/// The name of a page in a report: never what is on it.
fn place_of(screen: &Screen) -> &'static str {
    match screen {
        Screen::Address { .. } => "address",
        Screen::Connecting { .. } | Screen::Untrusted { .. } => "connecting",
        Screen::Password { .. }
        | Screen::Code { .. }
        | Screen::SignIn { .. }
        | Screen::Kept { .. } => "sign_in",
        Screen::Play { .. } => "play",
        Screen::SignOut { .. } => "sign_out",
        Screen::Download { .. } => "download",
        Screen::Failure(_) | Screen::Report(_) | Screen::Problem { .. } => "problem",
    }
}

/// What the service's window `id` does with `address`, asked as `ask`: whether
/// it may show it, after sending where it opens instead, if anywhere.
fn service_step(
    shared: &Shared,
    id: WindowId,
    (app, shown): &(DeclaredApp, Arc<Shown>),
    address: &str,
    ask: Ask,
) -> bool {
    let Some(server) = shared.server() else {
        return false;
    };
    if matches!(ask, Ask::Navigation(_)) {
        if let Some(asked) = sign_in_asked(app, address, &server) {
            shared.send(UserEvent::SignIn(id, app.clone(), asked));
            return false;
        }
        if let Some(page) = sign_in_elsewhere(app, address).filter(|_| shown.nothing()) {
            shared.send(UserEvent::Entrance(id, Err(page)));
            return false;
        }
    }
    match in_service(
        app,
        address,
        ask,
        &server,
        &local_origin(),
        &shared.declared(),
    ) {
        Step::Stay => {
            shown.goes_to(address);
            true
        }
        Step::Cancel => false,
        Step::Open(destination) => {
            shared.send(UserEvent::FromService(destination));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_webview_callbacks_cannot_read_a_new_servers_proxy() {
        let old = Arc::new(
            Proxy::new(
                Url::parse("https://a.example.org/").unwrap(),
                local_origin(),
                None,
                PAGE_TIMEOUT,
            )
            .unwrap(),
        );
        let new = Arc::new(
            Proxy::new(
                Url::parse("https://b.example.org/").unwrap(),
                local_origin(),
                None,
                PAGE_TIMEOUT,
            )
            .unwrap(),
        );
        let current = RwLock::new(Arc::new(RwLock::new(Some(old.clone()))));
        let retired_callback = read(&current).clone();
        assert!(Arc::ptr_eq(read(&retired_callback).as_ref().unwrap(), &old));
        let next = next_proxy_slot(&current);
        *write(&next) = Some(new.clone());
        *write(&current) = next;
        assert!(read(&retired_callback).is_none());
        assert!(Arc::ptr_eq(read(&read(&current)).as_ref().unwrap(), &new));
    }
}

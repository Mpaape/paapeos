//! The windows: the shell's, drawn from the local origin through the
//! proxy, the program's own pages in it before the shell opens, and one
//! window per service the person opens. Every rule is in the library; this
//! module only wires them to `tao` and `wry`.

use crate::{icon, outside};
use paapeos_client::{Client, Url};
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_desktop::config::{is_loopback, typed_address, Options, Settings};
use paapeos_desktop::links::{decide, decide_in_app, Declared, DeclaredApp, Destination, Pace};
use paapeos_desktop::page::{message_from, render, Message, Screen, OWN_PAGE};
use paapeos_desktop::place::{Area, Placement};
use paapeos_desktop::proxy::{admit, local_origin, Answer, Incoming, Proxy, SCHEME, SHELL_WEBVIEW};
use paapeos_desktop::signin::{self, Credential, SignInError, Start};
use paapeos_desktop::vault::{Keeper, Kept, SystemVault};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Fullscreen, Window, WindowBuilder, WindowId};
use wry::{http, NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

/// How long the shell's requests may take: longer than the command's, a
/// page waits for its slowest service.
const PAGE_TIMEOUT: Duration = Duration::from_secs(30);

/// How many windows and browser tabs may open in ten seconds: more than a
/// person clicks, fewer than a page that opens them in a loop.
const OPENINGS: usize = 5;

/// What the program's tasks and handlers ask the window's loop to do.
#[derive(Debug)]
enum UserEvent {
    /// Show one of the program's own pages.
    Show(Screen),
    /// Signed in, or no sign-in needed: open the shell.
    Shell(Option<Credential>),
    /// Signed in; the vault could not keep the credential.
    SignedInForThisRun(Credential),
    /// What the server declares, read again.
    Declared(Declared),
    /// The server refused the credential.
    Revoked,
    /// The server confirmed it no longer accepts the credential.
    SignInAgain,
    /// A program page's message.
    Message(Message),
    /// Load this path of the shell in the main window.
    Load(String),
    /// Somewhere a link should go.
    Go(Destination),
    /// A service's logo, found for its window.
    Logo(WindowId, Vec<u8>),
}

/// What the handlers read, from whichever thread calls them.
struct Shared {
    server: RwLock<Option<Url>>,
    declared: RwLock<Declared>,
    proxy: RwLock<Option<Arc<Proxy>>>,
    /// The program's own page is being shown: the web view may go to it.
    own_page: AtomicBool,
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
        read(&self.proxy).clone()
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

/// A service's window.
struct AppWindow {
    window: Window,
    _webview: WebView,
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
    /// The services' windows' own context: the local scheme is never
    /// registered on it, so no service page can reach the forwarder.
    services: WebContext,
    apps: HashMap<WindowId, AppWindow>,
    waiting: Option<Credential>,
    normal: Placement,
    connecting: Arc<AtomicBool>,
    checking: Arc<AtomicBool>,
    /// Windows and browser tabs open at a bounded pace, whatever a page asks.
    pace: Pace,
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
    let lang = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty()))
        .and_then(|tag| Lang::parse(&tag))
        .unwrap_or(Lang::En);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let shared = Arc::new(Shared {
        server: RwLock::new(None),
        declared: RwLock::new(Declared::default()),
        proxy: RwLock::new(None),
        own_page: AtomicBool::new(true),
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

    let mut context =
        WebContext::new(dirs::data_dir().map(|dir| dir.join("paapeos-desktop").join("shell")));
    let webview = main_webview(&window, &mut context, &shared, runtime.handle().clone())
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
        services: WebContext::new(
            dirs::data_dir().map(|dir| dir.join("paapeos-desktop").join("services")),
        ),
        apps: HashMap::new(),
        waiting: None,
        normal: Placement {
            x: fitted.position.map_or(0, |p| p.0),
            y: fitted.position.map_or(0, |p| p.1),
            width: fitted.size.0,
            height: fitted.size.1,
            maximized: false,
            fullscreen: false,
        },
        connecting: Arc::new(AtomicBool::new(false)),
        checking: Arc::new(AtomicBool::new(false)),
        pace: Pace::new(OPENINGS, Duration::from_secs(10)),
    };
    match app.url.clone() {
        Some(url) => app.connect(url),
        None => app.show(Screen::Address {
            value: String::new(),
            problem: None,
        }),
    }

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
                _ => {}
            },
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
            let incoming = Incoming::from_http(request);
            // Only the shell's own web view, and only from the local
            // origin: anything else would act with the device's credential.
            if admit(webview, &incoming.headers, &local_origin()).is_err() {
                responder.respond(respond(&Answer {
                    status: 403,
                    headers: Vec::new(),
                    body: Vec::new(),
                    revoked: false,
                }));
                return;
            }
            let Some(proxy) = protocol.proxy() else {
                responder.respond(respond(&Answer {
                    status: 503,
                    headers: Vec::new(),
                    body: Vec::new(),
                    revoked: false,
                }));
                return;
            };
            let shared = protocol.clone();
            runtime.spawn(async move {
                let answer = proxy.forward(incoming).await;
                if answer.revoked {
                    shared.send(UserEvent::Revoked);
                }
                responder.respond(respond(&answer));
            });
        })
        .with_navigation_handler(move |url| {
            if url == OWN_PAGE {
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
        .with_devtools(cfg!(debug_assertions));
    build(builder, window)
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
    fn show(&mut self, screen: Screen) {
        self.shared.own_loaded.store(false, Ordering::SeqCst);
        self.shared.own_page.store(true, Ordering::SeqCst);
        self.window.set_title("paapeOS");
        let html = render(&screen, &self.i18n, self.lang);
        if let Err(error) = self.webview.load_html(&html) {
            eprintln!("paapeos-desktop: cannot show a page: {error}");
        }
    }

    fn text(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_string()
    }

    /// Reaches the server at `url`, and signs in when it must.
    fn connect(&mut self, url: String) {
        if self.connecting.swap(true, Ordering::SeqCst) {
            return;
        }
        self.show(Screen::Connecting { url: url.clone() });
        let config = match self.settings.client_config(&url) {
            Ok(config) => config,
            Err(error) => {
                self.connecting.store(false, Ordering::SeqCst);
                return self.show(Screen::Problem {
                    message: error.to_string(),
                });
            }
        };
        let ca = match &self.settings.ca_cert {
            Some(path) => std::fs::read(path).ok(),
            None => None,
        };
        let server = config.base().clone();
        let proxy = match Proxy::new(server.clone(), local_origin(), ca, PAGE_TIMEOUT) {
            Ok(proxy) if is_loopback(&server) => Arc::new(proxy.without_system_proxy()),
            Ok(proxy) => Arc::new(proxy),
            Err(message) => {
                self.connecting.store(false, Ordering::SeqCst);
                return self.show(Screen::Problem { message });
            }
        };
        *write(&self.shared.server) = Some(server.clone());
        *write(&self.shared.proxy) = Some(proxy.clone());
        let shared = self.shared.clone();
        let keeper = self.keeper.clone();
        let connecting = self.connecting.clone();
        let unreachable = self.text("desktop.unreachable");
        let denied = self.text("desktop.denied");
        let expired = self.text("desktop.expired");
        let shell_off = self.text("desktop.shell_off");
        self.runtime.spawn(async move {
            let problem = |message: String| UserEvent::Show(Screen::Problem { message });
            let outcome = async {
                let start = signin::start(&config, &keeper).await.map_err(|error| {
                    unreachable
                        .replace("{url}", server.as_str())
                        .replace("{reason}", &error.to_string())
                })?;
                // A server whose shell is off answers 404: say so, rather
                // than open a blank window.
                let probe = proxy
                    .forward(Incoming {
                        method: "HEAD".into(),
                        path: "/shell".into(),
                        headers: Vec::new(),
                        body: Vec::new(),
                    })
                    .await;
                if probe.status == 404 {
                    return Err(shell_off.clone());
                }
                match start {
                    Start::Open => Ok(UserEvent::Shell(None)),
                    Start::SignedIn { credential, .. } => Ok(UserEvent::Shell(Some(credential))),
                    Start::SignIn => {
                        let client = Client::new(config.clone()).map_err(|e| e.to_string())?;
                        let pending = signin::ask(&client, &signin::device_name())
                            .await
                            .map_err(|e| e.to_string())?;
                        shared.send(UserEvent::Show(Screen::SignIn {
                            user_code: pending.user_code.clone(),
                            verification_uri: pending.verification_uri.clone(),
                            qr_svg: pending.qr_svg.clone(),
                            expires_in: pending.expires_in,
                        }));
                        let credential =
                            signin::wait(&client, &pending)
                                .await
                                .map_err(|error| match error {
                                    SignInError::Denied => denied.clone(),
                                    SignInError::Expired => expired.clone(),
                                    other => other.to_string(),
                                })?;
                        Ok(match signin::finish(&config, &keeper, &credential) {
                            Kept::InTheVault => UserEvent::Shell(Some(credential)),
                            Kept::ForThisRun => UserEvent::SignedInForThisRun(credential),
                        })
                    }
                }
            }
            .await;
            connecting.store(false, Ordering::SeqCst);
            shared.send(outcome.unwrap_or_else(problem));
        });
    }

    fn on_event(&mut self, event: UserEvent, target: &EventLoopWindowTarget<UserEvent>) {
        match event {
            UserEvent::Show(screen) => self.show(screen),
            UserEvent::Shell(credential) => self.open_shell(credential),
            UserEvent::SignedInForThisRun(credential) => {
                self.waiting = Some(credential);
                self.show(Screen::Kept { run_only: true });
            }
            UserEvent::Declared(declared) => *write(&self.shared.declared) = declared,
            UserEvent::Revoked => self.confirm_revoked(),
            UserEvent::SignInAgain => {
                if let Some(proxy) = self.shared.proxy() {
                    proxy.set_credential(None);
                }
                if let Some(url) = self.url.clone() {
                    self.connect(url);
                }
            }
            UserEvent::Message(message) => self.on_message(message),
            UserEvent::Load(path) => {
                let address = format!("{}{}", local_origin(), path.trim_start_matches('/'));
                if let Err(error) = self.webview.load_url(&address) {
                    eprintln!("paapeos-desktop: cannot open a page of the shell: {error}");
                }
            }
            UserEvent::Go(destination) => self.go(destination, target),
            UserEvent::Logo(id, svg) => {
                if let (Some(app), Some(logo)) = (self.apps.get(&id), icon::from_svg(&svg)) {
                    app.window.set_window_icon(Some(logo));
                }
            }
        }
    }

    /// A request was refused with the credential: it is forgotten only
    /// when the server confirms it no longer accepts it (a single refusal
    /// may be a route the device may not call, or a passing fault).
    fn confirm_revoked(&self) {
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
        let shared = self.shared.clone();
        let checking = self.checking.clone();
        self.runtime.spawn(async move {
            if let Ok(true) = signin::confirm_revoked(&config, &keeper).await {
                shared.send(UserEvent::SignInAgain);
            }
            checking.store(false, Ordering::SeqCst);
        });
    }

    fn on_message(&mut self, message: Message) {
        match message {
            Message::Address(typed) => match typed_address(&typed) {
                Ok(url) => {
                    if let Err(error) = self.settings.remember_url(&url) {
                        eprintln!("paapeos-desktop: {error}");
                    }
                    self.url = Some(url.clone());
                    self.connect(url);
                }
                Err(problem) => self.show(Screen::Address {
                    value: typed,
                    problem: Some(problem),
                }),
            },
            Message::Retry => match self.url.clone() {
                Some(url) => self.connect(url),
                None => self.show(Screen::Address {
                    value: String::new(),
                    problem: None,
                }),
            },
            Message::ChangeAddress => self.show(Screen::Address {
                value: self.url.clone().unwrap_or_default(),
                problem: None,
            }),
            Message::Continue => {
                if let Some(credential) = self.waiting.take() {
                    self.open_shell(Some(credential));
                }
            }
        }
    }

    fn open_shell(&mut self, credential: Option<Credential>) {
        let Some(proxy) = self.shared.proxy() else {
            return;
        };
        proxy.set_credential(credential.as_ref().map(|c| c.expose().to_string()));
        self.shared.own_page.store(false, Ordering::SeqCst);
        self.shared.own_loaded.store(false, Ordering::SeqCst);
        let address = format!("{}shell", local_origin());
        if let Err(error) = self.webview.load_url(&address) {
            eprintln!("paapeos-desktop: cannot open the shell: {error}");
        }
        self.read_declared(credential);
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

    fn go(&mut self, destination: Destination, target: &EventLoopWindowTarget<UserEvent>) {
        match destination {
            Destination::Shell(path) => self.on_event(UserEvent::Load(path), target),
            Destination::App { app, address } => {
                if self.pace.allow(std::time::Instant::now()) {
                    self.open_app(&app, &address, target);
                }
            }
            Destination::Browser(url) => {
                if self.pace.allow(std::time::Instant::now()) {
                    outside::open(&url);
                }
            }
            Destination::Refused => {}
        }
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
        let navigation = self.shared.clone();
        let popups = self.shared.clone();
        let this = app.clone();
        let other = app.clone();
        let builder = WebViewBuilder::new_with_web_context(&mut self.services)
            .with_url(address.as_str())
            .with_navigation_handler(move |url| {
                let (Some(server), local) = (navigation.server(), local_origin()) else {
                    return false;
                };
                match decide_in_app(&this, &url, &server, &local, &navigation.declared()) {
                    None => true,
                    Some(destination) => {
                        navigation.send(UserEvent::Go(destination));
                        false
                    }
                }
            })
            .with_new_window_req_handler(move |url, _| {
                if let Some(server) = popups.server() {
                    let local = local_origin();
                    let declared = popups.declared();
                    let destination = match decide_in_app(&other, &url, &server, &local, &declared)
                    {
                        // A window the service opens on its own origin is
                        // another window of the same service.
                        None => Url::parse(&url).ok().map(|address| Destination::App {
                            app: other.clone(),
                            address,
                        }),
                        Some(destination) => Some(destination),
                    };
                    if let Some(destination) = destination {
                        popups.send(UserEvent::Go(destination));
                    }
                }
                NewWindowResponse::Deny
            })
            .with_devtools(cfg!(debug_assertions));
        let webview = match build(builder, &window) {
            Ok(webview) => webview,
            Err(error) => {
                eprintln!("paapeos-desktop: cannot open {}: {error}", app.name);
                return;
            }
        };
        let id = window.id();
        self.apps.insert(
            id,
            AppWindow {
                window,
                _webview: webview,
            },
        );
        self.find_logo(id, app.logo_names.clone());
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

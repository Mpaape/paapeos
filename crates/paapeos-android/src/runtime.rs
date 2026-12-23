//! Android entry point for the native Wry shell.

mod updates;

use crate::auth::Next;
use crate::bridge::Bridge;
use crate::entry::Entry;
use crate::intent::{self, Intent, NotStarted, Target};
use crate::links::{self, Listing, Step, View};
use crate::page::{render, render_remembering, Problem, Screen};
use crate::streaming::{self, Asked, Play};
use crate::update::{self, Answer, Cancel, Failure};
use crate::vault::AndroidVault;
use crate::video;
use jni::objects::{JObject, JValue};
use jni::JNIEnv;
use paapeos_client::{ClientError, Url};
use paapeos_core::gaming::ComputersView;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_desktop::links::{DeclaredApp, Pace};
use paapeos_desktop::page::{read_message, Message};
use paapeos_desktop::proxy::Texts;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::android::WindowBuilderExtAndroid;
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, PageLoadEvent, WebViewBuilder, WebViewExtAndroid};

#[allow(unsafe_code)]
fn android_setup(
    package: &str,
    env: jni::JNIEnv<'_>,
    looper: &ndk::looper::ThreadLooper,
    activity: jni::objects::GlobalRef,
) {
    // SAFETY: Wry requires this callback to initialize its per-Activity JNI state.
    unsafe { wry::android_setup(package, env, looper, activity) };
}

enum ShellEvent {
    /// A page of an attempt to sign in.
    Show(u64, Screen),
    /// An attempt signed in: open its shell, with the credential and the
    /// authorities the person added to the phone.
    Open(u64, Url, Option<String>, Option<Vec<u8>>),
    /// The server refused a request of an attempt's shell.
    Refused(u64),
    /// Whether the server confirmed it no longer accepts the device.
    Checked(u64, bool),
    /// What one of the client's own pages asks.
    Message(Message),
    /// An address the screen was asked to show and does not show itself.
    Link(String),
    /// What an attempt's server declares, read for the link at this address.
    Listed(u64, String, Result<Listing, ClientError>),
    /// The gaming computers of an attempt's server, read to play one.
    Computers(u64, Asked, Result<ComputersView, ClientError>),
    /// What a page about updates asks.
    Update(update::Message),
    /// What an attempt's look for a newer version ended in.
    Looked(u64, updates::Source, Answer),
    /// A script for the page of a download, while nobody cancels it.
    Script(Cancel, String),
    /// How a download ended.
    Fetched(Cancel, Result<std::path::PathBuf, Failure>),
}

/// The shell that is open.
#[derive(Clone)]
struct Session {
    server: Url,
    /// The origin the shell is drawn from on this device.
    local: Url,
    credential: Option<String>,
}
type SessionSlot = Arc<Mutex<Option<Session>>>;

fn current(session: &SessionSlot) -> Option<Session> {
    session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// What to do with `address`, asked for on the page that is shown now.
fn step(own_page: bool, session: Option<&Session>, address: &str, list: Option<&Listing>) -> Step {
    match session {
        _ if own_page => links::decide(address, View::Own, None),
        Some(open) => {
            let view = View::Shell {
                server: &open.server,
                local: &open.local,
            };
            links::decide(address, view, list)
        }
        None => Step::Refuse,
    }
}

/// Shows `text` in Android's own brief message, over the shell's page and the
/// client's own alike. Runs on the thread of the screens.
fn toast(env: &mut JNIEnv<'_>, activity: &JObject<'_>, text: &str) {
    let shown: jni::errors::Result<()> = env.with_local_frame(8, |env| {
        let text = env.new_string(text)?;
        let toast = env
            .call_static_method(
                "android/widget/Toast",
                "makeText",
                "(Landroid/content/Context;Ljava/lang/CharSequence;I)Landroid/widget/Toast;",
                &[
                    JValue::Object(activity),
                    JValue::Object(&text),
                    // Toast.LENGTH_LONG.
                    JValue::Int(1),
                ],
            )?
            .l()?;
        env.call_method(&toast, "show", "()V", &[])?;
        Ok(())
    });
    if shown.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// Says `text` over whatever `webview` shows.
fn say(webview: &wry::WebView, text: String) {
    webview
        .handle()
        .exec(move |env, activity, _| toast(env, activity, &text));
}

/// Hands `url` to the system, saying `failed` when nothing opens it.
fn open_in_system(webview: &wry::WebView, url: Url, failed: String) {
    let intent = Intent::view(url, Target::System);
    webview.handle().exec(move |env, activity, _| {
        if intent::start(env, activity, &intent).is_err() {
            toast(env, activity, &failed);
        }
    });
}

/// Hands the video at `url` to its application. Without one, says so
/// (`missing`) and hands it to the system, which may say `failed`.
fn open_video(webview: &wry::WebView, url: Url, missing: String, failed: String) {
    let applications = video::intents(&url);
    let system = Intent::view(url, Target::System);
    webview.handle().exec(move |env, activity, _| {
        if applications
            .iter()
            .any(|intent| intent::start(env, activity, intent).is_ok())
        {
            return;
        }
        toast(env, activity, &missing);
        if intent::start(env, activity, &system).is_err() {
            toast(env, activity, &failed);
        }
    });
}

/// Starts the program that plays a stream, saying `missing` when it is not
/// installed and `failed` when Android refuses to start it.
fn open_program(webview: &wry::WebView, program: Intent, missing: String, failed: String) {
    webview.handle().exec(
        move |env, activity, _| match intent::start(env, activity, &program) {
            Ok(()) => {}
            Err(NotStarted::Missing) => toast(env, activity, &missing),
            Err(NotStarted::Failed) => toast(env, activity, &failed),
        },
    );
}

/// What to put in the form for the addresses Android opened the application
/// with. Android hands the same one over again when it recreates the
/// application, so an invitation this device already used is passed over.
fn opened(urls: &[Url]) -> Option<String> {
    let entry = urls
        .iter()
        .find_map(|url| crate::entry::parse(url.as_str()).ok())?;
    let used = entry.ticket().is_some_and(|ticket| {
        AndroidVault::from_android_context()
            .is_ok_and(|vault| crate::place::was_used(vault.directory(), ticket))
    });
    (!used).then(|| entry.link())
}

fn register_android_bindings() {
    tao::android_binding!(org_paapeos, android, Rust, android_setup, run_shell);
    wry::android_binding!(org_paapeos, android);
}

/// Registers JNI callbacks before Android invokes the generated activity.
#[allow(non_snake_case)]
#[allow(unsafe_code)]
#[no_mangle]
pub extern "system" fn JNI_OnLoad(
    _vm: *mut jni::sys::JavaVM,
    _reserved: *mut std::ffi::c_void,
) -> jni::sys::jint {
    register_android_bindings();
    jni::sys::JNI_VERSION_1_6
}

/// The system's locale tag, such as `pt-BR`.
#[allow(unsafe_code)]
fn system_language() -> Option<String> {
    let context = ndk_context::android_context();
    // SAFETY: Tao initializes ndk-context before invoking the native shell.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let tag = env.with_local_frame(8, |env| {
        let locale = env
            .call_static_method(
                "java/util/Locale",
                "getDefault",
                "()Ljava/util/Locale;",
                &[],
            )?
            .l()?;
        let tag = jni::objects::JString::from(
            env.call_method(&locale, "toLanguageTag", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        let tag: String = env.get_string(&tag)?.into();
        Ok::<_, jni::errors::Error>(tag)
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    tag.ok()
}

/// Signs in to the server of `entry`, saying what to show meanwhile.
/// `asked` is whether a person just gave the address.
async fn sign_in(
    entry: &Entry,
    asked: bool,
    show: impl Fn(Screen),
) -> Result<Option<String>, Problem> {
    let server = entry.server.as_str();
    let vault = AndroidVault::from_android_context().map_err(|error| Problem::Vault {
        reason: error.to_string(),
    })?;
    if let Some(ticket) = entry.ticket() {
        let credential = crate::auth::redeem_invitation(server, ticket, &vault)
            .await
            .map_err(|error| Problem::finish(server, &error))?;
        // Not remembering it only means seeing the form once more.
        let _ = crate::place::used(vault.directory(), ticket);
        return Ok(Some(credential));
    }
    match crate::auth::next(Some(server), asked, &vault).await {
        Next::Shell(credential) => Ok(credential),
        Next::Revoked => Err(Problem::Revoked),
        Next::Failed(error) => Err(Problem::client(server, &error)),
        Next::Ask | Next::Approve => {
            let approval = crate::auth::request_approval(server)
                .await
                .map_err(|error| Problem::client(server, &error))?;
            show(Screen::Approval {
                user_code: approval.user_code.clone(),
                verification_uri: approval.verification_uri_complete.clone(),
                expires_in: approval.expires_in,
            });
            crate::auth::finish_approval(server, &approval, &vault)
                .await
                .map(Some)
                .map_err(|error| Problem::finish(server, &error))
        }
    }
}

/// Keeps the address of `server` for the next start. Not remembering it only
/// means typing it again.
fn remember(server: &Url) {
    if let Ok(vault) = AndroidVault::from_android_context() {
        let _ = crate::place::save(vault.directory(), server);
    }
}

/// Runs `sign_in` on a thread of its own, as `attempt`.
fn connect(attempt: u64, entry: Entry, asked: bool, proxy: EventLoopProxy<ShellEvent>) {
    std::thread::spawn(move || {
        let value = entry.server.to_string();
        let show = |screen| {
            let _ = proxy.send_event(ShellEvent::Show(attempt, screen));
        };
        // Read here: the window's loop must not wait for the disk.
        let authorities = crate::authorities::installed();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Problem::Server {
                url: value.clone(),
                reason: error.to_string(),
            })
            .and_then(|runtime| {
                runtime.block_on(async {
                    let credential = sign_in(&entry, asked, &show).await?;
                    let (server, known) = (&entry.server, authorities.clone());
                    if !crate::auth::shell_is_off(server, credential.as_deref(), known).await {
                        return Ok(credential);
                    }
                    // Signed in: the next start asks this server again.
                    remember(server);
                    Err(Problem::ShellOff)
                })
            });
        match result {
            Ok(credential) => {
                let _ = proxy.send_event(ShellEvent::Open(
                    attempt,
                    entry.server,
                    credential,
                    authorities,
                ));
            }
            Err(problem) => show(Screen::Address {
                value,
                problem: Some(problem),
            }),
        }
    });
}

/// Asks the server, on a thread of its own, whether it still accepts the
/// device of `attempt`.
fn check_revocation(
    attempt: u64,
    server: String,
    credential: String,
    proxy: EventLoopProxy<ShellEvent>,
) {
    std::thread::spawn(move || {
        let revoked = AndroidVault::from_android_context()
            .ok()
            .zip(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok(),
            )
            .is_some_and(|(vault, runtime)| {
                runtime.block_on(crate::auth::confirm_revoked(&server, &credential, &vault))
            });
        let _ = proxy.send_event(ShellEvent::Checked(attempt, revoked));
    });
}

/// What the window's loop keeps about the client's own pages and the
/// attempt to sign in that is current: what an older one sends is ignored.
struct State {
    i18n: I18n,
    lang: Lang,
    attempt: u64,
    address: String,
    /// What the last attempt was made with, to try it again.
    entry: Option<Entry>,
    session: SessionSlot,
    bridge: Option<Bridge>,
    own_page: Arc<AtomicBool>,
    proxy: EventLoopProxy<ShellEvent>,
    runtime: tokio::runtime::Handle,
    /// What the server declares, and when it was read.
    listing: Option<(Instant, Listing)>,
    /// Screens and browser tabs open at a bounded pace.
    pace: Pace,
    updating: updates::Updating,
}

impl State {
    fn page(&self, screen: &Screen) -> String {
        if matches!(screen, Screen::Address { .. }) && updates::remembered().is_some() {
            render_remembering(screen, &self.i18n, self.lang)
        } else {
            render(screen, &self.i18n, self.lang)
        }
    }

    /// Withdraws the shell, its credential and any attempt under way.
    fn leave(&mut self) {
        self.attempt += 1;
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.listing = None;
        self.updating = updates::Updating::default();
        self.bridge = None;
        self.own_page.store(true, Ordering::SeqCst);
    }

    fn show(&self, webview: &wry::WebView, screen: &Screen) {
        self.own_page.store(true, Ordering::SeqCst);
        let _ = webview.load_html(&self.page(screen));
    }

    fn connect(&mut self, webview: &wry::WebView, entry: Entry, asked: bool) {
        self.leave();
        self.address = entry.server.to_string();
        self.entry = Some(entry.clone());
        self.show(
            webview,
            &Screen::Connecting {
                url: self.address.clone(),
            },
        );
        connect(self.attempt, entry, asked, self.proxy.clone());
    }

    fn message(&mut self, webview: &wry::WebView, message: Message) {
        match message {
            Message::Address(typed) => match crate::entry::parse(&typed) {
                Ok(entry) => self.connect(webview, entry, true),
                Err(refusal) => self.show(
                    webview,
                    &Screen::Address {
                        value: typed,
                        problem: Some(Problem::Refused(refusal)),
                    },
                ),
            },
            Message::ChangeAddress => {
                self.leave();
                self.show(
                    webview,
                    &Screen::Address {
                        value: self.address.clone(),
                        problem: None,
                    },
                );
            }
            Message::Retry => {
                if let Some(entry) = self.entry.clone() {
                    self.connect(webview, entry, true);
                }
            }
            // The last two are of the desktop's page about a gaming computer,
            // which this client does not show.
            Message::Continue | Message::Back | Message::PlayAgain => {}
        }
    }

    fn text(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_owned()
    }

    fn failure(&self, key: &str, reason: &str) -> String {
        self.text(key).replace("{reason}", reason)
    }

    /// Reads what the server declares, then comes back to the link.
    fn read_list(&self, address: String) {
        let Some(open) = current(&self.session) else {
            return;
        };
        let (proxy, attempt) = (self.proxy.clone(), self.attempt);
        self.runtime.spawn(async move {
            let listing =
                crate::auth::declared(open.server.as_str(), open.credential.as_deref()).await;
            let _ = proxy.send_event(ShellEvent::Listed(attempt, address, listing));
        });
    }

    /// Reads the server's gaming computers, then comes back to play one.
    fn read_computers(&self, asked: Asked) {
        let Some(open) = current(&self.session) else {
            return;
        };
        let (proxy, attempt) = (self.proxy.clone(), self.attempt);
        self.runtime.spawn(async move {
            let view =
                crate::auth::computers(open.server.as_str(), open.credential.as_deref()).await;
            let _ = proxy.send_event(ShellEvent::Computers(attempt, asked, view));
        });
    }

    /// Plays what was `asked`, now that the server told of its computers.
    fn play(
        &self,
        webview: &wry::WebView,
        asked: &Asked,
        view: Result<ComputersView, ClientError>,
    ) {
        let view = match view {
            Ok(view) => view,
            Err(error) => {
                self.unread(webview, "android.play.list", &error);
                return;
            }
        };
        match streaming::play(asked, &view) {
            Play::Start { program, intent } => {
                let text = |key| self.text(key).replace("{program}", program);
                open_program(
                    webview,
                    intent,
                    text("android.play.missing"),
                    text("android.play.failed"),
                );
            }
            Play::Silent(computer) => say(
                webview,
                self.text("android.play.silent")
                    .replace("{computer}", &computer),
            ),
            // Not over a page of the client's own.
            Play::Page if self.own_page.load(Ordering::SeqCst) => {}
            Play::Page => {
                let _ = webview.load_url(asked.page.as_str());
            }
        }
    }

    /// Says, with the text `key`, that the server could not be read; when it
    /// refused the device, finds out whether it was revoked.
    fn unread(&self, webview: &wry::WebView, key: &str, error: &ClientError) {
        if matches!(error, ClientError::Unauthorized(_)) {
            let _ = self.proxy.send_event(ShellEvent::Refused(self.attempt));
        }
        say(webview, self.failure(key, &error.to_string()));
    }

    /// Follows a link the screen does not show itself. Returns the service
    /// whose screen is to be opened, and where.
    fn follow(&mut self, webview: &wry::WebView, address: &str) -> Option<(DeclaredApp, Url)> {
        let session = current(&self.session);
        let listing = self
            .listing
            .as_ref()
            .filter(|(read, _)| read.elapsed() < links::LIST_LASTS)
            .map(|(_, listing)| listing);
        let own_page = self.own_page.load(Ordering::SeqCst);
        match step(own_page, session.as_ref(), address, listing) {
            Step::Stay | Step::Refuse => {}
            Step::Ask => self.read_list(address.to_owned()),
            Step::Load(url) => {
                let _ = webview.load_url(url.as_str());
            }
            Step::Service { app, address } => {
                if self.pace.allow(Instant::now()) {
                    return Some((app, address));
                }
            }
            Step::System(url) => {
                if self.pace.allow(Instant::now()) {
                    open_in_system(webview, url, self.text("android.link.open"));
                }
            }
            Step::Video(url) => {
                if self.pace.allow(Instant::now()) {
                    open_video(
                        webview,
                        url,
                        self.text("android.video.missing"),
                        self.text("android.link.open"),
                    );
                }
            }
            Step::Play(asked) => {
                if self.pace.allow(Instant::now()) {
                    self.read_computers(asked);
                }
            }
            Step::Undeclared => say(webview, self.text("android.link.undeclared")),
        }
        None
    }

    /// Loads the shell drawn from `local`.
    fn load_shell(&self, webview: &wry::WebView, local: &Url) {
        let url = local.join("shell").unwrap_or_else(|_| local.clone());
        self.own_page.store(false, Ordering::SeqCst);
        let _ = webview.load_url(url.as_str());
    }

    async fn open(
        &mut self,
        webview: &wry::WebView,
        server: Url,
        credential: Option<String>,
        authorities: Option<Vec<u8>>,
    ) {
        // The bridge calls this from its own tasks.
        let proxy = Mutex::new(self.proxy.clone());
        let attempt = self.attempt;
        let revoked = move || {
            let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = proxy.send_event(ShellEvent::Refused(attempt));
        };
        let kept = credential.clone();
        let texts = Texts::new(&self.i18n, self.lang);
        let started = Bridge::start(server.clone(), credential, authorities, texts, revoked).await;
        match started {
            Ok(next) => {
                remember(&server);
                let local = next.local().clone();
                *self.session.lock().unwrap_or_else(PoisonError::into_inner) = Some(Session {
                    server,
                    local: local.clone(),
                    credential: kept,
                });
                self.bridge = Some(next);
                self.load_shell(webview, &local);
                self.look(false);
            }
            Err(reason) => self.show(
                webview,
                &Screen::Address {
                    value: self.address.clone(),
                    problem: Some(Problem::Server {
                        url: server.to_string(),
                        reason,
                    }),
                },
            ),
        }
    }
}

/// Runs the shell on Android's native activity thread.
fn run_shell() {
    let event_loop = EventLoopBuilder::<ShellEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("paapeOS")
        .build(&event_loop)
        .expect("create Android window");
    let session: SessionSlot = Arc::new(Mutex::new(None));
    let own_page = Arc::new(AtomicBool::new(true));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("create Android shell runtime");
    let remembered = AndroidVault::from_android_context()
        .ok()
        .and_then(|vault| crate::place::load(vault.directory()))
        .and_then(|server| crate::entry::parse(server.as_str()).ok());
    updates::clean();
    let mut state = State {
        i18n: I18n::load().expect("the embedded translations"),
        lang: crate::page::language(system_language().as_deref()),
        attempt: 0,
        address: String::new(),
        entry: None,
        session: session.clone(),
        bridge: None,
        own_page: own_page.clone(),
        proxy: proxy.clone(),
        runtime: runtime.handle().clone(),
        listing: None,
        pace: links::pace(),
        updating: updates::Updating::default(),
    };
    // The first run asks for the address; later ones go to the server.
    let first = match &remembered {
        Some(entry) => Screen::Connecting {
            url: entry.server.to_string(),
        },
        None => Screen::Address {
            value: String::new(),
            problem: None,
        },
    };
    let webview = WebViewBuilder::new()
        .with_html(state.page(&first))
        .with_navigation_handler({
            let proxy = proxy.clone();
            let session = session.clone();
            let own_page = own_page.clone();
            move |address| {
                let own_page = own_page.load(Ordering::SeqCst);
                let stays =
                    step(own_page, current(&session).as_ref(), &address, None) == Step::Stay;
                if !stays {
                    let _ = proxy.send_event(ShellEvent::Link(address));
                }
                stays
            }
        })
        // Android's Back returns from a page about an update to the shell
        // without asking anybody: the page that starts says whose it is.
        // Otherwise the shell's links would leave for the browser, with the
        // shell's private origin.
        .with_on_page_load_handler({
            let session = session.clone();
            let own_page = own_page.clone();
            move |event, address| {
                if matches!(event, PageLoadEvent::Started) {
                    let shell = current(&session)
                        .zip(Url::parse(&address).ok())
                        .is_some_and(|(open, page)| links::is_shell(&page, &open.local));
                    own_page.store(!shell, Ordering::SeqCst);
                }
            }
        })
        // Android's web view has one window and navigates it instead; should
        // it ever ask for another, the same rules answer.
        .with_new_window_req_handler({
            let proxy = proxy.clone();
            move |address, _features| {
                let _ = proxy.send_event(ShellEvent::Link(address));
                NewWindowResponse::Deny
            }
        })
        .with_ipc_handler({
            let proxy = proxy.clone();
            move |request: wry::http::Request<String>| {
                // The server's pages never move the client elsewhere, nor
                // while a page of the client's own takes the shell's place.
                let from_shell = current(&session)
                    .is_some_and(|open| request.uri().host() == open.local.host_str());
                if from_shell || !own_page.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(message) = update::read_message(request.body()) {
                    let _ = proxy.send_event(ShellEvent::Update(message));
                } else if let Some(message) = read_message(request.body()) {
                    let _ = proxy.send_event(ShellEvent::Message(message));
                }
            }
        })
        .build(&window)
        .expect("create Android webview");
    if let Some(entry) = remembered {
        state.address = entry.server.to_string();
        state.entry = Some(entry.clone());
        connect(state.attempt, entry, false, proxy);
    }
    let shell_id = window.id();
    let mut services = std::collections::HashMap::new();
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        let mut service = None;
        match event {
            Event::Opened { urls } => {
                if let Some(value) = opened(&urls) {
                    // Never inject an invitation into the server's shell. Load the
                    // native connection form and let the person confirm redemption.
                    state.leave();
                    state.show(
                        &webview,
                        &Screen::Address {
                            value,
                            problem: None,
                        },
                    );
                }
            }
            Event::UserEvent(ShellEvent::Message(message)) => state.message(&webview, message),
            Event::UserEvent(ShellEvent::Update(message)) => state.update(&webview, message),
            Event::UserEvent(ShellEvent::Looked(attempt, source, answer))
                if attempt == state.attempt =>
            {
                state.looked(&webview, source, answer);
            }
            Event::UserEvent(ShellEvent::Script(download, script)) if !download.is_cancelled() => {
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(ShellEvent::Fetched(download, result)) if !download.is_cancelled() => {
                state.fetched(&webview, result);
            }
            Event::UserEvent(ShellEvent::Link(address)) => {
                service = state.follow(&webview, &address);
            }
            Event::UserEvent(ShellEvent::Listed(attempt, address, listing))
                if attempt == state.attempt =>
            {
                match listing {
                    Ok(listing) => {
                        state.listing = Some((Instant::now(), listing));
                        service = state.follow(&webview, &address);
                    }
                    Err(error) => state.unread(&webview, "android.link.list", &error),
                }
            }
            Event::UserEvent(ShellEvent::Computers(attempt, asked, view))
                if attempt == state.attempt =>
            {
                state.play(&webview, &asked, view);
            }
            Event::UserEvent(ShellEvent::Show(attempt, screen)) if attempt == state.attempt => {
                state.show(&webview, &screen);
            }
            Event::UserEvent(ShellEvent::Open(attempt, server, credential, authorities))
                if attempt == state.attempt =>
            {
                runtime.block_on(state.open(&webview, server, credential, authorities));
            }
            Event::UserEvent(ShellEvent::Refused(attempt)) if attempt == state.attempt => {
                if let Some(Session {
                    server,
                    credential: Some(credential),
                    ..
                }) = current(&state.session)
                {
                    let server = server.to_string();
                    check_revocation(attempt, server, credential, state.proxy.clone());
                }
            }
            Event::UserEvent(ShellEvent::Checked(attempt, revoked)) if attempt == state.attempt => {
                if revoked {
                    state.leave();
                    state.show(
                        &webview,
                        &Screen::Address {
                            value: state.address.clone(),
                            problem: Some(Problem::Revoked),
                        },
                    );
                } else if let Some(bridge) = &state.bridge {
                    bridge.reset_revocation_notice();
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested | WindowEvent::Destroyed,
                ..
            } => {
                if window_id == shell_id {
                    state.bridge = None;
                    *control_flow = ControlFlow::Exit;
                } else {
                    services.remove(&window_id);
                }
            }
            _ => {}
        }
        let open = service.zip(current(&state.session));
        if let Some(((app, address), session)) = open {
            let opened = WindowBuilder::new()
                .with_title(&app.name)
                .with_activity_name("ServiceActivity".to_owned())
                .build(target)
                .map_err(|error| error.to_string())
                .and_then(|window| {
                    let screen = WebViewBuilder::new()
                        .with_url(address.as_str())
                        .with_navigation_handler(move |to| {
                            links::service_shows(&app, &to, &session.server, &session.local)
                        })
                        .build(&window)
                        .map_err(|error| error.to_string())?;
                    Ok((window, screen))
                });
            match opened {
                Ok((window, screen)) => {
                    services.insert(window.id(), (screen, window));
                }
                Err(error) => say(&webview, state.failure("android.link.screen", &error)),
            }
        }
    });
}

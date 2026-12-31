//! Android entry point for the native Wry shell.

mod downloads;
mod reports;
mod updates;

use crate::attempt::{sign_in, Attempt, Came, Way};
use crate::auth::Given;
use crate::bridge::Bridge;
use crate::entry::{Entry, Handed};
use crate::gate;
use crate::installer::Hand;
use crate::intent::{self, Intent, NotStarted, Target};
use crate::links::{self, Listing, Reading, Step, View};
use crate::page::{render_beside, Beside, Problem, Screen};
use crate::streaming::{self, Asked, Play};
use crate::update::{self, Answer, Cancel, Failure, Newer};
use crate::vault::AndroidVault;
use crate::video;
use jni::objects::{JObject, JValue};
use jni::JNIEnv;
use paapeos_client::{ClientError, Url};
use paapeos_core::gaming::ComputersView;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_core::session::{ApplicationSignIn, PasswordSignIn, PHONE_CLIENT};
use paapeos_desktop::attempt::Owed;
use paapeos_desktop::download::{self, Saved};
use paapeos_desktop::failure::Desk;
use paapeos_desktop::links::{sign_in_asked, sign_in_elsewhere, DeclaredApp, Pace, Shown};
use paapeos_desktop::page::{bar_action, read_message, service_bar, BarAction, Message};
use paapeos_desktop::proxy::Texts;
use paapeos_desktop::signin::{AsksCode, SignedOut, Standing, TypedCode, Wake};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::android::WindowBuilderExtAndroid;
use tao::window::{Window, WindowBuilder, WindowId};
use tokio::sync::oneshot;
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
    /// The server of an attempt hands out a newer version of this client.
    Newer(u64, Newer),
    /// A page of an attempt to sign in.
    Show(u64, Screen),
    /// An attempt signed in: open its shell, with the credential and the
    /// authorities the person added to the phone.
    Open(u64, Url, Option<String>, Option<Vec<u8>>),
    /// The page at this address is whole on the screen.
    Shown(String),
    /// Nothing on this device takes the key of a second factor.
    NoAuthenticator,
    /// The code that was copied, for the page that asked for it.
    Pasted(String),
    /// The server refused a request of an attempt's shell.
    Refused(u64),
    /// How the device stands with the server of an attempt, asked after a
    /// refusal.
    Checked(u64, Standing),
    /// What one of the client's own pages asks.
    Message(Message),
    /// What a page of signing in asks.
    Gate(gate::Message),
    /// An address the screen was asked to show and does not show itself.
    Link(String),
    /// The bar of a service's screen asked to return to paapeOS or to close it.
    ServiceBar(WindowId, BarAction),
    /// The application of a service's screen sent it to sign in here.
    SignIn(WindowId, DeclaredApp, ApplicationSignIn),
    /// Where that screen goes on to; without an answer, the page it was
    /// opening.
    Entrance(WindowId, Result<Url, String>),
    /// What an attempt's server declares, read for the links that wait for it.
    Listed(u64, Result<Listing, ClientError>),
    /// The gaming computers of an attempt's server, read to play one.
    Computers(u64, Asked, Result<ComputersView, ClientError>),
    /// What a page about updates asks.
    Update(update::Message),
    /// What an attempt's look for a newer version ended in.
    Looked(u64, updates::Source, Answer),
    /// A script for the page of a download, while nobody cancels it.
    Script(Cancel, String),
    /// How the download of a newer version ended.
    Fetched(Cancel, Result<std::path::PathBuf, Failure>),
    /// How the download of a file ended.
    Downloaded(Cancel, Result<Saved, download::Failure>),
    /// What became of sending a report.
    Reported(Result<(), ClientError>),
    /// Whether this device signed out, or why it could not forget its
    /// credential.
    SignedOut(u64, Result<SignedOut, String>),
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

/// Has the page of two-step verification show which kind of app is needed, as
/// it does by itself where a browser says nothing.
const NO_AUTHENTICATOR: &str = "(()=>{const a=document.querySelector(\"a[data-opens][href^='otpauth:']\");if(a)location.replace(a.dataset.opens)})()";
/// Puts the cursor in the field of the code.
const CODE_FIELD: &str =
    "(()=>{const f=document.querySelector('[data-digits] input');if(f)f.focus()})()";

fn current(session: &SessionSlot) -> Option<Session> {
    session
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// What to do with `address`, asked for on the page that is shown now.
fn step(own_page: bool, session: Option<&Session>, address: &str, list: Option<&Listing>) -> Step {
    match session {
        _ if own_page => {
            let shell = session.map(|open| &open.local);
            links::decide(address, View::Own { shell }, None)
        }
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

/// Tells Android that what was typed on the page before let the person in,
/// so that the phone's password manager offers to keep it: no page of a
/// browser follows, from which it would know. Without such a manager it does
/// nothing. Runs on the thread of the screens.
fn keep_typed(env: &mut JNIEnv<'_>, activity: &JObject<'_>) {
    let told: jni::errors::Result<()> = env.with_local_frame(8, |env| {
        let class = env.find_class("android/view/autofill/AutofillManager")?;
        let manager = env
            .call_method(
                activity,
                "getSystemService",
                "(Ljava/lang/Class;)Ljava/lang/Object;",
                &[JValue::Object(&class)],
            )?
            .l()?;
        if !manager.is_null() {
            env.call_method(&manager, "commit", "()V", &[])?;
        }
        Ok(())
    });
    if told.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

/// Leaves `webview` nothing to go back to. Runs on the thread of the screens.
fn forget_behind(env: &mut JNIEnv<'_>, webview: &JObject<'_>) {
    if env
        .call_method(webview, "clearHistory", "()V", &[])
        .is_err()
    {
        let _ = env.exception_clear();
    }
}

/// Loads `url` after the page that `webview` was told to show before it. Wry
/// has the view load a page of the client's own from its queue, which waits
/// until the view is on the screen, and an address at once: when the server
/// answers before that, its shell would be loaded first, and the page that says
/// it is connecting would then take its place and stay.
fn load_in_turn(webview: &wry::WebView, url: &Url) {
    let url = url.to_string();
    webview.handle().exec(move |env, _, webview| {
        let told: jni::errors::Result<()> = env.with_local_frame(4, |env| {
            let url = env.new_string(&url)?;
            env.call_method(
                webview,
                "loadUrlMainThread",
                "(Ljava/lang/String;)V",
                &[JValue::Object(&url)],
            )?;
            Ok(())
        });
        if told.is_err() && env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
        }
    });
}

/// Says `text` over whatever `webview` shows.
fn say(webview: &wry::WebView, text: String) {
    webview
        .handle()
        .exec(move |env, activity, _| toast(env, activity, &text));
}

/// Sends the screen of a service on to where it is let in. When it is not, and
/// it has shown nothing yet, the page the person touched is opened in the
/// phone's browser, where they may sign in, and the empty screen goes; one that
/// is showing a page opens nothing by itself. `failed` is said when nothing on
/// the phone opens it.
fn enter(screen: &wry::WebView, shown: &Shown, answer: Result<Url, String>, failed: String) {
    let page = match answer {
        Ok(url) => {
            shown.goes_to(url.as_str());
            let _ = screen.load_url(url.as_str());
            return;
        }
        Err(page) => page,
    };
    if !shown.nothing() {
        return;
    }
    if let Ok(url) = Url::parse(&page) {
        open_in_system(screen, url, failed);
    }
    screen.handle().exec(|env, activity, _| {
        let _ = env.call_method(activity, "finish", "()V", &[]);
    });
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

/// Hands the key at `url` to the authenticator app. When there is none, the
/// page is told, and shows which kind is needed.
fn open_authenticator(webview: &wry::WebView, url: Url, proxy: &EventLoopProxy<ShellEvent>) {
    let intent = Intent::view(url, Target::System);
    let proxy = Mutex::new(proxy.clone());
    webview.handle().exec(move |env, activity, _| {
        if intent::start(env, activity, &intent).is_err() {
            let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = proxy.send_event(ShellEvent::NoAuthenticator);
        }
    });
}

/// Asks Android whether anything here takes such a key, before its person
/// presses the button for it.
fn look_for_an_authenticator(webview: &wry::WebView, proxy: &EventLoopProxy<ShellEvent>) {
    let Ok(any) = Url::parse("otpauth://totp/paapeOS") else {
        return;
    };
    let intent = Intent::view(any, Target::System);
    let proxy = Mutex::new(proxy.clone());
    webview.handle().exec(move |env, activity, _| {
        if intent::answers(env, activity, &intent) == Some(false) {
            let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = proxy.send_event(ShellEvent::NoAuthenticator);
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

/// Whether this device already used the invitation of `entry`: Android hands
/// the same one over again when it recreates the application.
fn already_used(entry: &Entry) -> bool {
    entry.ticket().is_some_and(|ticket| {
        AndroidVault::from_android_context()
            .is_ok_and(|vault| crate::place::was_used(vault.directory(), ticket))
    })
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

/// Keeps the address of `server` for the next start. Not remembering it only
/// means typing it again.
fn remember(server: &Url) {
    if let Ok(vault) = AndroidVault::from_android_context() {
        let _ = crate::place::save(vault.directory(), server);
    }
}

/// Runs `attempt` on a thread of its own, as the one of this `number`: it
/// ends even when the thread panics, and at once when it was `left`. `wake`
/// has its wait for an approval ask the server at once.
fn connect(
    number: u64,
    attempt: Attempt,
    wake: Wake,
    left: oneshot::Receiver<()>,
    proxy: EventLoopProxy<ShellEvent>,
) {
    let server = attempt.entry.server.clone();
    let ended = Screen::Address {
        value: server.to_string(),
        problem: Some(Problem::inside(server.as_str())),
    };
    let tell = proxy.clone();
    let owed = Owed::new(ShellEvent::Show(number, ended), move |event| {
        let _ = tell.send_event(event);
    });
    std::thread::spawn(move || {
        let show = |screen| {
            let _ = proxy.send_event(ShellEvent::Show(number, screen));
        };
        let tell = |newer| {
            let _ = proxy.send_event(ShellEvent::Newer(number, newer));
        };
        // Read here: the window's loop must not wait for the disk.
        let authorities = crate::authorities::installed();
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Problem::Server {
                url: server.to_string(),
                reason: error.to_string(),
            })
            .and_then(|runtime| {
                let came = async {
                    let vault =
                        AndroidVault::from_android_context().map_err(|error| Problem::Vault {
                            reason: error.to_string(),
                        })?;
                    let directory = vault.directory();
                    let came = sign_in(attempt, &vault, directory, &wake, show, tell).await?;
                    let Came::In(credential) = &came else {
                        return Ok(came);
                    };
                    let known = authorities.clone();
                    if !crate::auth::shell_is_off(&server, credential.as_deref(), known).await {
                        return Ok(came);
                    }
                    // Signed in: the next start asks this server again.
                    remember(&server);
                    Err(Problem::ShellOff)
                };
                runtime.block_on(async {
                    tokio::select! {
                        biased;
                        // Nobody hears how it ended.
                        _ = left => Err(Problem::inside(server.as_str())),
                        came = came => came,
                    }
                })
            });
        owed.answer(match result {
            Ok(Came::In(credential)) => ShellEvent::Open(number, server, credential, authorities),
            Ok(Came::To(screen)) => ShellEvent::Show(number, *screen),
            Err(problem) => ShellEvent::Show(
                number,
                Screen::Address {
                    value: server.to_string(),
                    problem: Some(problem),
                },
            ),
        });
    });
}

/// Asks the server, on a thread of its own, how the device of `attempt`
/// stands, after it refused a request.
fn check_revocation(
    attempt: u64,
    server: String,
    credential: Option<String>,
    proxy: EventLoopProxy<ShellEvent>,
) {
    let owed = Owed::new(Standing::Same, move |standing| {
        let _ = proxy.send_event(ShellEvent::Checked(attempt, standing));
    });
    std::thread::spawn(move || {
        let standing = AndroidVault::from_android_context()
            .ok()
            .zip(
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok(),
            )
            .map_or(Standing::Same, |(vault, runtime)| {
                let credential = credential.as_deref();
                runtime.block_on(crate::auth::confirm_revoked(&server, credential, &vault))
            });
        owed.answer(standing);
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
    /// The name the person asks to be let in with.
    name: Option<String>,
    session: SessionSlot,
    bridge: Option<Bridge>,
    own_page: Arc<AtomicBool>,
    /// Whether the client's page asks for a server's address.
    asking: Cell<bool>,
    /// Whether what is shown gives way to the link of a server
    /// ([`Screen::gives_way`]).
    idle: Cell<bool>,
    proxy: EventLoopProxy<ShellEvent>,
    runtime: tokio::runtime::Handle,
    /// What the server declares, and when it was read.
    listing: Option<(Instant, Listing)>,
    /// The read of it, for the links that wait.
    reading: Reading,
    /// A newer version of this client, and the server that hands it out.
    newer: Option<Newer>,
    /// The server began to ask for a sign-in while its shell was open.
    asks_now: bool,
    /// The attempt that is current ends when this is dropped.
    under_way: Option<oneshot::Sender<()>>,
    /// Has its wait for an approval ask the server at once.
    wake: Wake,
    /// Screens and browser tabs open at a bounded pace.
    pace: Pace,
    updating: updates::Updating,
    downloading: downloads::Downloading,
    desk: RefCell<Desk>,
    /// The sign-in whose page asks for a code, and whether for a recovery
    /// code.
    code: RefCell<Option<(AsksCode, bool)>>,
    /// A page of a failure asks the server again, or a password or a code was
    /// sent, and there is no answer yet.
    trying: bool,
    /// What the attempt came to while the person looks at a report.
    held: Option<ShellEvent>,
    /// A key went to the authenticator app, whose code is typed on the way
    /// back.
    handed: Cell<bool>,
}

impl State {
    fn page(&self, screen: &Screen) -> String {
        let beside = Beside {
            remembering: matches!(screen, Screen::Address { .. })
                && updates::remembered().is_some(),
            newer: self.newer.as_ref(),
        };
        render_beside(screen, beside, &self.i18n, self.lang)
    }

    /// Withdraws the shell, its credential and any attempt under way.
    fn leave(&mut self) {
        self.attempt += 1;
        drop(self.under_way.take());
        self.trying = false;
        self.held = None;
        *self.session.lock().unwrap_or_else(PoisonError::into_inner) = None;
        self.listing = None;
        self.reading = Reading::default();
        self.updating = updates::Updating::default();
        self.downloading = downloads::Downloading::default();
        self.bridge = None;
        self.own_page.store(true, Ordering::SeqCst);
    }

    fn show(&self, webview: &wry::WebView, screen: &Screen) {
        let mut desk = self.desk.borrow_mut();
        match screen {
            Screen::Address {
                problem: Some(Problem::Failed(failure)),
                ..
            } => {
                if !desk.failed(failure) {
                    return;
                }
            }
            Screen::Report(_) => {}
            other => desk.visit(other.place()),
        }
        drop(desk);
        self.own_page.store(true, Ordering::SeqCst);
        self.asking.set(matches!(screen, Screen::Address { .. }));
        self.idle.set(screen.gives_way());
        *self.code.borrow_mut() = match screen {
            Screen::Code { asks, recovery, .. } => Some((asks.clone(), *recovery)),
            _ => None,
        };
        let _ = webview.load_html(&self.page(screen));
    }

    fn connect(&mut self, webview: &wry::WebView, entry: Entry, given: Given) {
        self.connect_by(webview, entry, given, Way::Known);
    }

    /// The same, signing in by `way`. The page where a password was typed
    /// stays until the server answers.
    fn connect_by(&mut self, webview: &wry::WebView, entry: Entry, given: Given, way: Way) {
        self.leave();
        self.address = entry.server.to_string();
        self.entry = Some(entry.clone());
        if matches!(way, Way::Password(_) | Way::Code { .. }) {
            self.trying = true;
        } else {
            let url = self.address.clone();
            self.show(webview, &Screen::Connecting { url });
        }
        self.begin(entry, given, way);
    }

    /// Begins an attempt under the present number, in the place of any other.
    fn begin(&mut self, entry: Entry, given: Given, way: Way) {
        let attempt = Attempt {
            entry,
            given,
            way,
            kept: self.name.clone(),
            now: self.asks_now,
        };
        let (under_way, left) = oneshot::channel();
        self.under_way = Some(under_way);
        self.wake = Wake::default();
        let wake = self.wake.clone();
        connect(self.attempt, attempt, wake, left, self.proxy.clone());
    }

    /// Signs in with what was typed. While the server is asked, another press
    /// sends nothing.
    fn password(&mut self, webview: &wry::WebView, typed: PasswordSignIn) {
        let Some(entry) = self.entry.clone().filter(|_| !self.trying) else {
            return;
        };
        if let Some(name) = crate::place::usable_name(&typed.name) {
            self.name = Some(name);
        }
        let way = Way::Password(PasswordSignIn {
            device: PHONE_CLIENT.to_owned(),
            ..typed
        });
        self.connect_by(webview, entry.confirmed(), Given::Asked, way);
    }

    /// Signs in with the code typed after them.
    fn code(&mut self, webview: &wry::WebView, typed: TypedCode) {
        let Some(entry) = self.entry.clone().filter(|_| !self.trying) else {
            return;
        };
        let Some((asks, recovery)) = self.code.take() else {
            return;
        };
        let way = Way::Code {
            asks,
            typed,
            recovery,
        };
        self.connect_by(webview, entry.confirmed(), Given::Asked, way);
    }

    /// The page of a code again, for the other kind of it.
    fn other_code(&self, webview: &wry::WebView, recovery: bool) {
        let waits = self.code.borrow_mut().take();
        if let Some((asks, _)) = waits {
            self.show(
                webview,
                &Screen::Code {
                    url: self.address.clone(),
                    asks,
                    recovery,
                    refused: None,
                },
            );
        }
    }

    /// Gives up what waits at the server of the last attempt, and asks who
    /// signs in there.
    fn ask_again(&mut self, webview: &wry::WebView) {
        self.leave();
        let Some(entry) = self.entry.clone() else {
            return self.ask(webview, self.address.clone(), None);
        };
        if let Ok(vault) = AndroidVault::from_android_context() {
            crate::auth::give_up(entry.server.as_str(), &vault);
        }
        let given = Given::again(&entry);
        self.connect_by(webview, entry, given, Way::Asked);
    }

    /// Answers a page of signing in.
    fn gate(&mut self, webview: &wry::WebView, message: gate::Message) {
        match message {
            gate::Message::Name(typed) => {
                let Some(entry) = self.entry.clone() else {
                    return self.ask(webview, self.address.clone(), None);
                };
                let Some(name) = crate::place::usable_name(&typed) else {
                    return self.ask_name(webview, typed, true);
                };
                self.name = Some(name.clone());
                let way = Way::Device(name);
                self.connect_by(webview, entry.confirmed(), Given::Asked, way);
            }
            gate::Message::NameAgain => self.ask_again(webview),
            // Its page says how to install it, in the browser that keeps it.
            gate::Message::Certificate(typed) => match crate::entry::parse(&typed) {
                Ok(entry) => {
                    if let Ok(page) = entry.server.join("trust") {
                        open_in_system(webview, page, self.text("android.link.open"));
                    }
                }
                Err(refusal) => self.ask(webview, typed, Some(Problem::Refused(refusal))),
            },
        }
    }

    /// Asks for the person's name, for the server of the last attempt.
    fn ask_name(&self, webview: &wry::WebView, name: String, wrong: bool) {
        self.show(
            webview,
            &Screen::Name {
                url: self.address.clone(),
                name,
                wrong,
            },
        );
    }

    fn message(&mut self, webview: &wry::WebView, message: Message) {
        match message {
            Message::Address(typed) => match crate::entry::parse(&typed) {
                Ok(entry) => {
                    self.asks_now = false;
                    self.connect(webview, entry, Given::Asked);
                }
                Err(refusal) => self.show(
                    webview,
                    &Screen::Address {
                        value: typed,
                        problem: Some(Problem::Refused(refusal)),
                    },
                ),
            },
            Message::ChangeAddress => self.change_server(webview),
            Message::Retry => {
                if let Some(entry) = self.entry.clone() {
                    let given = Given::again(&entry);
                    self.connect(webview, entry, given);
                }
            }
            Message::Password(typed) => self.password(webview, typed),
            Message::Code(typed) => self.code(webview, typed),
            Message::WithRecovery => self.other_code(webview, true),
            Message::WithApp => self.other_code(webview, false),
            Message::KeepTrying => self.keep_trying(),
            Message::Report => {
                let sheet = self.desk.borrow_mut().ask();
                if let Some(sheet) = sheet {
                    self.show(webview, &Screen::Report(sheet));
                }
            }
            Message::ReportSend(note) => self.send_report(webview, &note),
            Message::ReportClose => self.close_report(webview, false),
            Message::ReportDiscard => self.close_report(webview, true),
            Message::Back => self.back(webview),
            Message::SignOut => self.sign_out(webview),
            Message::DownloadCancel => {
                self.downloading = downloads::Downloading::default();
                self.back(webview);
            }
            Message::DownloadRetry => self.download_again(webview),
            Message::DownloadOpen => self.hand(webview, Hand::Open),
            Message::DownloadSend => self.hand(webview, Hand::Send),
            // Of pages only the desktop shows.
            Message::Continue
            | Message::Trust
            | Message::PlayAgain
            | Message::WithDevice
            | Message::WithPassword => {}
        }
    }

    /// Asks for a server's address. The credential of the present one stays
    /// in the vault: its own address opens it again.
    fn change_server(&mut self, webview: &wry::WebView) {
        self.leave();
        self.ask(webview, self.address.clone(), None);
    }

    /// Shows the form for a server's address.
    fn ask(&self, webview: &wry::WebView, value: String, problem: Option<Problem>) {
        self.show(webview, &Screen::Address { value, problem });
    }

    /// Signs this device out, now that the person confirmed it, on a thread
    /// of its own.
    fn sign_out(&mut self, webview: &wry::WebView) {
        let Some(open) = current(&self.session) else {
            return;
        };
        // First: a request of the shell under way must not be taken for a
        // revocation.
        self.leave();
        self.show(webview, &Screen::SignOut { doing: true });
        let (proxy, attempt, runtime) = (self.proxy.clone(), self.attempt, self.runtime.clone());
        std::thread::spawn(move || {
            let result = AndroidVault::from_android_context().and_then(|vault| {
                let (server, credential) = (open.server.as_str(), open.credential.as_deref());
                runtime.block_on(crate::auth::sign_out(server, credential, &vault))
            });
            let result = result.map_err(|error| error.to_string());
            let _ = proxy.send_event(ShellEvent::SignedOut(attempt, result));
        });
    }

    fn signed_out(&self, webview: &wry::WebView, result: Result<SignedOut, String>) {
        let _ = webview.clear_all_browsing_data();
        let problem = match result {
            Ok(SignedOut::Ended) => None,
            Ok(told) => Some(Problem::SignedOut(told)),
            Err(reason) => Some(Problem::Forget { reason }),
        };
        self.ask(webview, self.address.clone(), problem);
    }

    /// Answers what another application handed over. Only an invitation takes
    /// the place of what is shown, and an address only that of the form that
    /// asks for one: anything else gets a line, and the shell stays.
    fn opened(&mut self, webview: &wry::WebView, urls: &[Url]) {
        let entry = match crate::entry::handed(urls.iter().map(Url::as_str)) {
            Handed::Invitation(entry) if already_used(&entry) => return,
            Handed::Invitation(entry) => entry,
            Handed::Server(entry) => return self.linked(webview, entry),
            Handed::Address(entry) if self.asking.get() => entry,
            Handed::Address(_) | Handed::Other => {
                return say(webview, self.text("android.shared.nothing"));
            }
        };
        // Never inject an invitation into the server's shell. Load the native
        // connection form and let the person confirm redemption.
        self.leave();
        self.ask(webview, entry.link(), None);
    }

    /// Goes to the server a link of its own page brought, unless this device
    /// is in already, asks its own server, or waits to be let in. Any page may
    /// hold such a link, so none of those is left for it.
    fn linked(&mut self, webview: &wry::WebView, entry: Entry) {
        let here = self
            .entry
            .as_ref()
            .is_some_and(|own| own.server == entry.server);
        let busy = current(&self.session).is_some() || self.trying || !self.idle.get();
        match (busy, here && !self.asking.get()) {
            (_, true) => {}
            (true, false) => say(webview, self.text("android.shared.nothing")),
            (false, false) => {
                self.asks_now = false;
                self.connect(webview, entry, Given::Linked);
            }
        }
    }

    fn text(&self, key: &str) -> String {
        self.i18n.t(self.lang, key).to_owned()
    }

    fn failure(&self, key: &str, reason: &str) -> String {
        self.text(key).replace("{reason}", reason)
    }

    /// Reads what the server declares, then comes back to the link. One read
    /// serves every link that needs it meanwhile.
    fn read_list(&mut self, address: String) {
        let Some(open) = current(&self.session) else {
            return;
        };
        if !self.reading.wants(address) {
            return;
        }
        let (proxy, attempt) = (self.proxy.clone(), self.attempt);
        let unread = Err(ClientError::Unreachable("no answer".to_owned()));
        let owed = Owed::new(unread, move |listing| {
            let _ = proxy.send_event(ShellEvent::Listed(attempt, listing));
        });
        self.runtime.spawn(async move {
            let (server, credential) = (open.server.as_str(), open.credential.as_deref());
            owed.answer(crate::auth::declared(server, credential).await);
        });
    }

    /// Asks the server to let the screen `id` of `app` in as this device's
    /// person: the credential goes to the server alone, and the screen is
    /// given what the server answers for it. `first` says that this is still
    /// the opening that the person asked for, which was counted.
    fn sign_in_screen(
        &mut self,
        id: WindowId,
        app: DeclaredApp,
        asked: ApplicationSignIn,
        first: bool,
    ) {
        let Some(open) = current(&self.session) else {
            return;
        };
        let Some(credential) = open.credential else {
            let page = Err(asked.to);
            let _ = self.proxy.send_event(ShellEvent::Entrance(id, page));
            return;
        };
        if !first && !self.pace.allow(Instant::now()) {
            return;
        }
        let proxy = self.proxy.clone();
        self.runtime.spawn(async move {
            let answer = crate::auth::enter(open.server.as_str(), &credential, &app, &asked).await;
            let _ = proxy.send_event(ShellEvent::Entrance(id, answer.ok_or(asked.to)));
        });
    }

    /// Goes on by how this device stands with the server, after a refusal.
    fn checked(&mut self, webview: &wry::WebView, standing: Standing) {
        match (standing, self.entry.clone()) {
            (Standing::Same, _) => {
                if let Some(bridge) = &self.bridge {
                    bridge.reset_refusal_notice();
                }
            }
            (Standing::AsksNow, Some(entry)) => {
                self.asks_now = true;
                self.connect(webview, entry, Given::Asked);
            }
            (Standing::Revoked | Standing::AsksNow, _) => {
                self.leave();
                self.ask(webview, self.address.clone(), Some(Problem::Revoked));
            }
        }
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
            Play::Unknown(computer) => say(
                webview,
                self.text("android.play.unknown")
                    .replace("{computer}", &computer)
                    .replace("{program}", streaming::PROGRAM),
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
            Step::Authenticator(url) => {
                if self.pace.allow(Instant::now()) {
                    self.handed.set(true);
                    open_authenticator(webview, url, &self.proxy);
                }
            }
            Step::Share(text) => {
                if self.pace.allow(Instant::now()) {
                    let failed = self.text("android.link.open");
                    webview.handle().exec(move |env, activity, _| {
                        if !intent::share(env, activity, &text) {
                            toast(env, activity, &failed);
                        }
                    });
                }
            }
            Step::Paste => {
                let proxy = Mutex::new(self.proxy.clone());
                webview.handle().exec(move |env, activity, _| {
                    let code = intent::copied(env, activity);
                    if let Some(code) = code.as_deref().and_then(links::code_in) {
                        let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
                        let _ = proxy.send_event(ShellEvent::Pasted(code));
                    }
                });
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
            Step::Download(file) => {
                if self.pace.allow(Instant::now()) {
                    self.download_file(webview, file);
                }
            }
            Step::SignOut => self.show(webview, &Screen::SignOut { doing: false }),
            Step::ChangeServer => self.change_server(webview),
            Step::Undeclared => say(webview, self.text("android.link.undeclared")),
        }
        None
    }

    /// Loads the shell drawn from `local`. When its person signed in just now,
    /// `entered`, the server may have something to offer first (ADR 90).
    fn load_shell(&self, webview: &wry::WebView, local: &Url, entered: bool) {
        self.desk.borrow_mut().visit("shell");
        let page = if entered { "shell?entered=1" } else { "shell" };
        let url = local.join(page).unwrap_or_else(|_| local.clone());
        self.own_page.store(false, Ordering::SeqCst);
        self.asking.set(false);
        self.idle.set(false);
        load_in_turn(webview, &url);
    }

    /// A page came to the screen. While no shell is open it is one of the
    /// client's own, and behind it may be the shell of a server that was left:
    /// it is forgotten, so that Android's Back leaves the application. The
    /// pages that lead to a shell are forgotten as it arrives (`Window.kt`).
    ///
    /// On the page that hands a key to an authenticator app, `address`, it is
    /// asked first whether there is one.
    fn shown(&self, webview: &wry::WebView, address: &str) {
        let Some(open) = current(&self.session) else {
            webview
                .handle()
                .exec(|env, _, webview| forget_behind(env, webview));
            return;
        };
        let page = Url::parse(address).ok();
        if page.is_some_and(|page| links::asks_for_an_authenticator(&page, &open.local)) {
            look_for_an_authenticator(webview, &self.proxy);
        }
    }

    /// Whoever comes back from the authenticator app types its code: the page
    /// puts the cursor there, and Android its keyboard.
    fn came_back(&self, webview: &wry::WebView) {
        if self.handed.take() && !self.own_page.load(Ordering::SeqCst) {
            let _ = webview.evaluate_script(CODE_FIELD);
            webview.handle().exec(intent::raise_keyboard);
        }
    }

    async fn open(
        &mut self,
        webview: &wry::WebView,
        server: Url,
        credential: Option<String>,
        authorities: Option<Vec<u8>>,
        entered: bool,
    ) {
        // The bridge calls this from its own tasks.
        let proxy = Mutex::new(self.proxy.clone());
        let attempt = self.attempt;
        let refused = move || {
            let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = proxy.send_event(ShellEvent::Refused(attempt));
        };
        let kept = credential.clone();
        let texts = Texts::new(&self.i18n, self.lang);
        let started = Bridge::start(server.clone(), credential, authorities, texts, refused).await;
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
                webview
                    .handle()
                    .exec(|env, activity, _| keep_typed(env, activity));
                self.load_shell(webview, &local, entered);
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

impl State {
    /// Shows a page of the attempt that is current, or opens its shell. While
    /// the person looks at a report it waits for them to leave it.
    fn reached(&mut self, webview: &wry::WebView, event: ShellEvent) {
        if self.desk.borrow().is_open() {
            self.held = Some(event);
            return;
        }
        match event {
            ShellEvent::Show(_, screen) => {
                // Only the code to approve comes before the end of one.
                self.trying = matches!(screen, Screen::Approval { .. });
                self.show(webview, &screen);
            }
            ShellEvent::Open(_, server, credential, authorities) => {
                // A password or a code was sent, or another device asked.
                let entered = std::mem::take(&mut self.trying);
                self.asks_now = false;
                let runtime = self.runtime.clone();
                runtime.block_on(self.open(webview, server, credential, authorities, entered));
            }
            _ => {}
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
    let vault = AndroidVault::from_android_context().ok();
    let name = vault
        .as_ref()
        .and_then(|vault| crate::place::load_name(vault.directory()));
    let remembered = vault
        .and_then(|vault| crate::place::load(vault.directory()))
        .and_then(|server| crate::entry::parse(server.as_str()).ok());
    updates::clean();
    downloads::clean();
    let mut desk = reports::desk();
    // Without a server nothing could be sent, so nothing is offered.
    let offered = remembered.as_ref().and_then(|_| desk.offer());
    let mut state = State {
        i18n: I18n::load().expect("the embedded translations"),
        lang: crate::page::language(system_language().as_deref()),
        attempt: 0,
        address: String::new(),
        entry: None,
        name,
        session: session.clone(),
        bridge: None,
        own_page: own_page.clone(),
        asking: Cell::new(remembered.is_none()),
        idle: Cell::new(remembered.is_none()),
        proxy: proxy.clone(),
        runtime: runtime.handle().clone(),
        listing: None,
        reading: Reading::default(),
        newer: None,
        asks_now: false,
        under_way: None,
        wake: Wake::default(),
        pace: links::pace(),
        updating: updates::Updating::default(),
        downloading: downloads::Downloading::default(),
        desk: RefCell::new(desk),
        code: RefCell::new(None),
        trying: false,
        held: None,
        handed: Cell::new(false),
    };
    let offering = offered.is_some();
    // The first run asks for the address; later ones go to the server, once
    // the person said what to do with a report that waited.
    let first = match (offered, &remembered) {
        (Some(sheet), _) => Screen::Report(sheet),
        (None, Some(entry)) => Screen::Connecting {
            url: entry.server.to_string(),
        },
        (None, None) => Screen::Address {
            value: String::new(),
            problem: None,
        },
    };
    if !offering {
        state.desk.borrow_mut().visit(first.place());
    }
    let webview = WebViewBuilder::new()
        .with_html(state.page(&first))
        .with_initialization_script(links::DOES)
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
        // Android's Back returns from a page of the client's to the shell
        // without asking anybody: the page that starts says whose it is.
        // Otherwise the shell's links would leave for the browser, with the
        // shell's private origin.
        .with_on_page_load_handler({
            let proxy = proxy.clone();
            let session = session.clone();
            let own_page = own_page.clone();
            move |event, address| match event {
                PageLoadEvent::Started => {
                    let shell = current(&session)
                        .zip(Url::parse(&address).ok())
                        .is_some_and(|(open, page)| links::is_shell(&page, &open.local));
                    own_page.store(!shell, Ordering::SeqCst);
                }
                PageLoadEvent::Finished => {
                    let _ = proxy.send_event(ShellEvent::Shown(address));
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
                } else if let Some(message) = gate::read_message(request.body()) {
                    let _ = proxy.send_event(ShellEvent::Gate(message));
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
        if !offering {
            state.begin(entry, Given::Remembered, Way::Known);
        }
    }
    let shell_id = window.id();
    // Each with its window, which is there as long as it is kept.
    let mut services: HashMap<WindowId, (wry::WebView, Window, Arc<Shown>)> = HashMap::new();
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        let mut service = None;
        match event {
            Event::Opened { urls } => state.opened(&webview, &urls),
            Event::UserEvent(ShellEvent::Message(message)) => state.message(&webview, message),
            Event::UserEvent(ShellEvent::Gate(message)) => state.gate(&webview, message),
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
            Event::UserEvent(ShellEvent::Downloaded(download, result))
                if !download.is_cancelled() =>
            {
                state.downloaded(&webview, result);
            }
            Event::UserEvent(ShellEvent::SignedOut(attempt, result))
                if attempt == state.attempt =>
            {
                state.signed_out(&webview, result);
            }
            Event::UserEvent(ShellEvent::Link(address)) => {
                service = state.follow(&webview, &address);
            }
            Event::UserEvent(ShellEvent::SignIn(id, app, asked)) => {
                let first = services
                    .get(&id)
                    .is_some_and(|(.., shown)| shown.first_ask());
                state.sign_in_screen(id, app, asked, first);
            }
            Event::UserEvent(ShellEvent::Entrance(id, answer)) => {
                if let Some((screen, _, shown)) = services.get(&id) {
                    enter(screen, shown, answer, state.text("android.link.open"));
                }
            }
            Event::UserEvent(ShellEvent::ServiceBar(id, _)) => {
                if let Some((screen, _, _)) = services.get(&id) {
                    screen.handle().exec(|env, activity, _| {
                        let _ = env.call_method(activity, "finish", "()V", &[]);
                    });
                }
            }
            Event::UserEvent(ShellEvent::Listed(attempt, listing)) if attempt == state.attempt => {
                let address = state.reading.ended();
                match listing {
                    Ok(listing) => {
                        state.listing = Some((Instant::now(), listing));
                        service = address.and_then(|address| state.follow(&webview, &address));
                    }
                    Err(error) => state.unread(&webview, "android.link.list", &error),
                }
            }
            Event::UserEvent(ShellEvent::Computers(attempt, asked, view))
                if attempt == state.attempt =>
            {
                state.play(&webview, &asked, view);
            }
            Event::UserEvent(ShellEvent::Reported(result)) => state.reported(&webview, result),
            Event::UserEvent(ShellEvent::Newer(attempt, newer)) if attempt == state.attempt => {
                state.newer = Some(newer);
            }
            Event::UserEvent(
                event @ (ShellEvent::Show(attempt, _) | ShellEvent::Open(attempt, ..)),
            ) if attempt == state.attempt => state.reached(&webview, event),
            Event::UserEvent(ShellEvent::Shown(address)) => state.shown(&webview, &address),
            Event::UserEvent(ShellEvent::NoAuthenticator) => {
                state.handed.set(false);
                if !state.own_page.load(Ordering::SeqCst) {
                    let _ = webview.evaluate_script(NO_AUTHENTICATOR);
                }
            }
            // Six digits, as `links::code_in` read them.
            Event::UserEvent(ShellEvent::Pasted(code)) => {
                if !state.own_page.load(Ordering::SeqCst) {
                    let script = format!("window.paapeosPasted&&paapeosPasted('{code}')");
                    let _ = webview.evaluate_script(&script);
                }
            }
            Event::UserEvent(ShellEvent::Refused(attempt)) if attempt == state.attempt => {
                if let Some(open) = current(&state.session) {
                    let server = open.server.to_string();
                    check_revocation(attempt, server, open.credential, state.proxy.clone());
                }
            }
            Event::UserEvent(ShellEvent::Checked(attempt, standing))
                if attempt == state.attempt =>
            {
                state.checked(&webview, standing);
            }
            // Whoever comes back may have had this device approved meanwhile,
            // while Android had the wait paused with the rest.
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Resumed,
                ..
            } if window_id == shell_id => state.wake.now(),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Focused(true),
                ..
            } if window_id == shell_id => state.came_back(&webview),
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
            let bar = service_bar(&state.i18n, state.lang);
            let opened = WindowBuilder::new()
                .with_title(&app.name)
                .with_activity_name("ServiceActivity".to_owned())
                .build(target)
                .map_err(|error| error.to_string())
                .and_then(|window| {
                    let (id, proxy) = (window.id(), state.proxy.clone());
                    let bar_id = window.id();
                    let bar_proxy = proxy.clone();
                    let shown = Arc::new(Shown::new(&address));
                    let seen = shown.clone();
                    let screen = WebViewBuilder::new()
                        .with_url(address.as_str())
                        .with_initialization_script(bar.as_str())
                        .with_ipc_handler(move |request: wry::http::Request<String>| {
                            if let Some(action) = bar_action(request.body()) {
                                let event = ShellEvent::ServiceBar(bar_id, action);
                                let _ = bar_proxy.send_event(event);
                            }
                        })
                        .with_navigation_handler(move |to| {
                            if let Some(asked) = sign_in_asked(&app, &to, &session.server) {
                                let _ =
                                    proxy.send_event(ShellEvent::SignIn(id, app.clone(), asked));
                                return false;
                            }
                            let page = sign_in_elsewhere(&app, &to).filter(|_| seen.nothing());
                            if let Some(page) = page {
                                let _ = proxy.send_event(ShellEvent::Entrance(id, Err(page)));
                                return false;
                            }
                            let shows =
                                links::service_shows(&app, &to, &session.server, &session.local);
                            if shows {
                                seen.goes_to(&to);
                            }
                            shows
                        })
                        .build(&window)
                        .map_err(|error| error.to_string())?;
                    Ok((window, screen, shown))
                });
            match opened {
                Ok((window, screen, shown)) => {
                    services.insert(window.id(), (screen, window, shown));
                }
                Err(error) => say(&webview, state.failure("android.link.screen", &error)),
            }
        }
    });
}

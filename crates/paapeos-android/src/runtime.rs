//! Android entry point for the native Wry shell.

use crate::auth::Next;
use crate::entry::Entry;
use crate::page::{render, Problem, Screen};
use crate::vault::AndroidVault;
use paapeos_client::Url;
use paapeos_core::presentation::i18n::{I18n, Lang};
use paapeos_desktop::page::{read_message, Message};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::android::WindowBuilderExtAndroid;
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, WebViewBuilder};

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
    Script(String),
    /// A page of an attempt to sign in.
    Show(u64, Screen),
    /// An attempt signed in: open its shell.
    Open(u64, Url, Option<String>),
    /// The server refused a request of an attempt's shell.
    Refused(u64),
    /// Whether the server confirmed it no longer accepts the device.
    Checked(u64, bool),
    /// What one of the client's own pages asks.
    Message(Message),
    Service(Url),
}
type SessionSlot = std::sync::Arc<std::sync::Mutex<Option<(String, Option<String>)>>>;

fn queue_service_open(
    address: &str,
    session: &SessionSlot,
    proxy: &EventLoopProxy<ShellEvent>,
) -> bool {
    let Ok(url) = paapeos_client::Url::parse(address) else {
        return false;
    };
    let local_shell = url.scheme() == "http"
        && url
            .host_str()
            .is_some_and(|host| host.ends_with(".localhost"));
    let service_id = if local_shell {
        let Some(id) = url.path().strip_prefix("/service/") else {
            return false;
        };
        let id = id.split('/').next().unwrap_or_default();
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return false;
        }
        Some(id.to_owned())
    } else {
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return false;
        }
        None
    };
    let Some((server, token)) = session.lock().ok().and_then(|slot| slot.clone()) else {
        return false;
    };
    let proxy = proxy.clone();
    std::thread::spawn(move || {
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())
            .and_then(|runtime| {
                match service_id {
                    Some(id) => runtime.block_on(crate::auth::declared_service(
                        &server,
                        token.as_deref(),
                        &id,
                    )),
                    None => runtime.block_on(crate::auth::declared_service_url(
                        &server,
                        token.as_deref(),
                        &url,
                    )),
                }
                .map_err(|error| error.to_string())
            });
        match result {
            Ok(url) => {
                let _ = proxy.send_event(ShellEvent::Service(url));
            }
            Err(error) => {
                let error = serde_json::to_string(&error).unwrap_or_default();
                let _ = proxy.send_event(ShellEvent::Script(format!("showStatus({error})")));
            }
        }
    });
    true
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
        return crate::auth::redeem_invitation(server, ticket, &vault)
            .await
            .map(Some)
            .map_err(|error| Problem::finish(server, &error));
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

/// Runs `sign_in` on a thread of its own, as `attempt`.
fn connect(attempt: u64, entry: Entry, asked: bool, proxy: EventLoopProxy<ShellEvent>) {
    std::thread::spawn(move || {
        let value = entry.server.to_string();
        let show = |screen| {
            let _ = proxy.send_event(ShellEvent::Show(attempt, screen));
        };
        let result = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Problem::Server {
                url: value.clone(),
                reason: error.to_string(),
            })
            .and_then(|runtime| runtime.block_on(sign_in(&entry, asked, &show)));
        match result {
            Ok(credential) => {
                let _ = proxy.send_event(ShellEvent::Open(attempt, entry.server, credential));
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
    session: SessionSlot,
    bridge: Option<crate::bridge::Bridge>,
    own_page: Arc<AtomicBool>,
    proxy: EventLoopProxy<ShellEvent>,
}

impl State {
    fn page(&self, screen: &Screen) -> String {
        render(screen, &self.i18n, self.lang)
    }

    /// Withdraws the shell, its credential and any attempt under way.
    fn leave(&mut self) {
        self.attempt += 1;
        if let Ok(mut slot) = self.session.lock() {
            *slot = None;
        }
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
            Message::Retry | Message::Continue => {}
        }
    }

    async fn open(&mut self, webview: &wry::WebView, server: Url, credential: Option<String>) {
        if let Ok(mut slot) = self.session.lock() {
            *slot = Some((server.to_string(), credential.clone()));
        }
        // The bridge calls this from its own tasks.
        let proxy = Mutex::new(self.proxy.clone());
        let attempt = self.attempt;
        let revoked = move || {
            let proxy = proxy.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = proxy.send_event(ShellEvent::Refused(attempt));
        };
        match crate::bridge::Bridge::start(server.clone(), credential, None, revoked).await {
            Ok(next) => {
                // Not remembering it only means typing it again next time.
                if let Ok(vault) = AndroidVault::from_android_context() {
                    let _ = crate::place::save(vault.directory(), &server);
                }
                let url = next
                    .local()
                    .join("shell")
                    .unwrap_or_else(|_| next.local().clone())
                    .to_string();
                self.bridge = Some(next);
                self.own_page.store(false, Ordering::SeqCst);
                let _ = webview.load_url(&url);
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
    let remembered = AndroidVault::from_android_context()
        .ok()
        .and_then(|vault| crate::place::load(vault.directory()))
        .and_then(|server| crate::entry::parse(server.as_str()).ok());
    let mut state = State {
        i18n: I18n::load().expect("the embedded translations"),
        lang: crate::page::language(system_language().as_deref()),
        attempt: 0,
        address: String::new(),
        session: session.clone(),
        bridge: None,
        own_page: own_page.clone(),
        proxy: proxy.clone(),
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
            move |address| {
                let Ok(url) = paapeos_client::Url::parse(&address) else {
                    return false;
                };
                let local_shell = url.scheme() == "http"
                    && url
                        .host_str()
                        .is_some_and(|host| host.ends_with(".localhost"));
                let service_id = if local_shell {
                    let Some(id) = url.path().strip_prefix("/service/") else {
                        return true;
                    };
                    let id = id.split('/').next().unwrap_or_default();
                    if id.is_empty()
                        || id.len() > 128
                        || !id
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
                    {
                        return false;
                    }
                    Some(id.to_owned())
                } else {
                    if !matches!(url.scheme(), "http" | "https")
                        || url.host_str().is_none()
                        || !url.username().is_empty()
                        || url.password().is_some()
                    {
                        return false;
                    }
                    None
                };
                let Some((server, token)) = session.lock().ok().and_then(|slot| slot.clone())
                else {
                    return false;
                };
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|error| error.to_string())
                        .and_then(|runtime| {
                            match service_id {
                                Some(id) => runtime.block_on(crate::auth::declared_service(
                                    &server,
                                    token.as_deref(),
                                    &id,
                                )),
                                None => runtime.block_on(crate::auth::declared_service_url(
                                    &server,
                                    token.as_deref(),
                                    &url,
                                )),
                            }
                            .map_err(|error| error.to_string())
                        });
                    match result {
                        Ok(url) => {
                            let _ = proxy.send_event(ShellEvent::Service(url));
                        }
                        Err(error) => {
                            let error = serde_json::to_string(&error).unwrap_or_default();
                            let _ = proxy
                                .send_event(ShellEvent::Script(format!("showStatus({error})")));
                        }
                    }
                });
                false
            }
        })
        .with_new_window_req_handler({
            let proxy = proxy.clone();
            let session = session.clone();
            move |address, _features| {
                let _ = queue_service_open(&address, &session, &proxy);
                NewWindowResponse::Deny
            }
        })
        .with_ipc_handler({
            let proxy = proxy.clone();
            move |request| {
                // The server's pages never move the client elsewhere.
                if !own_page.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(message) = read_message(request.body()) {
                    let _ = proxy.send_event(ShellEvent::Message(message));
                }
            }
        })
        .build(&window)
        .expect("create Android webview");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("create Android shell runtime");
    if let Some(entry) = remembered {
        state.address = entry.server.to_string();
        connect(state.attempt, entry, false, proxy);
    }
    let shell_id = window.id();
    let mut services = std::collections::HashMap::new();
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::Opened { urls } => {
                if let Some(address) = urls
                    .iter()
                    .find(|url| crate::entry::parse(url.as_str()).is_ok())
                {
                    // Never inject an invitation into the server's shell. Load the
                    // native connection form and let the person confirm redemption.
                    state.leave();
                    state.show(
                        &webview,
                        &Screen::Address {
                            value: address.to_string(),
                            problem: None,
                        },
                    );
                }
            }
            Event::UserEvent(ShellEvent::Script(script)) => {
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(ShellEvent::Message(message)) => state.message(&webview, message),
            Event::UserEvent(ShellEvent::Show(attempt, screen)) if attempt == state.attempt => {
                state.show(&webview, &screen);
            }
            Event::UserEvent(ShellEvent::Open(attempt, server, credential))
                if attempt == state.attempt =>
            {
                runtime.block_on(state.open(&webview, server, credential));
            }
            Event::UserEvent(ShellEvent::Refused(attempt)) if attempt == state.attempt => {
                let current = state.session.lock().ok().and_then(|slot| slot.clone());
                if let Some((server, Some(credential))) = current {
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
            Event::UserEvent(ShellEvent::Service(url)) => {
                let result = WindowBuilder::new()
                    .with_title("paapeOS service")
                    .with_activity_name("ServiceActivity".to_owned())
                    .build(target)
                    .map_err(|error| error.to_string())
                    .and_then(|window| {
                        let origin = url.origin().ascii_serialization();
                        let webview = WebViewBuilder::new()
                            .with_url(url.as_str())
                            .with_navigation_handler(move |address| {
                                paapeos_client::Url::parse(&address)
                                    .is_ok_and(|url| url.origin().ascii_serialization() == origin)
                            })
                            .build(&window)
                            .map_err(|error| error.to_string())?;
                        Ok((window, webview))
                    });
                match result {
                    Ok((window, service)) => {
                        services.insert(window.id(), (service, window));
                    }
                    Err(error) => {
                        let error = serde_json::to_string(&error).unwrap_or_default();
                        let _ = webview.evaluate_script(&format!("showStatus({error})"));
                    }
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
    });
}

//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::android::WindowBuilderExtAndroid;
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, WebViewBuilder};

#[derive(Default)]
struct LaunchData {
    link: Option<String>,
}
static LAUNCH_DATA: std::sync::OnceLock<std::sync::Mutex<LaunchData>> = std::sync::OnceLock::new();

#[allow(unsafe_code)]
fn android_setup(
    package: &str,
    mut env: jni::JNIEnv<'_>,
    looper: &ndk::looper::ThreadLooper,
    activity: jni::objects::GlobalRef,
) {
    let intent = env
        .call_method(
            activity.as_obj(),
            "getIntent",
            "()Landroid/content/Intent;",
            &[],
        )
        .and_then(|value| value.l());
    if let Ok(intent) = intent {
        let data = env
            .call_method(&intent, "getData", "()Landroid/net/Uri;", &[])
            .and_then(|value| value.l())
            .ok();
        let link = data.filter(|value| !value.is_null()).and_then(|data| {
            env.call_method(data, "toString", "()Ljava/lang/String;", &[])
                .and_then(|value| value.l())
                .ok()
                .and_then(|value| {
                    let string = jni::objects::JString::from(value);
                    env.get_string(&string).ok().map(|text| text.into())
                })
        });
        let link = link.or_else(|| {
            let key = env.new_string("android.intent.extra.TEXT").ok()?;
            let value = env
                .call_method(
                    &intent,
                    "getStringExtra",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[jni::objects::JValue::Object(&key)],
                )
                .ok()?
                .l()
                .ok()?;
            if value.is_null() {
                return None;
            }
            let string = jni::objects::JString::from(value);
            env.get_string(&string).ok().map(|text| text.into())
        });
        if let Ok(mut state) = LAUNCH_DATA.get_or_init(Default::default).lock() {
            *state = LaunchData { link };
        }
    }
    // SAFETY: Wry requires this callback to initialize its per-Activity JNI state.
    unsafe { wry::android_setup(package, env, looper, activity) };
}

fn launch_link() -> Option<String> {
    LAUNCH_DATA.get()?.lock().ok()?.link.clone()
}

enum ShellEvent {
    Script(String),
    Open(paapeos_client::Url, Option<String>),
    Service(paapeos_client::Url),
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

/// Runs the shell on Android's native activity thread.
fn run_shell() {
    let event_loop = EventLoopBuilder::<ShellEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("paapeOS")
        .build(&event_loop)
        .expect("create Android window");
    let session: SessionSlot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let webview = WebViewBuilder::new()
        .with_html(CONNECT_HTML)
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
                let Ok(value) = serde_json::from_str::<serde_json::Value>(request.body()) else {
                    return;
                };
                let Some(address) = value
                    .get("server")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                else {
                    return;
                };
                let _ =
                    proxy.send_event(ShellEvent::Script("showStatus('Conectando…')".to_owned()));
                let proxy = proxy.clone();
                std::thread::spawn(move || {
                    let result = (|| -> Result<_, String> {
                        let entry = crate::entry::parse(&address).map_err(str::to_owned)?;
                        let vault = crate::vault::AndroidVault::from_android_context()
                            .map_err(|error| error.to_string())?;
                        let runtime = tokio::runtime::Builder::new_current_thread()
                            .enable_all()
                            .build()
                            .map_err(|error| error.to_string())?;
                        let credential = if let Some(ticket) = entry.ticket() {
                            Some(
                                runtime
                                    .block_on(crate::auth::redeem_invitation(
                                        entry.server.as_str(),
                                        ticket,
                                        &vault,
                                    ))
                                    .map_err(|error| error.to_string())?,
                            )
                        } else {
                            match runtime
                                .block_on(crate::auth::session(entry.server.as_str(), &vault))
                                .map_err(|error| error.to_string())?
                            {
                                crate::auth::Session::Open => None,
                                crate::auth::Session::SignedIn { credential, .. } => {
                                    Some(credential)
                                }
                                crate::auth::Session::ApprovalRequired => {
                                    let approval = runtime
                                        .block_on(crate::auth::request_approval(
                                            entry.server.as_str(),
                                        ))
                                        .map_err(|error| error.to_string())?;
                                    let code = serde_json::to_string(&approval.user_code)
                                        .unwrap_or_default();
                                    let uri =
                                        serde_json::to_string(&approval.verification_uri_complete)
                                            .unwrap_or_default();
                                    let _ = proxy.send_event(ShellEvent::Script(format!(
                                        "showApproval({code},{uri})"
                                    )));
                                    Some(
                                        runtime
                                            .block_on(crate::auth::finish_approval(
                                                entry.server.as_str(),
                                                &approval,
                                                &vault,
                                            ))
                                            .map_err(|error| error.to_string())?,
                                    )
                                }
                            }
                        };
                        Ok((entry.server, credential))
                    })();
                    match result {
                        Ok((server, credential)) => {
                            let _ = proxy.send_event(ShellEvent::Open(server, credential));
                        }
                        Err(error) => {
                            let error = serde_json::to_string(&error).unwrap_or_default();
                            let _ = proxy
                                .send_event(ShellEvent::Script(format!("showStatus({error})")));
                        }
                    }
                });
            }
        })
        .build(&window)
        .expect("create Android webview");
    if let Some(link) = launch_link() {
        let link = serde_json::to_string(&link).unwrap_or_default();
        let _ = webview.evaluate_script(&format!("server.value={link};connect.requestSubmit()"));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("create Android shell runtime");
    let mut _bridge: Option<crate::bridge::Bridge> = None;
    let shell_id = window.id();
    let mut services = std::collections::HashMap::new();
    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(ShellEvent::Script(script)) => {
                let _ = webview.evaluate_script(&script);
            }
            Event::UserEvent(ShellEvent::Open(server, credential)) => {
                if let Ok(mut slot) = session.lock() {
                    *slot = Some((server.to_string(), credential.clone()));
                }
                match runtime.block_on(crate::bridge::Bridge::start(
                    server,
                    credential,
                    None,
                    || {},
                )) {
                    Ok(next) => {
                        let url = next
                            .local()
                            .join("shell")
                            .unwrap_or_else(|_| next.local().clone())
                            .to_string();
                        _bridge = Some(next);
                        let _ = webview.load_url(&url);
                    }
                    Err(error) => {
                        let error = serde_json::to_string(&error).unwrap_or_default();
                        let _ = webview.evaluate_script(&format!("showStatus({error})"));
                    }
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
                    _bridge = None;
                    *control_flow = ControlFlow::Exit;
                } else {
                    services.remove(&window_id);
                }
            }
            _ => {}
        }
    });
}

const CONNECT_HTML: &str = r##"<!doctype html><html lang="pt-BR"><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>paapeOS</title><style>body{font:16px system-ui;background:#10151d;color:#f4f6fa;margin:12vh auto;max-width:32rem;padding:1.5rem}input,button{font:inherit;padding:.8rem;border-radius:.6rem;border:1px solid #526070}input{box-sizing:border-box;width:100%;margin:.6rem 0;background:#19222e;color:white}button{background:#77bdfb;color:#10151d;width:100%}p{color:#b8c4d3}.code{font-size:2rem;letter-spacing:.15em;color:#77bdfb}</style><h1>Conectar ao paapeOS</h1><p>Informe o endereço do servidor ou cole um convite compartilhado.</p><form id="connect"><input id="server" autocomplete="url" placeholder="https://paapeos.example.org" required><button>Continuar</button></form><p id="approval"></p><p id="status" role="status"></p><script>function showApproval(code,url){approval.innerHTML='Aprove este dispositivo em <a id="approve"></a><br>Código: <strong class="code" id="code"></strong>';document.getElementById('approve').href=url;document.getElementById('approve').textContent=url;document.getElementById('code').textContent=code}function showStatus(value){status.textContent=value}connect.onsubmit=e=>{e.preventDefault();window.ipc.postMessage(JSON.stringify({server:server.value}));status.textContent='Verificando o endereço…'}</script></html>"##;

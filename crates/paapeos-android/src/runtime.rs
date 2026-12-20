//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::WindowBuilder;
use wry::{NewWindowResponse, WebViewBuilder};

#[derive(Default)]
struct LaunchData {
    link: Option<String>,
    service_url: Option<String>,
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
        let extra = env.new_string("paapeos_service_url").ok();
        let service_url = extra.and_then(|key| {
            env.call_method(
                &intent,
                "getStringExtra",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[jni::objects::JValue::Object(&key)],
            )
            .ok()?
            .l()
            .ok()
            .filter(|value| !value.is_null())
            .and_then(|value| {
                let string = jni::objects::JString::from(value);
                env.get_string(&string).ok().map(|text| text.into())
            })
        });
        if let Ok(mut state) = LAUNCH_DATA.get_or_init(Default::default).lock() {
            *state = LaunchData { link, service_url };
        }
    }
    // SAFETY: Wry requires this callback to initialize its per-Activity JNI state.
    unsafe { wry::android_setup(package, env, looper, activity) };
}

fn launch_link() -> Option<String> {
    LAUNCH_DATA.get()?.lock().ok()?.link.clone()
}

fn service_activity_url() -> Option<paapeos_client::Url> {
    let text = LAUNCH_DATA.get()?.lock().ok()?.service_url.clone()?;
    let url = paapeos_client::Url::parse(&text).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    Some(url)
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

#[allow(unsafe_code)]
fn start_service_activity(url: &paapeos_client::Url) -> Result<(), String> {
    let context = ndk_context::android_context();
    // SAFETY: Tao keeps these Android handles alive for the activity.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) }
        .map_err(|_| "Android VM is unavailable")?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|_| "Android VM is unavailable")?;
    // SAFETY: ndk-context owns this live global Context reference.
    let activity = unsafe { jni::objects::JObject::from_raw(context.context().cast()) };
    let class_loader = env
        .call_method(
            &activity,
            "getClassLoader",
            "()Ljava/lang/ClassLoader;",
            &[],
        )
        .and_then(|value| value.l())
        .map_err(|_| "service activity is unavailable")?;
    let class_name = env
        .new_string("org.paapeos.android.ServiceActivity")
        .map_err(|_| "service activity is unavailable")?;
    let class = env
        .call_method(
            class_loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[jni::objects::JValue::Object(&class_name)],
        )
        .and_then(|value| value.l())
        .map_err(|_| "service activity is unavailable")?;
    let intent = env
        .new_object(
            "android/content/Intent",
            "(Landroid/content/Context;Ljava/lang/Class;)V",
            &[
                jni::objects::JValue::Object(&activity),
                jni::objects::JValue::Object(&class),
            ],
        )
        .map_err(|_| "cannot create service activity")?;
    let name = env
        .new_string("paapeos_service_url")
        .map_err(|_| "cannot prepare service activity")?;
    let address = env
        .new_string(url.as_str())
        .map_err(|_| "cannot prepare service activity")?;
    env.call_method(
        &intent,
        "putExtra",
        "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
        &[
            jni::objects::JValue::Object(&name),
            jni::objects::JValue::Object(&address),
        ],
    )
    .map_err(|_| "cannot prepare service activity")?;
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[jni::objects::JValue::Int(0x1000_0000)],
    )
    .map_err(|_| "cannot prepare service activity")?;
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[jni::objects::JValue::Object(&intent)],
    )
    .map_err(|_| "cannot open service")?;
    Ok(())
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
    if let Some(url) = service_activity_url() {
        run_service_activity(url);
    }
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
    event_loop.run(move |event, _, control_flow| {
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
                if let Err(error) = start_service_activity(&url) {
                    let error = serde_json::to_string(&error).unwrap_or_default();
                    let _ = webview.evaluate_script(&format!("showStatus({error})"));
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                _bridge = None;
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

fn run_service_activity(service_url: paapeos_client::Url) -> ! {
    let event_loop = tao::event_loop::EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("paapeOS service")
        .build(&event_loop)
        .expect("create service window");
    let origin = service_url.origin().ascii_serialization();
    let _webview = WebViewBuilder::new()
        .with_url(service_url.as_str())
        .with_navigation_handler(move |address| {
            paapeos_client::Url::parse(&address)
                .is_ok_and(|url| url.origin().ascii_serialization() == origin)
        })
        .build(&window)
        .expect("create isolated service webview");
    event_loop.run(|event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if matches!(
            event,
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            }
        ) {
            *control_flow = ControlFlow::Exit;
        }
    })
}

const CONNECT_HTML: &str = r##"<!doctype html><html lang="pt-BR"><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>paapeOS</title><style>body{font:16px system-ui;background:#10151d;color:#f4f6fa;margin:12vh auto;max-width:32rem;padding:1.5rem}input,button{font:inherit;padding:.8rem;border-radius:.6rem;border:1px solid #526070}input{box-sizing:border-box;width:100%;margin:.6rem 0;background:#19222e;color:white}button{background:#77bdfb;color:#10151d;width:100%}p{color:#b8c4d3}.code{font-size:2rem;letter-spacing:.15em;color:#77bdfb}</style><h1>Conectar ao paapeOS</h1><p>Informe o endereço do servidor ou cole um convite compartilhado.</p><form id="connect"><input id="server" autocomplete="url" placeholder="https://paapeos.example.org" required><button>Continuar</button></form><p id="approval"></p><p id="status" role="status"></p><script>function showApproval(code,url){approval.innerHTML='Aprove este dispositivo em <a id="approve"></a><br>Código: <strong class="code" id="code"></strong>';document.getElementById('approve').href=url;document.getElementById('approve').textContent=url;document.getElementById('code').textContent=code}function showStatus(value){status.textContent=value}connect.onsubmit=e=>{e.preventDefault();window.ipc.postMessage(JSON.stringify({server:server.value}));status.textContent='Verificando o endereço…'}</script></html>"##;

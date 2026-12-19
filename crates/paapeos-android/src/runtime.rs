//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

#[allow(unsafe_code)]
fn launch_link() -> Option<String> {
    let context = ndk_context::android_context();
    // SAFETY: the Tao activity initializes these handles before `run_shell`.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()).ok()? };
    let mut env = vm.attach_current_thread().ok()?;
    // SAFETY: ndk-context owns this live global Activity reference.
    let activity = unsafe { jni::objects::JObject::from_raw(context.context().cast()) };
    let intent = env
        .call_method(&activity, "getIntent", "()Landroid/content/Intent;", &[])
        .ok()?
        .l()
        .ok()?;
    let data = env
        .call_method(&intent, "getData", "()Landroid/net/Uri;", &[])
        .ok()?
        .l()
        .ok()?;
    if data.is_null() {
        return None;
    }
    let text = env
        .call_method(&data, "toString", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    env.get_string(&jni::objects::JString::from(text))
        .ok()
        .map(Into::into)
}

enum ShellEvent {
    Script(String),
    Open(paapeos_client::Url, Option<String>),
}

fn register_android_bindings() {
    tao::android_binding!(org_paapeos, android, Rust, wry::android_setup, run_shell);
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
    let webview = WebViewBuilder::new()
        .with_html(CONNECT_HTML)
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
                match runtime.block_on(crate::bridge::Bridge::start(
                    server,
                    credential,
                    None,
                    || {},
                )) {
                    Ok(next) => {
                        let url = next.local().to_string();
                        _bridge = Some(next);
                        let _ = webview.load_url(&url);
                    }
                    Err(error) => {
                        let error = serde_json::to_string(&error).unwrap_or_default();
                        let _ = webview.evaluate_script(&format!("showStatus({error})"));
                    }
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

const CONNECT_HTML: &str = r##"<!doctype html><html lang="pt-BR"><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>paapeOS</title><style>body{font:16px system-ui;background:#10151d;color:#f4f6fa;margin:12vh auto;max-width:32rem;padding:1.5rem}input,button{font:inherit;padding:.8rem;border-radius:.6rem;border:1px solid #526070}input{box-sizing:border-box;width:100%;margin:.6rem 0;background:#19222e;color:white}button{background:#77bdfb;color:#10151d;width:100%}p{color:#b8c4d3}.code{font-size:2rem;letter-spacing:.15em;color:#77bdfb}</style><h1>Conectar ao paapeOS</h1><p>Informe o endereço do servidor ou cole um convite compartilhado.</p><form id="connect"><input id="server" autocomplete="url" placeholder="https://paapeos.example.org" required><button>Continuar</button></form><p id="approval"></p><p id="status" role="status"></p><script>function showApproval(code,url){approval.innerHTML='Aprove este dispositivo em <a id="approve"></a><br>Código: <strong class="code" id="code"></strong>';document.getElementById('approve').href=url;document.getElementById('approve').textContent=url;document.getElementById('code').textContent=code}function showStatus(value){status.textContent=value}connect.onsubmit=e=>{e.preventDefault();window.ipc.postMessage(JSON.stringify({server:server.value}));status.textContent='Verificando o endereço…'}</script></html>"##;

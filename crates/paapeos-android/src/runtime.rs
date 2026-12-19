//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

fn register_android_bindings() {
    tao::android_binding!(org_paapeos, android, Rust, wry::android_setup, run_shell);
    wry::android_binding!(org_paapeos, android);
}

/// Registers the JNI callbacks before Android invokes the generated activity.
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
    use std::{cell::RefCell, rc::Rc};

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("paapeOS")
        .build(&event_loop)
        .expect("create Android window");
    let webview_slot = Rc::new(RefCell::new(None::<wry::WebView>));
    let callback_slot = webview_slot.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("create Android network runtime");
    let _webview = WebViewBuilder::new()
        .with_html(CONNECT_HTML)
        .with_ipc_handler(move |request| {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(request.body()) else {
                return;
            };
            let Some(address) = value.get("server").and_then(serde_json::Value::as_str) else {
                return;
            };
            let answer = (|| {
                let entry = crate::entry::parse(address).map_err(str::to_owned)?;
                let vault = crate::vault::AndroidVault::from_android_context()
                    .map_err(|error| error.to_string())?;
                if let Some(ticket) = entry.ticket() {
                    return runtime
                        .block_on(crate::auth::redeem_invitation(
                            entry.server.as_str(),
                            ticket,
                            &vault,
                        ))
                        .map(|_| "Convite aceito. Dispositivo conectado.".to_string())
                        .map_err(|error| error.to_string());
                }
                match runtime
                    .block_on(crate::auth::session(entry.server.as_str(), &vault))
                    .map_err(|error| error.to_string())?
                {
                    crate::auth::Session::Open => Ok("Servidor aberto. Conectado.".to_string()),
                    crate::auth::Session::SignedIn { name, .. } => {
                        Ok(format!("Conectado como {name}."))
                    }
                    crate::auth::Session::ApprovalRequired => {
                        let approval = runtime
                            .block_on(crate::auth::request_approval(entry.server.as_str()))
                            .map_err(|error| error.to_string())?;
                        let code = approval.user_code.clone();
                        if let Some(webview) = callback_slot.borrow().as_ref() {
                            let code = serde_json::to_string(&code).unwrap_or_default();
                            let uri = serde_json::to_string(&approval.verification_uri_complete)
                                .unwrap_or_default();
                            let _ = webview.evaluate_script(&format!("showApproval({code},{uri})"));
                        }
                        runtime
                            .block_on(crate::auth::finish_approval(
                                entry.server.as_str(),
                                &approval,
                                &vault,
                            ))
                            .map(|_| "AprovaÃ§Ã£o concluÃ­da. Dispositivo conectado.".to_string())
                            .map_err(|error| error.to_string())
                    }
                }
            })();
            let status = serde_json::to_string(&answer.unwrap_or_else(|error| error));
            if let (Ok(status), Some(webview)) = (status, callback_slot.borrow().as_ref()) {
                let _ = webview.evaluate_script(&format!("showStatus({status})"));
            }
        })
        .build(&window)
        .expect("create Android webview");
    *webview_slot.borrow_mut() = Some(_webview);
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
    });
}

const CONNECT_HTML: &str = r##"<!doctype html><html lang="pt-BR"><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>paapeOS</title><style>body{font:16px system-ui;background:#10151d;color:#f4f6fa;margin:12vh auto;max-width:32rem;padding:1.5rem}input,button{font:inherit;padding:.8rem;border-radius:.6rem;border:1px solid #526070}input{box-sizing:border-box;width:100%;margin:.6rem 0;background:#19222e;color:white}button{background:#77bdfb;color:#10151d;width:100%}p{color:#b8c4d3}</style><h1>Conectar ao paapeOS</h1><p>Informe o endereÃ§o do servidor ou cole um convite compartilhado.</p><form id="connect"><input id="server" autocomplete="url" placeholder="https://paapeos.example.org" required><button>Continuar</button></form><p id="approval"></p><p id="status" role="status"></p><script>function showApproval(code,url){approval.textContent="Aprove em "+url+" · código "+code}function showStatus(value){status.textContent=value}connect.onsubmit=e=>{e.preventDefault();window.ipc.postMessage(JSON.stringify({server:server.value}));status.textContent="Verificando o endereço…"}</script></html>"##;

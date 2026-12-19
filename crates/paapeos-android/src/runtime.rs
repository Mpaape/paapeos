//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

fn register_android_bindings() {
    tao::android_binding!(org, paapeos, WryActivity, wry::android_setup, run_shell);
    wry::android_binding!(org, paapeos);
}

/// Runs the shell on Android's native activity thread.
fn run_shell() {
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("paapeOS")
        .build(&event_loop)
        .expect("create Android window");
    let _webview = WebViewBuilder::new()
        .with_html(CONNECT_HTML)
        .with_ipc_handler(|request| {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(request.body()) else {
                return;
            };
            let Some(address) = value.get("server").and_then(serde_json::Value::as_str) else {
                return;
            };
            if let Ok(entry) = crate::entry::parse(address) {
                let _ = entry;
            }
        })
        .build(&window)
        .expect("create Android webview");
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

const CONNECT_HTML: &str = r##"<!doctype html><html lang="pt-BR"><meta name="viewport" content="width=device-width,initial-scale=1"><meta charset="utf-8"><title>paapeOS</title><style>body{font:16px system-ui;background:#10151d;color:#f4f6fa;margin:12vh auto;max-width:32rem;padding:1.5rem}input,button{font:inherit;padding:.8rem;border-radius:.6rem;border:1px solid #526070}input{box-sizing:border-box;width:100%;margin:.6rem 0;background:#19222e;color:white}button{background:#77bdfb;color:#10151d;width:100%}p{color:#b8c4d3}</style><h1>Conectar ao paapeOS</h1><p>Informe o endereço do servidor ou cole um convite compartilhado.</p><form id="connect"><input id="server" autocomplete="url" placeholder="https://paapeos.example.org" required><button>Continuar</button></form><p id="status" role="status"></p><script>connect.onsubmit=e=>{e.preventDefault();window.ipc.postMessage(JSON.stringify({server:server.value}));status.textContent='Verificando o endereço…'}</script></html>"##;

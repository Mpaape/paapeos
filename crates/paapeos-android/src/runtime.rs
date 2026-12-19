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
        .with_url("https://localhost/")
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

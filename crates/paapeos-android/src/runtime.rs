//! Android entry point for the native Wry shell.

use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

tao::android_binding!(org, paapeos, WryActivity, wry::android_setup, android_main);
wry::android_binding!(org, paapeos);

/// Runs the shell on Android's native activity thread.
fn android_main() {
    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title("paapeOS")
        .build(&event_loop)
        .expect("create Android window");
    let _webview = WebViewBuilder::new(&window)
        .with_url("https://localhost/")
        .build()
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

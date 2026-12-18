//! `WebView2`'s own word on who started a navigation or a new window
//! (`IsUserInitiated`), which `wry` does not pass on: a service's window
//! hands the browser only what a person asked for (ADR 42).

use paapeos_desktop::links::{Ask, Gesture};
use webview2_com::{take_pwstr, NavigationStartingEventHandler, NewWindowRequestedEventHandler};
use windows::core::{BOOL, PWSTR};
use wry::{WebView, WebViewExtWindows};

fn gesture(user: BOOL) -> Gesture {
    if user.as_bool() {
        Gesture::Person
    } else {
        Gesture::Page
    }
}

/// Asks `decide` about every top-level navigation of `webview` and every
/// new window it asks for, with who started it. A navigation goes ahead
/// only when `decide` says so; a new window never opens in the engine
/// (`decide` opens it elsewhere when it must).
///
/// # Errors
///
/// The engine's error when a handler cannot be added: the window must not
/// open then, since nothing would guard it.
pub fn watch(
    webview: &WebView,
    decide: impl Fn(String, Ask) -> bool + 'static,
) -> windows::core::Result<()> {
    let decide = std::rc::Rc::new(decide);
    let navigation = decide.clone();
    let core = webview.webview();
    let mut token = 0i64;
    // SAFETY: the handlers are COM objects made by `webview2-com`; the
    // engine calls them on this thread, the window's.
    unsafe {
        core.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let mut user = BOOL::default();
                args.IsUserInitiated(&mut user)?;
                let go = navigation(take_pwstr(uri), Ask::Navigation(gesture(user)));
                args.SetCancel(!go)?;
                Ok(())
            })),
            &mut token,
        )?;
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    return Ok(());
                };
                args.SetHandled(true)?;
                let mut uri = PWSTR::null();
                args.Uri(&mut uri)?;
                let mut user = BOOL::default();
                args.IsUserInitiated(&mut user)?;
                decide(take_pwstr(uri), Ask::NewWindow(gesture(user)));
                Ok(())
            })),
            &mut token,
        )?;
    }
    Ok(())
}

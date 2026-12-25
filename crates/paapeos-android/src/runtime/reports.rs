//! The shell's part in failures and their reports (ADR 60): asking the
//! server again by itself, sending a report the person saw, and what waits
//! from an earlier start. What is shown and kept is
//! [`paapeos_desktop::failure`]'s.

use super::updates::Source;
use super::{connect, ShellEvent, State};
use crate::auth::Given;
use crate::page::{Problem, Screen};
use crate::vault::AndroidVault;
use paapeos_client::reports::App;
use paapeos_client::ClientError;
use paapeos_core::failure::Client;
use paapeos_desktop::failure::Desk;

/// This application's desk, whose reports wait in its private directory. From
/// now on a panic leaves a note there: Android ends the process, so nothing
/// after it can.
pub(super) fn desk() -> Desk {
    let system = version().map_or_else(|| "Android".into(), |version| format!("Android {version}"));
    let directory = AndroidVault::from_android_context()
        .ok()
        .map(|vault| vault.directory().join("reports"));
    let app = App::new(Client::Phone, env!("CARGO_PKG_VERSION"), &system);
    Desk::open(app, directory)
}

/// The version of Android, such as `15`.
#[allow(unsafe_code)]
fn version() -> Option<String> {
    let context = ndk_context::android_context();
    // SAFETY: Tao initializes ndk-context before invoking the native shell.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let version = env.with_local_frame(8, |env| {
        let version = env
            .get_static_field("android/os/Build$VERSION", "RELEASE", "Ljava/lang/String;")?
            .l()?;
        let version: String = env
            .get_string(&jni::objects::JString::from(version))?
            .into();
        Ok::<_, jni::errors::Error>(version)
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    version.ok()
}

impl State {
    /// Asks the server again without a word, unless it is being asked. The
    /// page of the failure stays until there is something else to show.
    pub(super) fn keep_trying(&mut self) {
        if self.trying || self.desk.borrow().is_open() {
            return;
        }
        if let Some(entry) = self.entry.clone() {
            self.trying = true;
            let given = Given::again(&entry);
            let attempt = self.attempt(entry, given, None);
            connect(self.attempt, attempt, self.proxy.clone());
        }
    }

    /// Sends the report the person looked at, on a thread of its own.
    pub(super) fn send_report(&mut self, webview: &wry::WebView, note: &str) {
        let sending = self.desk.borrow_mut().send(note);
        let Some((report, sheet)) = sending else {
            return;
        };
        self.show(webview, &Screen::Report(sheet));
        let (server, proxy) = (self.address.clone(), self.proxy.clone());
        let runtime = self.runtime.clone();
        std::thread::spawn(move || {
            let result = AndroidVault::from_android_context()
                .map_err(|error| ClientError::Config(error.to_string()))
                .and_then(|vault| Source::of(&vault, server).client())
                .and_then(|client| runtime.block_on(client.report(&report)).map(|_| ()));
            let _ = proxy.send_event(ShellEvent::Reported(result));
        });
    }

    pub(super) fn reported(&self, webview: &wry::WebView, result: Result<(), ClientError>) {
        let sheet = self.desk.borrow_mut().answered(result);
        if let Some(sheet) = sheet {
            self.show(webview, &Screen::Report(sheet));
        }
    }

    /// Leaves the report for what comes after it: what the server came to
    /// meanwhile, the failure it was about, or the start it was offered in.
    pub(super) fn close_report(&mut self, webview: &wry::WebView, discard: bool) {
        let failure = self.desk.borrow_mut().close(discard);
        if let Some(reached) = self.held.take() {
            return self.reached(webview, reached);
        }
        if let Some(failure) = failure {
            let problem = Some(Problem::Failed(failure));
            return self.ask(webview, self.address.clone(), problem);
        }
        let next = self.desk.borrow_mut().offer();
        match (next, self.entry.clone()) {
            (Some(sheet), _) => self.show(webview, &Screen::Report(sheet)),
            (None, Some(entry)) => self.connect(webview, entry, Given::Remembered),
            (None, None) => self.ask(webview, self.address.clone(), None),
        }
    }
}

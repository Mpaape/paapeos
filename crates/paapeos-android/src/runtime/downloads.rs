//! The shell's part in a file a person downloads. Android's web view drops
//! what a page downloads and gives the program no word of it (`wry` offers a
//! download handler on the desktop systems only), so the client fetches the
//! file itself, with its own credential, and hands it to another application:
//! the file, never its address.

use super::updates::Source;
use super::{current, ShellEvent, State};
use crate::installer::{self, Hand};
use crate::page::Screen;
use paapeos_desktop::download::{self, Cancel, Failure, Saved};
use paapeos_desktop::page::{progress, Download};

/// What the client's page about a download is about.
#[derive(Default)]
pub(super) struct Downloading {
    /// The file, by its path on the server.
    file: String,
    /// Where it is, once it is here.
    saved: Option<Saved>,
    /// Stops the download under way. What a stopped one still says is
    /// ignored by it.
    cancel: Cancel,
}

impl Drop for Downloading {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Removes the files of earlier runs.
pub(super) fn clean() {
    if let Some((directory, _)) = installer::downloads() {
        let _ = std::fs::remove_dir_all(directory);
    }
}

impl State {
    /// Downloads `file`, one of the server's downloads, on a thread of its
    /// own. One that is under way is stopped.
    pub(super) fn download_file(&mut self, webview: &wry::WebView, file: String) {
        let Some(source) = current(&self.session).map(Source::from) else {
            return;
        };
        self.downloading = Downloading::default();
        self.downloading.file.clone_from(&file);
        let cancel = self.downloading.cancel.clone();
        self.show(
            webview,
            &Screen::Download {
                name: download::name_in(&file),
                state: Download::Running,
            },
        );
        let (proxy, runtime) = (self.proxy.clone(), self.runtime.clone());
        std::thread::spawn(move || {
            let result = (|| {
                let client = source.client()?;
                let (directory, space) = installer::downloads()
                    .ok_or_else(|| Failure::File("Android gave no directory".into()))?;
                let tell = |done, total| {
                    let script = progress(done, total);
                    let _ = proxy.send_event(ShellEvent::Script(cancel.clone(), script));
                };
                runtime.block_on(download::fetch(
                    &client, &file, &directory, space, &cancel, tell,
                ))
            })();
            let _ = proxy.send_event(ShellEvent::Downloaded(cancel, result));
        });
    }

    /// Goes on with a download that ended.
    pub(super) fn downloaded(&mut self, webview: &wry::WebView, result: Result<Saved, Failure>) {
        match result {
            Ok(saved) => {
                self.downloading.saved = Some(saved);
                self.hand(webview, Hand::Open);
            }
            Err(failure) => self.show(
                webview,
                &Screen::Download {
                    name: download::name_in(&self.downloading.file),
                    state: Download::Failed {
                        message: failure.text(&self.i18n, self.lang),
                    },
                },
            ),
        }
    }

    /// Hands the downloaded file to another application. The page stays
    /// behind it, for a person who comes back to keep the file elsewhere.
    pub(super) fn hand(&self, webview: &wry::WebView, how: Hand) {
        if let Some(saved) = &self.downloading.saved {
            let unopened = !installer::hand(&saved.path, how);
            self.show(
                webview,
                &Screen::Download {
                    name: saved.name.clone(),
                    state: Download::Here { unopened },
                },
            );
        }
    }

    /// Downloads again what did not arrive.
    pub(super) fn download_again(&mut self, webview: &wry::WebView) {
        let file = self.downloading.file.clone();
        if !file.is_empty() {
            self.download_file(webview, file);
        }
    }
}

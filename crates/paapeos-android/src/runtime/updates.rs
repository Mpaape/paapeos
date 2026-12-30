//! The shell's part in an update of the client: when it looks, what its
//! pages ask, and the download.

use super::{current, Session, ShellEvent, State};
use crate::authorities;
use crate::installer;
use crate::page::{Screen, UpdatePage};
use crate::update::{self, Answer, Cancel, Failure, Found, Kept, Message};
use crate::vault::AndroidVault;
use paapeos_client::{Client, ClientError, Url};
use paapeos_desktop::page::progress;
use paapeos_desktop::vault::Vault;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// The server that was asked, and this device's credential for it.
#[derive(Clone)]
pub(super) struct Source {
    server: String,
    credential: Option<String>,
}

impl From<Session> for Source {
    fn from(open: Session) -> Source {
        Source {
            server: open.server.to_string(),
            credential: open.credential,
        }
    }
}

impl Source {
    /// The server the client remembers, when no shell is open.
    fn remembered(vault: &AndroidVault) -> Option<Source> {
        let server = crate::place::load(vault.directory())?.to_string();
        Some(Source::of(vault, server))
    }

    /// `server`, with the credential this device keeps for it.
    pub(super) fn of(vault: &AndroidVault, server: String) -> Source {
        let credential = vault.load(&server).ok().flatten();
        Source { server, credential }
    }

    pub(super) fn client(&self) -> Result<Client, ClientError> {
        let mut config = authorities::config(&self.server)?;
        if let Some(credential) = &self.credential {
            config = config.with_token(credential.clone());
        }
        Client::new(config)
    }
}

/// What the client's pages about an update are about.
#[derive(Default)]
pub(super) struct Updating {
    found: Option<(Source, Found)>,
    /// The package, checked, once it is here.
    ready: Option<PathBuf>,
    /// Stops the download under way. What a stopped one still says is
    /// ignored by it.
    download: Cancel,
}

impl Drop for Updating {
    fn drop(&mut self) {
        self.download.cancel();
    }
}

/// The server the client remembers.
pub(super) fn remembered() -> Option<Url> {
    let vault = AndroidVault::from_android_context().ok()?;
    crate::place::load(vault.directory())
}

/// Removes the packages of earlier runs.
pub(super) fn clean() {
    if let Some(directory) = installer::directory() {
        let _ = std::fs::remove_dir_all(directory);
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Checks the downloaded package at `path` against the application installed.
fn check(path: &std::path::Path, found: &Found) -> Result<(), Failure> {
    let own = installer::own().ok_or(Failure::Unreadable)?;
    let package = installer::inspect(path).ok_or(Failure::Unreadable)?;
    update::admit(&own, &package, &found.offer).map_err(Failure::Refused)
}

impl State {
    /// Looks for a newer version, on a thread of its own: at the server of
    /// the open shell, or at the one the client remembers. Without
    /// `by_hand`, only when it is time.
    pub(super) fn look(&self, by_hand: bool) {
        let open = current(&self.session).map(Source::from);
        let (proxy, attempt, runtime) = (self.proxy.clone(), self.attempt, self.runtime.clone());
        std::thread::spawn(move || {
            let Ok(vault) = AndroidVault::from_android_context() else {
                return;
            };
            let mut kept = Kept::load(vault.directory());
            let now = now();
            if !by_hand && !update::due(now, &kept) {
                return;
            }
            // Written first: a look that never ends was one too.
            kept.looked_at = now;
            let _ = kept.save(vault.directory());
            let Some(source) = open.or_else(|| Source::remembered(&vault)) else {
                return;
            };
            let answer = match source.client() {
                Ok(client) => runtime.block_on(update::ask(
                    &client,
                    &update::own_version(),
                    update::platform(),
                    &kept,
                    by_hand,
                )),
                Err(error) if by_hand => Answer::Failed(Failure::Look(error.to_string())),
                Err(_) => Answer::Quiet,
            };
            let _ = proxy.send_event(ShellEvent::Looked(attempt, source, answer));
        });
    }

    /// Shows what a look ended in.
    pub(super) fn looked(&mut self, webview: &wry::WebView, source: Source, answer: Answer) {
        let page = match answer {
            Answer::Quiet => return,
            Answer::Nothing => UpdatePage::Nothing {
                current: update::own_version(),
            },
            Answer::Failed(reason) => UpdatePage::Refused { reason, page: None },
            Answer::Offer(found) => {
                self.updating = Updating::default();
                self.updating.found = Some((source, *found));
                return self.offer(webview);
            }
        };
        self.show(webview, &Screen::Update(page));
    }

    fn offer(&self, webview: &wry::WebView) {
        if let Some((_, found)) = &self.updating.found {
            let page = UpdatePage::Offer {
                version: found.offer.version.clone(),
                current: update::own_version(),
                size: found.file.size,
            };
            self.show(webview, &Screen::Update(page));
        }
    }

    /// Does what a page about updates asks.
    pub(super) fn update(&mut self, webview: &wry::WebView, message: Message) {
        match message {
            Message::Start => self.download(webview),
            Message::Retry if self.updating.found.is_some() => self.download(webview),
            Message::Retry | Message::Look => {
                // Not the address that was typed last, which may be another.
                if let Some(server) = remembered() {
                    let url = server.to_string();
                    self.show(webview, &Screen::Connecting { url });
                    self.look(true);
                }
            }
            Message::Cancel => {
                self.updating.download.cancel();
                self.offer(webview);
            }
            Message::Silence => {
                if let (Some((_, found)), Ok(vault)) =
                    (&self.updating.found, AndroidVault::from_android_context())
                {
                    let mut kept = Kept::load(vault.directory());
                    kept.silence(&found.offer.version);
                    let _ = kept.save(vault.directory());
                }
                self.back(webview);
            }
            Message::Later => self.back(webview),
        }
    }

    /// Leaves the client's own pages: to the shell, when one is open.
    pub(super) fn back(&mut self, webview: &wry::WebView) {
        self.updating = Updating::default();
        match current(&self.session) {
            Some(open) => self.load_shell(webview, &open.local, false),
            None => self.show(
                webview,
                &Screen::Address {
                    value: self.address.clone(),
                    problem: None,
                },
            ),
        }
    }

    /// Downloads and checks the version offered, on a thread of its own. A
    /// package that is already here goes to the installer again.
    fn download(&mut self, webview: &wry::WebView) {
        let Some((source, found)) = self.updating.found.clone() else {
            return;
        };
        if let Some(path) = self.updating.ready.take().filter(|path| path.is_file()) {
            return self.install(webview, path);
        }
        self.updating.download.cancel();
        let cancel = Cancel::default();
        self.updating.download = cancel.clone();
        self.show(
            webview,
            &Screen::Update(UpdatePage::Downloading {
                version: found.offer.version.clone(),
            }),
        );
        let (proxy, runtime) = (self.proxy.clone(), self.runtime.clone());
        std::thread::spawn(move || {
            let result = (|| {
                let client = source
                    .client()
                    .map_err(|error| Failure::Download(error.to_string()))?;
                let directory = installer::directory()
                    .ok_or_else(|| Failure::File("Android gave no cache directory".into()))?;
                let progress = {
                    let (proxy, cancel) = (proxy.clone(), cancel.clone());
                    move |done, total| {
                        let script = progress(done, Some(total));
                        let _ = proxy.send_event(ShellEvent::Script(cancel.clone(), script));
                    }
                };
                let path = runtime.block_on(update::fetch(
                    &client, &found, &directory, &cancel, progress,
                ))?;
                if let Err(failure) = check(&path, &found) {
                    let _ = std::fs::remove_file(&path);
                    return Err(failure);
                }
                Ok(path)
            })();
            let _ = proxy.send_event(ShellEvent::Fetched(cancel, result));
        });
    }

    /// Goes on with a download that ended.
    pub(super) fn fetched(&mut self, webview: &wry::WebView, result: Result<PathBuf, Failure>) {
        match result {
            Ok(path) => self.install(webview, path),
            Err(reason) => self.stopped(webview, reason),
        }
    }

    /// Opens Android's installer. The offer stays behind it, for a person
    /// who comes back without installing.
    fn install(&mut self, webview: &wry::WebView, path: PathBuf) {
        match installer::open(&path) {
            Ok(()) => {
                self.updating.ready = Some(path);
                self.offer(webview);
            }
            Err(reason) => self.stopped(webview, reason),
        }
    }

    fn stopped(&self, webview: &wry::WebView, reason: Failure) {
        let page = self
            .updating
            .found
            .as_ref()
            .and_then(|(_, found)| found.page());
        self.show(
            webview,
            &Screen::Update(UpdatePage::Refused { reason, page }),
        );
    }
}

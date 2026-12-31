//! A share of an SMB server as a source of files (ADR 36),
//! through `smb2`, a client in pure Rust: no `mount`, no `smbclient`, no C
//! library. What changes it, once the operator says who may, is in
//! `write.rs`.
//!
//! What it insists on, whatever the server would allow:
//!
//! - **SMB 3.0 or newer.** The library never offers SMB 1; a server that
//!   negotiates SMB 2.x is refused after the negotiation.
//! - **Signing.** The library signs every authenticated session and refuses
//!   an answer whose signature is missing or wrong.
//! - **Encryption whenever the server offers it.** When the negotiation
//!   named a cipher and the server did not ask to encrypt, the connection
//!   is made again with encryption required; `options.encryption =
//!   "required"` refuses a server that offers none.
//! - **No guest, no anonymous session.** `options.user` is required and may
//!   not be `guest`, and the library fails the login when a server answers
//!   an account with a guest session.
//! - **No DFS referrals**, so a server cannot send the credential
//!   elsewhere, and **no links**: an entry the server marks as a link
//!   (a reparse point) is left out and reads as "no such entry".
//!
//! The password is read from `token_file` on every connection and is never
//! in an error. Errors name the adapter and what went wrong, never a path.

use crate::http::secret;
use async_trait::async_trait;
use paapeos_core::files::{
    check_name, Chunk, Entry, FileLibrary, Listing, RelPath, View, CHUNK_MAX, LIST_MAX,
};
use paapeos_core::model::time::rfc3339;
use paapeos_core::ports::{ProviderError, ProviderResult};
use smb2::types::Dialect;
use smb2::{ClientConfig, DirectoryEntry, ErrorKind, FileInfo, SmbClient, Tree};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::Mutex;

/// What errors name.
const ADAPTER: &str = "smb";

/// Whether a session must be encrypted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encryption {
    /// Whenever the server offers a cipher (the default).
    WhenOffered,
    /// Always: a server that offers none is refused.
    Required,
}

/// Where a share is and how to sign in to it.
#[derive(Debug, Clone)]
pub struct SmbSettings {
    /// `host:port` of the server.
    pub addr: String,
    /// The share's name.
    pub share: String,
    /// The folder of the share that is the source's root.
    pub base: RelPath,
    /// The account's name; never empty, never `guest`.
    pub user: String,
    /// The account's domain; empty for a local account.
    pub domain: String,
    /// Where the password is.
    pub password_file: PathBuf,
    /// Whether the session must be encrypted.
    pub encryption: Encryption,
    /// How long connecting and each request may take.
    pub timeout: Duration,
}

impl SmbSettings {
    /// Settings from an address `smb://host[:port]/share[/folder...]`.
    ///
    /// # Errors
    ///
    /// A sentence that says what is wrong with the address or the user.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_providers::smb::{Encryption, SmbSettings};
    /// use std::time::Duration;
    ///
    /// let settings = SmbSettings::from_url(
    ///     "smb://192.0.2.10/family/Documents",
    ///     "ana",
    ///     "",
    ///     "/run/secrets/smb".into(),
    ///     Encryption::WhenOffered,
    ///     Duration::from_secs(10),
    /// )?;
    /// assert_eq!(settings.addr, "192.0.2.10:445");
    /// assert_eq!(settings.share, "family");
    /// assert_eq!(settings.base.as_str(), "Documents");
    /// assert!(SmbSettings::from_url("smb://192.0.2.10/x", "guest", "", "/k".into(), Encryption::Required, Duration::from_secs(1)).is_err());
    /// # Ok::<(), String>(())
    /// ```
    pub fn from_url(
        address: &str,
        user: &str,
        domain: &str,
        password_file: PathBuf,
        encryption: Encryption,
        timeout: Duration,
    ) -> Result<SmbSettings, String> {
        // Checked before parsing, which would resolve them.
        if address
            .split(['/', '?', '#'])
            .skip(3)
            .any(|part| part == "." || part == ".." || part.eq_ignore_ascii_case("%2e%2e"))
        {
            return Err("url's folder must not hold . or ..".into());
        }
        let parsed = url::Url::parse(address).map_err(|_| "url is not an address".to_string())?;
        if parsed.scheme() != "smb" {
            return Err("url must start with smb://".into());
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(
                "url must not carry a user or a password: use options.user and token_file".into(),
            );
        }
        let host = parsed
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or_else(|| "url has no server".to_string())?;
        let port = parsed.port().unwrap_or(445);
        let mut parts = Vec::new();
        for part in parsed.path().split('/').filter(|part| !part.is_empty()) {
            parts.push(percent_decoded(part).ok_or_else(|| "url is not an address".to_string())?);
        }
        let Some((share, rest)) = parts.split_first() else {
            return Err("url has no share: smb://server/share".into());
        };
        let base = RelPath::parse(&rest.join("/"))
            .map_err(|why| format!("url's folder is not valid: {why}"))?;
        let user = user.trim();
        if user.is_empty() || user.eq_ignore_ascii_case("guest") {
            return Err("options.user is required, and guest access is refused".into());
        }
        Ok(SmbSettings {
            // An IPv6 host is already in brackets.
            addr: format!("{host}:{port}"),
            share: share.clone(),
            base,
            user: user.to_string(),
            domain: domain.trim().to_string(),
            password_file,
            encryption,
            timeout,
        })
    }
}

/// `text` with its `%XX` escapes decoded, when it is UTF-8 then.
fn percent_decoded(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What a session negotiated: for checks, never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protection {
    /// The dialect, such as `3.1.1`.
    pub dialect: String,
    /// Whether every message is signed.
    pub signed: bool,
    /// Whether every message is encrypted.
    pub encrypted: bool,
}

/// A signed-in session on the share.
struct Session {
    client: SmbClient,
    tree: Tree,
}

/// What is asked of a session.
type Work<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, smb2::Error>> + Send + 'a>>;

/// A [`FileLibrary`] on a share of an SMB server.
pub struct Smb {
    settings: SmbSettings,
    session: Mutex<Option<Session>>,
}

impl std::fmt::Debug for Smb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Smb")
            .field("addr", &self.settings.addr)
            .field("share", &self.settings.share)
            .finish_non_exhaustive()
    }
}

/// An error of the library, without a path or a credential.
fn smb_error(error: &smb2::Error) -> ProviderError {
    match error.kind() {
        ErrorKind::NotFound
        | ErrorKind::AccessDenied
        | ErrorKind::IsADirectory
        | ErrorKind::NotADirectory => ProviderError::NotFound(format!("{ADAPTER}: no such entry")),
        ErrorKind::AuthRequired | ErrorKind::SigningRequired => ProviderError::Unauthorized(
            format!("{ADAPTER}: the server refused the account, or offered a guest session"),
        ),
        ErrorKind::TimedOut => {
            ProviderError::Timeout(format!("{ADAPTER}: the server did not answer in time"))
        }
        _ => match error {
            smb2::Error::GuestSessionRefused { .. } => ProviderError::Unauthorized(format!(
                "{ADAPTER}: the server answered with a guest session, which is refused"
            )),
            smb2::Error::EncryptionRequired => ProviderError::Invalid(format!(
                "{ADAPTER}: the server cannot encrypt, and encryption is required"
            )),
            smb2::Error::SignatureInvalid { .. } => ProviderError::Unreachable(format!(
                "{ADAPTER}: an answer was not signed as it must be"
            )),
            _ => ProviderError::Unreachable(format!("{ADAPTER}: the server could not be read")),
        },
    }
}

/// Whether `error` means the session is gone and a new one may succeed.
fn lost(error: &smb2::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::ConnectionLost | ErrorKind::SessionExpired | ErrorKind::TimedOut
    )
}

/// A time of the protocol as RFC 3339.
fn time(at: smb2::pack::FileTime) -> Option<String> {
    let at = at.to_system_time()?;
    let seconds = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    Some(rfc3339(seconds))
}

impl Smb {
    /// A source on the share `settings` names. Nothing is dialled until
    /// it is first read.
    #[must_use]
    pub fn new(settings: SmbSettings) -> Smb {
        Smb {
            settings,
            session: Mutex::new(None),
        }
    }

    fn config(&self, password: String, require_encryption: bool) -> ClientConfig {
        ClientConfig {
            addr: self.settings.addr.clone(),
            timeout: self.settings.timeout,
            username: self.settings.user.clone(),
            password,
            domain: self.settings.domain.clone(),
            auto_reconnect: false,
            compression: false,
            dfs_enabled: false,
            response_timeout: Some(self.settings.timeout),
            require_encryption,
            ..ClientConfig::default()
        }
    }

    /// Which dialect the server takes, asked on a connection of its own that
    /// signs in as nobody: an SMB 2 server is refused before the account's
    /// password is ever sent to it.
    async fn dialect(&self) -> ProviderResult<Dialect> {
        let mut probe = smb2::client::connection::Connection::connect(
            &self.settings.addr,
            self.settings.timeout,
        )
        .await
        .map_err(|e| smb_error(&e))?;
        tokio::time::timeout(self.settings.timeout, probe.negotiate())
            .await
            .map_err(|_| {
                ProviderError::Timeout(format!("{ADAPTER}: the server did not answer in time"))
            })?
            .map_err(|e| smb_error(&e))?;
        probe.params().map(|params| params.dialect).ok_or_else(|| {
            ProviderError::Unreachable(format!("{ADAPTER}: the server did not negotiate"))
        })
    }

    /// Signs in, with what ADR 36 insists on.
    async fn connect(&self) -> ProviderResult<Session> {
        if self.dialect().await? < Dialect::Smb3_0 {
            return Err(ProviderError::Invalid(format!(
                "{ADAPTER}: the server speaks only SMB 2, and SMB 3 is required"
            )));
        }
        let password = secret(&self.settings.password_file, "smb password").await?;
        let required = self.settings.encryption == Encryption::Required;
        let mut client = SmbClient::connect(self.config(password.clone(), required))
            .await
            .map_err(|e| smb_error(&e))?;
        let params = client.params().ok_or_else(|| {
            ProviderError::Unreachable(format!("{ADAPTER}: the server did not negotiate"))
        })?;
        // The negotiation of the signed-in connection is checked again: a
        // server that answered SMB 3 to the probe cannot fall back now.
        if params.dialect < Dialect::Smb3_0 {
            return Err(ProviderError::Invalid(format!(
                "{ADAPTER}: the server speaks only SMB 2, and SMB 3 is required"
            )));
        }
        if params.cipher.is_some() && !client.connection_mut().should_encrypt() {
            // The server offers encryption without asking for it: sign in
            // again, requiring it.
            drop(client);
            client = SmbClient::connect(self.config(password, true))
                .await
                .map_err(|e| smb_error(&e))?;
        }
        let tree = client
            .connect_share(&self.settings.share)
            .await
            .map_err(|e| smb_error(&e))?;
        Ok(Session { client, tree })
    }

    /// What the session negotiated, signing in when there is none.
    ///
    /// # Errors
    ///
    /// As [`FileLibrary::item`] when the server cannot be signed in to.
    pub async fn protection(&self) -> ProviderResult<Protection> {
        self.with_session(|session| {
            Box::pin(async move {
                let dialect = session
                    .client
                    .params()
                    .map(|params| params.dialect.to_string())
                    .unwrap_or_default();
                let held = session.client.session();
                Ok(Protection {
                    dialect,
                    signed: held.should_sign,
                    encrypted: held.should_encrypt,
                })
            })
        })
        .await
    }

    /// `path` on the share: under the source's folder, `/` between names.
    fn remote(&self, path: &RelPath) -> String {
        match (self.settings.base.is_root(), path.is_root()) {
            (true, _) => path.as_str().to_string(),
            (false, true) => self.settings.base.as_str().to_string(),
            (false, false) => format!("{}/{}", self.settings.base, path),
        }
    }

    /// Runs `work` on the session, signing in when there is none, and once
    /// more on a new session when the old one was lost, all within the
    /// adapter's time limit. The session is taken out while `work` runs: a
    /// call that is cancelled (by this limit, or by a caller that gave up)
    /// drops it, so a session left half way is never used again.
    async fn with_session<T>(
        &self,
        work: impl for<'a> Fn(&'a mut Session) -> Work<'a, T>,
    ) -> ProviderResult<T> {
        self.attempts(2, smb_error, work).await
    }

    /// [`Smb::with_session`], tried at most `tries` times, a failure told by
    /// `told`. What must not happen twice is tried once: an answer that was
    /// lost does not say whether it happened.
    async fn attempts<T, E: From<ProviderError>>(
        &self,
        tries: usize,
        told: fn(&smb2::Error) -> E,
        work: impl for<'a> Fn(&'a mut Session) -> Work<'a, T>,
    ) -> Result<T, E> {
        let attempts = async {
            let mut held = self.session.lock().await;
            for attempt in 1..=tries {
                let mut session = match held.take() {
                    Some(session) => session,
                    None => self.connect().await?,
                };
                match work(&mut session).await {
                    Ok(value) => {
                        *held = Some(session);
                        return Ok(value);
                    }
                    // The session is dropped: the next attempt signs in again.
                    Err(error) if lost(&error) && attempt < tries => {}
                    Err(error) => {
                        if !lost(&error) {
                            *held = Some(session);
                        }
                        return Err(told(&error));
                    }
                }
            }
            Err(
                ProviderError::Unreachable(format!("{ADAPTER}: the server could not be read"))
                    .into(),
            )
        };
        tokio::time::timeout(self.settings.timeout, attempts)
            .await
            .unwrap_or_else(|_| {
                Err(
                    ProviderError::Timeout(format!("{ADAPTER}: the server did not answer in time"))
                        .into(),
                )
            })
    }

    /// What `path` is, refusing a link at any of its components: a link
    /// the server marks as one (a junction, a symbolic link of a Windows
    /// server) in the middle of a path leads elsewhere as much as at its
    /// end. Every component is asked at once, in one round of requests.
    async fn stat(&self, path: &RelPath) -> ProviderResult<FileInfo> {
        let mut prefix = RelPath::root();
        let mut chain = Vec::with_capacity(path.depth());
        for name in path.components() {
            prefix = prefix
                .join(name)
                .map_err(|_| ProviderError::NotFound(format!("{ADAPTER}: no such entry")))?;
            chain.push(self.remote(&prefix));
        }
        if chain.is_empty() {
            chain.push(self.remote(path));
        }
        let infos = self
            .with_session(|session| {
                let chain = chain.clone();
                Box::pin(async move {
                    let refs: Vec<&str> = chain.iter().map(String::as_str).collect();
                    let mut infos = Vec::with_capacity(refs.len());
                    for info in session.client.stat_files(&session.tree, &refs).await {
                        infos.push(info?);
                    }
                    Ok(infos)
                })
            })
            .await?;
        if infos.iter().any(FileInfo::is_link) {
            return Err(ProviderError::NotFound(format!("{ADAPTER}: no such entry")));
        }
        infos
            .into_iter()
            .last()
            .ok_or_else(|| ProviderError::NotFound(format!("{ADAPTER}: no such entry")))
    }
}

fn entry_of(path: RelPath, info: &FileInfo) -> Entry {
    if info.is_directory {
        Entry::folder(path, time(info.modified))
    } else {
        Entry::file(path, info.size, time(info.modified))
    }
}

fn listed(path: RelPath, item: &DirectoryEntry) -> Entry {
    if item.is_directory {
        Entry::folder(path, time(item.modified))
    } else {
        Entry::file(path, item.size, time(item.modified))
    }
}

#[async_trait]
impl FileLibrary for Smb {
    async fn item(&self, path: &RelPath) -> ProviderResult<Entry> {
        let info = self.stat(path).await?;
        Ok(entry_of(path.clone(), &info))
    }

    async fn view(&self, path: &RelPath, view: &View) -> ProviderResult<Listing> {
        if !self.stat(path).await?.is_directory {
            return Err(ProviderError::NotFound(format!(
                "{ADAPTER}: no such folder"
            )));
        }
        let remote = self.remote(path);
        // Read a batch at a time and stop past LIST_MAX: a folder of a
        // million entries is never held whole. A link the server marks as
        // one is left out; a link it would not follow out of the share it
        // does not list (Samba with `wide links = no`).
        let (items, truncated, left_out) = self
            .with_session(|session| {
                let remote = remote.clone();
                Box::pin(async move {
                    let mut reader = session
                        .client
                        .open_directory_reader(&mut session.tree, &remote)
                        .await?;
                    let mut items = Vec::new();
                    let mut truncated = false;
                    let mut left_out = 0;
                    while let Some(batch) = reader.next_batch().await? {
                        for item in batch {
                            // The folder itself and the one above it.
                            if item.name == "." || item.name == ".." {
                                continue;
                            }
                            if item.is_link() || check_name(&item.name).is_err() {
                                left_out += 1;
                                continue;
                            }
                            if items.len() >= LIST_MAX {
                                truncated = true;
                                break;
                            }
                            items.push(item);
                        }
                        if truncated {
                            break;
                        }
                    }
                    let _ = reader.close().await;
                    Ok((items, truncated, left_out))
                })
            })
            .await?;
        let entries = items
            .iter()
            .filter_map(|item| Some(listed(path.join(&item.name).ok()?, item)))
            .collect();
        Ok(Listing {
            left_out,
            ..Listing::view(entries, view, truncated)
        })
    }

    async fn read(&self, path: &RelPath, offset: u64, length: usize) -> ProviderResult<Chunk> {
        let info = self.stat(path).await?;
        if info.is_directory {
            return Err(ProviderError::NotFound(format!("{ADAPTER}: no such file")));
        }
        let remote = self.remote(path);
        let length = length.min(CHUNK_MAX) as u64;
        let reader = self
            .with_session(|session| {
                let remote = remote.clone();
                Box::pin(async move {
                    session
                        .client
                        .open_file_reader(&session.tree, &remote)
                        .await
                })
            })
            .await?;
        let size = reader.size();
        let modified = time(reader.info().modified);
        let read =
            tokio::time::timeout(self.settings.timeout, reader.read_at(offset, length)).await;
        let _ = reader.close().await;
        let bytes = match read {
            Ok(Ok(bytes)) => bytes,
            Ok(Err(error)) => {
                if lost(&error) {
                    *self.session.lock().await = None;
                }
                return Err(smb_error(&error));
            }
            Err(_) => {
                *self.session.lock().await = None;
                return Err(ProviderError::Timeout(format!(
                    "{ADAPTER}: the server did not answer in time"
                )));
            }
        };
        Ok(Chunk {
            bytes,
            size,
            modified,
        })
    }
}

mod write;

#[cfg(test)]
mod tests;

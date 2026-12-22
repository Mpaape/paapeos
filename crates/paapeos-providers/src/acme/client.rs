//! The ACME client (RFC 8555): one certificate, obtained and renewed from an
//! authority, kept in files for a reverse proxy to read (ADR 55).
//!
//! # Files
//!
//! Under the `state_dir` of the entry, which has to exist:
//!
//! - `<id>/privkey.pem` and `<id>/fullchain.pem`: the certificate's key, and
//!   the certificate followed by those that sign it;
//! - `.acme/<id>.account.json`: the account at the authority, with its key;
//! - `.acme/<id>.issued.json`: which directory issued the certificate.
//!
//! Every file is made readable by the server's user only (mode 0600, in
//! directories of mode 0700). Windows has no such modes: there the access
//! list of `state_dir`, which new files inherit, is what protects them.
//!
//! A private key is in these files, and in memory while one is written. No
//! error, no answer and no `Debug` text of this module carries one.
//!
//! # A key and its chain change together
//!
//! Both are written whole next to the old ones, then the key is renamed, then
//! the chain. A new chain without a new key therefore means that the server
//! stopped between the two renames, and the next call finishes the second.

use super::dns01::{clean_up, propagated, DnsChallenge};
use crate::exposure::issuers::read_certificate_file;
use crate::exposure::x509::{describe, Described};
use crate::http::describe as describe_http;
use async_trait::async_trait;
use bytes::Bytes;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse, ChallengeType,
    Error, HttpClient, Identifier, LetsEncrypt, NewAccount, NewOrder, Order, OrderStatus,
    RetryPolicy,
};
use paapeos_core::exposure::certs::{
    der_of, Acme, CertificateIssuer, CertificateRenewer, Challenge, Issued, Issuer, IssuerKind,
    IssuerView, Renewal,
};
use paapeos_core::network::address::{normal_name, valid_name};
use paapeos_core::ports::{ProviderError, ProviderResult};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::io::{ErrorKind, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::Mutex;

/// Longest one answer of the authority may take: more than `[http]` gives a
/// service of the house, because an authority signs while it is asked.
const ANSWER_LIMIT: Duration = Duration::from_secs(60);
/// Longest a record may take to be seen, and how long to wait between looks.
const SEEN_LIMIT: Duration = Duration::from_secs(300);
const SEEN_PAUSE: Duration = Duration::from_secs(3);
/// How long the authority is asked whether it has checked, or has signed.
const RETRIES: RetryPolicy = RetryPolicy::new()
    .initial_delay(Duration::from_millis(500))
    .timeout(Duration::from_secs(180));
/// The most names of one certificate: what the public authorities take.
const NAMES_MAX: usize = 100;

const KEY: &str = "privkey.pem";
const CHAIN: &str = "fullchain.pem";

/// One certificate to obtain. It holds no secret.
#[derive(Debug, Clone)]
pub struct Settings {
    id: String,
    name: String,
    names: Vec<String>,
    directory: String,
    contact: Option<String>,
    state_dir: PathBuf,
    resolver: SocketAddr,
}

impl Settings {
    /// The certificate of the service `id`, called `name`, for `names`, from
    /// the authority whose ACME directory is `directory`.
    ///
    /// Without a `directory` it is the staging one of Let's Encrypt: no
    /// device trusts what it issues, and a first try that goes wrong does not
    /// use up the limits of the real one. `contact` is an e-mail address,
    /// given to the authority when the account is made. `resolver` is asked
    /// for the challenge's record before the authority is told to look.
    ///
    /// # Errors
    ///
    /// A sentence that names the option at fault.
    pub fn new(
        id: &str,
        name: &str,
        names: Vec<String>,
        directory: Option<String>,
        contact: Option<String>,
        state_dir: PathBuf,
        resolver: SocketAddr,
    ) -> Result<Settings, String> {
        let mut wanted: Vec<String> = Vec::new();
        for given in &names {
            let name = normal_name(given);
            let plain = name.strip_prefix("*.").unwrap_or(&name);
            if !valid_name(plain)
                || !plain.contains('.')
                || plain.parse::<std::net::IpAddr>().is_ok()
            {
                return Err(format!(
                    "options.names: {given:?} is not a name such as home.example.org or *.home.example.org"
                ));
            }
            if !wanted.contains(&name) {
                wanted.push(name);
            }
        }
        if wanted.is_empty() || wanted.len() > NAMES_MAX {
            return Err(format!("options.names needs 1 to {NAMES_MAX} names"));
        }
        let directory = directory.unwrap_or_else(|| LetsEncrypt::Staging.url().to_string());
        if !directory.starts_with("https://") {
            return Err("options.directory must start with https://".to_string());
        }
        let contact = match contact {
            None => None,
            Some(mail) => {
                let mail = mail.trim().trim_start_matches("mailto:").to_string();
                if !mail.contains('@') || mail.contains(char::is_whitespace) {
                    return Err("options.contact is an e-mail address".to_string());
                }
                Some(format!("mailto:{mail}"))
            }
        };
        if !state_dir.is_absolute() {
            return Err("options.state_dir must be an absolute path".to_string());
        }
        Ok(Settings {
            id: id.to_string(),
            name: name.to_string(),
            names: wanted,
            directory,
            contact,
            state_dir,
            resolver,
        })
    }

    /// Where the certificate and its key are.
    fn dir(&self) -> PathBuf {
        self.state_dir.join(&self.id)
    }

    /// The file `<id>.<what>.json` of the client's own.
    fn own_file(&self, what: &str) -> PathBuf {
        let own = self.state_dir.join(".acme");
        own.join(format!("{}.{what}.json", self.id))
    }
}

/// The account at the authority, as it is kept. Never `Debug`: it has a key.
#[derive(Serialize, Deserialize)]
struct AccountFile {
    directory: String,
    credentials: AccountCredentials,
}

/// Which directory issued the certificate in place.
#[derive(Serialize, Deserialize)]
struct IssuedFile {
    directory: String,
}

/// Obtains and renews one certificate.
pub struct AcmeClient {
    http: reqwest::Client,
    settings: Settings,
    dns: Box<dyn DnsChallenge>,
    /// One renewal at a time.
    one: Mutex<()>,
}

impl std::fmt::Debug for AcmeClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AcmeClient")
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

impl AcmeClient {
    /// The client that keeps the certificate of `settings`, asking the
    /// authority with `http` and proving the names with `dns`.
    pub fn new(
        http: reqwest::Client,
        settings: Settings,
        dns: Box<dyn DnsChallenge>,
    ) -> AcmeClient {
        AcmeClient {
            http,
            settings,
            dns,
            one: Mutex::new(()),
        }
    }

    /// What the certificate in place says; `None` when there is none, or it
    /// cannot be read as one, or its key is missing.
    fn current(&self) -> ProviderResult<Option<Described>> {
        let dir = self.settings.dir();
        for file in [KEY, CHAIN] {
            match std::fs::metadata(dir.join(file)) {
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(unusable("read the certificate", &error)),
                Ok(_) => {}
            }
        }
        let bytes = read_certificate_file(&dir.join(CHAIN)).map_err(|_| {
            ProviderError::Invalid("the certificate's file cannot be read".to_string())
        })?;
        let der = std::str::from_utf8(&bytes).ok().and_then(der_of);
        Ok(der.and_then(|der| describe(&der).ok()))
    }

    /// Whether `described` is for every name configured, from the directory
    /// configured.
    fn fits(&self, described: &Described) -> bool {
        let from = std::fs::read(self.settings.own_file("issued"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<IssuedFile>(&bytes).ok());
        covers(described, &self.settings.names)
            && from.is_some_and(|issued| issued.directory == self.settings.directory)
    }

    fn is_due(&self, now: u64) -> ProviderResult<bool> {
        Ok(match self.current()? {
            None => true,
            Some(found) => !self.fits(&found) || renew_at(&found).is_none_or(|at| at <= now),
        })
    }

    fn issued(&self, found: Option<&Described>) -> Issued {
        Issued {
            name: self.settings.id.clone(),
            scope: None,
            hosts: found.map_or_else(|| self.settings.names.clone(), |d| d.names.clone()),
            issuer: self.settings.name.clone(),
            not_after: found.and_then(|d| d.not_after),
            renew_at: found.and_then(renew_at),
            ready: Some(found.is_some_and(|d| self.fits(d))),
        }
    }

    /// Makes the directories, and sees that they can be written before
    /// anything is asked of the authority.
    fn prepare(&self) -> ProviderResult<()> {
        if !self.settings.state_dir.is_dir() {
            return Err(ProviderError::Invalid(
                "options.state_dir is not there: it has to be a directory the server can write"
                    .to_string(),
            ));
        }
        for dir in [self.settings.dir(), self.settings.state_dir.join(".acme")] {
            let probe = dir.join(".write");
            make_private_dir(&dir)
                .and_then(|()| write_private(&probe, b""))
                .and_then(|()| std::fs::remove_file(&probe))
                .map_err(|error| unusable("write under options.state_dir", &error))?;
        }
        Ok(())
    }

    /// The account at the authority: the one kept, or a new one.
    async fn account(&self) -> ProviderResult<Account> {
        let file = self.settings.own_file("account");
        let kept = match std::fs::read(&file) {
            // What it holds is never part of the error.
            Ok(bytes) => Some(serde_json::from_slice::<AccountFile>(&bytes).map_err(|_| {
                ProviderError::Invalid("the file of the ACME account cannot be read".to_string())
            })?),
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(error) => return Err(unusable("read the ACME account", &error)),
        };
        let builder = Account::builder_with_http(Box::new(Http(self.http.clone())));
        if let Some(kept) = kept.filter(|kept| kept.directory == self.settings.directory) {
            return builder
                .from_credentials(kept.credentials)
                .await
                .map_err(told);
        }
        let contact: Vec<&str> = self.settings.contact.iter().map(String::as_str).collect();
        let new = NewAccount {
            contact: &contact,
            terms_of_service_agreed: true,
            only_return_existing: false,
        };
        let directory = self.settings.directory.clone();
        let (account, credentials) = builder
            .create(&new, directory.clone(), None)
            .await
            .map_err(told)?;
        let bytes = serde_json::to_vec(&AccountFile {
            directory,
            credentials,
        })
        .map_err(|_| ProviderError::Invalid("the ACME account cannot be kept".to_string()))?;
        replace(&file, &bytes).map_err(|error| unusable("keep the ACME account", &error))?;
        Ok(account)
    }

    /// Orders the certificate: its key and its chain, in PEM. The records it
    /// may have written are in `records`, whatever the answer.
    async fn order(
        &self,
        account: &Account,
        records: &mut Vec<(String, String)>,
    ) -> ProviderResult<(String, String)> {
        let names: Vec<Identifier> = self
            .settings
            .names
            .iter()
            .cloned()
            .map(Identifier::Dns)
            .collect();
        let mut order = account
            .new_order(&NewOrder::new(&names))
            .await
            .map_err(told)?;

        // All the records first: a domain and its wildcard share a name, and
        // a resolver may keep an answer that has only one of them.
        let mut wanted = Vec::new();
        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization.map_err(told)?;
            match authorization.status {
                AuthorizationStatus::Pending => {}
                AuthorizationStatus::Valid => continue,
                _ => return Err(refused("the authority takes no proof for a name")),
            }
            let challenge = authorization
                .challenge(ChallengeType::Dns01)
                .ok_or_else(|| refused("the authority offers no DNS challenge"))?;
            let Identifier::Dns(name) = challenge.identifier().identifier else {
                return Err(refused("the authority asks about something not ordered"));
            };
            let name = normal_name(name);
            if !self.settings.names.iter().any(|n| bare(n) == name) {
                return Err(refused("the authority asks about a name not ordered"));
            }
            wanted.push((
                format!("_acme-challenge.{name}"),
                challenge.key_authorization().dns_value(),
            ));
        }
        for (name, value) in wanted {
            // Kept first: one that fails may have been written all the same.
            records.push((name.clone(), value.clone()));
            self.dns.present(&name, &value).await?;
        }
        for (name, value) in records.iter() {
            propagated(self.settings.resolver, name, value, SEEN_LIMIT, SEEN_PAUSE).await?;
        }

        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization.map_err(told)?;
            if authorization.status != AuthorizationStatus::Pending {
                continue;
            }
            if let Some(mut challenge) = authorization.challenge(ChallengeType::Dns01) {
                challenge.set_ready().await.map_err(told)?;
            }
        }
        if order.poll_ready(&RETRIES).await.map_err(told)? != OrderStatus::Ready {
            return Err(why_invalid(&mut order).await);
        }
        let key = order.finalize().await.map_err(told)?;
        let chain = order.poll_certificate(&RETRIES).await.map_err(told)?;
        Ok((key, chain))
    }

    /// Puts a new key and its chain in the place of the old ones, once it is
    /// sure they belong together and are for the names asked.
    fn install(&self, key: &str, chain: &str) -> ProviderResult<Described> {
        let described = belongs(key, chain).ok_or_else(|| {
            ProviderError::Invalid(
                "the authority's certificate cannot be read, or is for another key".to_string(),
            )
        })?;
        if !covers(&described, &self.settings.names) {
            return Err(refused("the authority left a name out of the certificate"));
        }
        swap(&self.settings.dir(), key, chain)
            .and_then(|()| {
                let issued = serde_json::to_vec(&IssuedFile {
                    directory: self.settings.directory.clone(),
                })?;
                replace(&self.settings.own_file("issued"), &issued)
            })
            .map_err(|error| unusable("put the new certificate in place", &error))?;
        Ok(described)
    }

    fn finish(&self) -> ProviderResult<()> {
        finish_swap(&self.settings.dir())
            .map_err(|error| unusable("finish the last renewal", &error))
    }
}

#[async_trait]
impl CertificateRenewer for AcmeClient {
    async fn due(&self, now: u64) -> ProviderResult<bool> {
        let _one = self.one.lock().await;
        self.finish()?;
        self.is_due(now)
    }

    async fn renew(&self, now: u64, force: bool) -> ProviderResult<Renewal> {
        let _one = self.one.lock().await;
        self.finish()?;
        if !force && !self.is_due(now)? {
            return Ok(Renewal::NotDue);
        }
        self.prepare()?;
        let account = self.account().await?;
        let mut records = Vec::new();
        let made = self.order(&account, &mut records).await;
        let pairs: Vec<(&str, &str)> = records
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let left = clean_up(self.dns.as_ref(), &pairs).await;
        match made.and_then(|(key, chain)| self.install(&key, &chain)) {
            Ok(described) => Ok(Renewal::Renewed {
                issued: self.issued(Some(&described)),
                left,
            }),
            Err(error) if left.is_empty() => Err(error),
            Err(error) => Err(ProviderError::Invalid(format!(
                "{error}; {}",
                left.join("; ")
            ))),
        }
    }
}

#[async_trait]
impl CertificateIssuer for AcmeClient {
    async fn view(&self) -> ProviderResult<IssuerView> {
        Ok(IssuerView {
            issuers: vec![Issuer {
                name: self.settings.name.clone(),
                kind: IssuerKind::Acme,
                ready: None,
                authority: None,
                authority_error: None,
                acme: Some(Acme {
                    staging: self.settings.directory.contains("staging"),
                    server: self.settings.directory.clone(),
                    challenge: Challenge::Dns,
                }),
            }],
            issued: vec![self.issued(self.current()?.as_ref())],
        })
    }
}

/// This crate's HTTP client as the one of the ACME crate, so `[http]
/// extra_ca_files` holds for a house's own ACME server too.
struct Http(reqwest::Client);

impl HttpClient for Http {
    fn request(
        &self,
        request: http::Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, Error>> + Send>> {
        let client = self.0.clone();
        Box::pin(async move {
            let failed = |error: reqwest::Error| Error::Other(describe_http(&error).into());
            let mut request =
                reqwest::Request::try_from(request.map(reqwest::Body::wrap)).map_err(failed)?;
            *request.timeout_mut() = Some(ANSWER_LIMIT);
            let answer = client.execute(request).await.map_err(failed)?;
            Ok(BytesResponse::from(http::Response::from(answer)))
        })
    }
}

/// An error of the ACME crate, in words. What an answer that could not be
/// read held is left out.
fn told(error: Error) -> ProviderError {
    match error {
        Error::Api(problem) => ProviderError::Invalid(format!("the authority refused: {problem}")),
        Error::Timeout(_) => {
            ProviderError::Timeout("the authority did not finish in time".to_string())
        }
        Error::Json(_) => {
            ProviderError::Invalid("the authority's answer cannot be read".to_string())
        }
        Error::Other(error) => ProviderError::Unreachable(format!("the authority: {error}")),
        other => ProviderError::Invalid(format!("the authority: {other}")),
    }
}

fn refused(what: &str) -> ProviderError {
    ProviderError::Invalid(what.to_string())
}

/// A failure with a file. Not its path: the sentence reaches whoever reads
/// the section.
fn unusable(what: &str, error: &std::io::Error) -> ProviderError {
    ProviderError::Invalid(format!("cannot {what}: {}", error.kind()))
}

/// Why the authority gave an order up: what it says of the challenge it
/// could not check.
async fn why_invalid(order: &mut Order) -> ProviderError {
    let mut authorizations = order.authorizations();
    while let Some(Ok(mut authorization)) = authorizations.next().await {
        let Ok(state) = authorization.refresh().await else {
            continue;
        };
        if let Some(problem) = state.challenges.iter().find_map(|c| c.error.as_ref()) {
            return ProviderError::Invalid(format!("the authority refused: {problem}"));
        }
    }
    refused("the authority gave the order up without saying why")
}

/// `name` without its wildcard.
fn bare(name: &str) -> &str {
    name.strip_prefix("*.").unwrap_or(name)
}

fn covers(described: &Described, names: &[String]) -> bool {
    names
        .iter()
        .all(|name| described.names.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// When to renew: once two thirds of the certificate's life have passed, so
/// one that lasts days is renewed in time too.
fn renew_at(described: &Described) -> Option<u64> {
    let (start, end) = (described.not_before?, described.not_after?);
    Some(start + end.checked_sub(start)? / 3 * 2)
}

/// What the first certificate of `chain` says, when `key` is its key.
fn belongs(key: &str, chain: &str) -> Option<Described> {
    let certificates: Vec<CertificateDer<'static>> =
        CertificateDer::pem_slice_iter(chain.as_bytes())
            .collect::<Result<_, _>>()
            .ok()?;
    let described = describe(certificates.first()?).ok()?;
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes()).ok()?;
    let key = rustls::crypto::ring::sign::any_supported_type(&key).ok()?;
    rustls::sign::CertifiedKey::new(certificates, key)
        .keys_match()
        .ok()?;
    Some(described)
}

/// The name a file has until it takes the place of `path`.
fn next(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".new");
    PathBuf::from(name)
}

fn make_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Writes a new file only its owner reads. One that is there is removed
/// first: it would keep its mode, or be a link to somewhere else.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    remove(path)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Puts `bytes` at `path` whole, or leaves what was there.
fn replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_private(&next(path), bytes)?;
    std::fs::rename(next(path), path)
}

/// Puts a key and its chain in the place of the old ones. See the
/// [module](self) for the order.
fn swap(dir: &Path, key: &str, chain: &str) -> std::io::Result<()> {
    write_private(&next(&dir.join(KEY)), key.as_bytes())?;
    write_private(&next(&dir.join(CHAIN)), chain.as_bytes())?;
    std::fs::rename(next(&dir.join(KEY)), dir.join(KEY))?;
    std::fs::rename(next(&dir.join(CHAIN)), dir.join(CHAIN))?;
    // The renames themselves reach the disk with the directory.
    #[cfg(unix)]
    std::fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Finishes a [`swap`] that stopped between its two renames, and drops what
/// one that stopped before them wrote.
fn finish_swap(dir: &Path) -> std::io::Result<()> {
    let (key, chain) = (next(&dir.join(KEY)), next(&dir.join(CHAIN)));
    if key.try_exists()? {
        // The chain first: alone it would mean that the key is in place.
        remove(&chain)?;
        remove(&key)
    } else if chain.try_exists()? {
        std::fs::rename(chain, dir.join(CHAIN))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

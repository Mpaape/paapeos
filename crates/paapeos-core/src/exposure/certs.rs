//! Who issues the house's certificates, whether an internal authority is
//! limited to the house, and what each address really serves (ADR 33).
//!
//! An issuer reports only public data: the authority's certificate, never
//! its private key. Adapters that read files or a cluster must not read,
//! keep or return a key; the types here have no field that could carry one.
//! An adapter that obtains certificates itself ([`CertificateRenewer`], ADR
//! 55) holds their keys in files, and answers the same public data.

use super::{normal, House, Network};
use crate::ports::ProviderResult;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;

/// A certificate that ends within this many seconds "ends soon": 14 days.
pub const ENDS_SOON: u64 = 14 * 86_400;

/// What kind of issuer it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum IssuerKind {
    /// The house's own authority: every device installs it once.
    Internal,
    /// A public authority reached through ACME: nothing to install on any
    /// device, but it needs a public domain.
    Acme,
    /// Something this build does not know.
    #[serde(other)]
    Unknown,
}

/// How an ACME issuer proves it controls a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Challenge {
    /// A DNS record: nothing in the house has to be reachable from outside.
    Dns,
    /// A file served over HTTP: the name must be reachable from the
    /// internet on port 80.
    Http,
    /// Not known.
    #[serde(other)]
    Unknown,
}

/// The name constraints of an authority's certificate (RFC 5280,
/// 4.2.1.10), as read from it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NameConstraints {
    /// Whether the extension is marked critical.
    pub critical: bool,
    /// DNS names it may issue for (and those under them).
    #[serde(default)]
    pub permitted_names: Vec<String>,
    /// Networks it may issue for.
    #[serde(default)]
    pub permitted_networks: Vec<Network>,
    /// DNS names it may not issue for.
    #[serde(default)]
    pub excluded_names: Vec<String>,
    /// Networks it may not issue for.
    #[serde(default)]
    pub excluded_networks: Vec<Network>,
}

/// An authority's public certificate, as an issuer reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authority {
    /// Its subject, as people read it.
    pub subject: String,
    /// The SHA-256 of its DER, in hex pairs separated by `:`.
    pub fingerprint: String,
    /// When it stops being valid, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
    /// Its name constraints; `None` when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<NameConstraints>,
    /// The certificate in PEM: public, and what a device installs.
    pub pem: String,
}

/// What an authority's name constraints say about the house.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Constraint {
    /// Critical constraints that permit only the house's names and
    /// networks.
    Limited,
    /// No constraints: it could speak for any site of the internet.
    Missing,
    /// It permits names or networks that are not the house's.
    Wider {
        /// What it permits beyond the house: names, networks, or `*` for
        /// every name or `0.0.0.0/0` for every address.
        beyond: Vec<String>,
    },
    /// Limited, but the extension is not marked critical, so some clients
    /// may ignore it.
    NotCritical,
    /// The house's names are not declared, so there is nothing to judge
    /// against.
    NotKnown,
}

impl Constraint {
    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(&self) -> &'static str {
        match self {
            Constraint::Limited => "limited",
            Constraint::Missing => "missing",
            Constraint::Wider { .. } => "wider",
            Constraint::NotCritical => "not_critical",
            Constraint::NotKnown => "not_known",
        }
    }

    /// Whether it needs the owner's attention.
    #[must_use]
    pub fn is_risk(&self) -> bool {
        matches!(
            self,
            Constraint::Missing | Constraint::Wider { .. } | Constraint::NotCritical
        )
    }
}

fn every_address(networks: &[Network]) -> (bool, bool) {
    let v4 = networks
        .iter()
        .any(|network| network.address.is_ipv4() && network.prefix == 0);
    let v6 = networks
        .iter()
        .any(|network| network.address.is_ipv6() && network.prefix == 0);
    (v4, v6)
}

/// What `constraints` say about `house`.
///
/// DNS names are limited when every permitted name is the house's. Addresses
/// are limited when every permitted network is the house's, or when every
/// address is excluded (`0.0.0.0/0` and `::/0`); without either, a
/// constrained authority can still issue for any address. A permitted
/// family leaves the other family open, so both are checked.
///
/// # Examples
///
/// ```
/// use paapeos_core::exposure::certs::{judge, Constraint, NameConstraints};
/// use paapeos_core::exposure::{House, Network};
///
/// let house = House {
///     domains: vec!["home.example.org".into()],
///     networks: vec![Network::parse("192.0.2.0/24").unwrap()],
/// };
/// let limited = NameConstraints {
///     critical: true,
///     permitted_names: vec!["home.example.org".into()],
///     permitted_networks: vec![Network::parse("192.0.2.0/24").unwrap()],
///     excluded_networks: vec![Network::parse("::/0").unwrap()],
///     ..NameConstraints::default()
/// };
/// assert_eq!(judge(Some(&limited), &house), Constraint::Limited);
/// assert_eq!(judge(None, &house), Constraint::Missing);
/// ```
#[must_use]
pub fn judge(constraints: Option<&NameConstraints>, house: &House) -> Constraint {
    let Some(constraints) = constraints else {
        return Constraint::Missing;
    };
    if house.is_empty() {
        return Constraint::NotKnown;
    }
    let mut beyond: Vec<String> = Vec::new();
    if constraints.permitted_names.is_empty() {
        beyond.push("*".to_string());
    }
    for name in &constraints.permitted_names {
        if !house.owns_name(name) {
            beyond.push(normal(name));
        }
    }
    let (v4_closed, v6_closed) = every_address(&constraints.excluded_networks);
    let permits_v4 = constraints
        .permitted_networks
        .iter()
        .any(|network| network.address.is_ipv4());
    let permits_v6 = constraints
        .permitted_networks
        .iter()
        .any(|network| network.address.is_ipv6());
    if !v4_closed && !permits_v4 {
        beyond.push("0.0.0.0/0".to_string());
    }
    if !v6_closed && !permits_v6 {
        beyond.push("::/0".to_string());
    }
    for network in &constraints.permitted_networks {
        let closed = if network.address.is_ipv4() {
            v4_closed
        } else {
            v6_closed
        };
        if !closed && !house.owns_network(network) {
            beyond.push(network.to_string());
        }
    }
    if !beyond.is_empty() {
        return Constraint::Wider { beyond };
    }
    if constraints.critical {
        Constraint::Limited
    } else {
        Constraint::NotCritical
    }
}

/// An ACME issuer's account and challenge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Acme {
    /// The ACME directory it uses.
    pub server: String,
    /// How it proves control of a name.
    pub challenge: Challenge,
    /// Whether it is a staging directory, whose certificates no device
    /// trusts.
    pub staging: bool,
}

/// One issuer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issuer {
    /// Its name at the source.
    pub name: String,
    /// Its kind.
    pub kind: IssuerKind,
    /// Whether the source says it is ready, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
    /// The authority's public certificate, for an internal issuer whose
    /// certificate paapeOS was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<Authority>,
    /// Why the authority's certificate could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_error: Option<String>,
    /// The ACME account, for an ACME issuer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acme: Option<Acme>,
}

/// One certificate an issuer issued.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issued {
    /// Its name at the source.
    pub name: String,
    /// Its scope at the source (a namespace), when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// The names it is for.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// The issuer's name.
    pub issuer: String,
    /// When it stops being valid, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
    /// When it is to be renewed, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renew_at: Option<u64>,
    /// Whether the source says it is ready, when it says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
}

/// How an issued certificate stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssuedState {
    /// Valid, not ending soon, renewed on time.
    Fine,
    /// Ends within [`ENDS_SOON`], and nothing says when it is renewed.
    EndsSoon,
    /// Already ended.
    Expired,
    /// Its renewal time has passed and it was not renewed.
    RenewalLate,
    /// The source says it is not ready.
    NotReady,
    /// Its end is not known.
    NotKnown,
}

impl Issued {
    /// How it stands at `now`.
    #[must_use]
    pub fn state(&self, now: u64) -> IssuedState {
        match (self.not_after, self.ready) {
            (Some(end), _) if end <= now => IssuedState::Expired,
            (_, Some(false)) => IssuedState::NotReady,
            (Some(_), _) if self.renew_at.is_some_and(|at| at + 3_600 < now) => {
                IssuedState::RenewalLate
            }
            // One whose renewal is planned and not late is in order however
            // close its end is: a certificate may last only days.
            (Some(end), _) if self.renew_at.is_none() && end <= now.saturating_add(ENDS_SOON) => {
                IssuedState::EndsSoon
            }
            (Some(_), _) => IssuedState::Fine,
            (None, _) => IssuedState::NotKnown,
        }
    }
}

/// What an issuer reports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuerView {
    /// Its issuers.
    #[serde(default)]
    pub issuers: Vec<Issuer>,
    /// The certificates they issued.
    #[serde(default)]
    pub issued: Vec<Issued>,
}

/// Who issues the house's certificates: a cluster's certificate
/// controller, files on disk. Read only, and never a private key.
#[async_trait]
pub trait CertificateIssuer: Send + Sync {
    /// Its issuers and what they issued.
    async fn view(&self) -> ProviderResult<IssuerView>;
}

/// What a call to renew a certificate did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renewal {
    /// It is not due yet; nothing was asked of the authority.
    NotDue,
    /// It was renewed: the new key and chain are where the old ones were.
    Renewed {
        /// The certificate now in place.
        issued: Issued,
        /// What was left behind and is worth knowing, one sentence each,
        /// such as a record that could not be removed from a zone.
        left: Vec<String>,
    },
}

/// Obtains a certificate and renews it (ADR 55): the write side of an
/// adapter that is an issuer too. Its private keys stay in its own files:
/// no answer and no error of this port carries one.
#[async_trait]
pub trait CertificateRenewer: Send + Sync {
    /// Whether it is time to renew at `now` (Unix seconds): there is no
    /// certificate, it is not for the names and the authority configured, or
    /// its renewal time has come. Asks nobody.
    ///
    /// # Errors
    ///
    /// When what is kept cannot be read.
    async fn due(&self, now: u64) -> ProviderResult<bool>;

    /// Renews when it is due at `now`, or in any case with `force`. It may
    /// take minutes. After an error the certificate in place is the one
    /// there was.
    ///
    /// # Errors
    ///
    /// Why there is no new certificate.
    async fn renew(&self, now: u64, force: bool) -> ProviderResult<Renewal>;
}

/// How the renewals of one source stand, as the use case keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewalStatus {
    /// The service's id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Whether one is asked for or going on now.
    #[serde(default)]
    pub running: bool,
    /// How many tries failed in a row.
    #[serde(default)]
    pub failures: u32,
    /// Why the last one failed, or what a good one left behind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// No try by itself before this moment, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_try: Option<u64>,
}

/// What an address really serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ServedState {
    /// A certificate the house trusts, for that name, in date.
    Valid,
    /// A trusted certificate for another name.
    WrongName,
    /// Its certificate has ended.
    Expired,
    /// A reverse proxy's placeholder certificate: the route has no
    /// certificate of its own.
    SelfSignedDefault,
    /// Signed by itself.
    SelfSigned,
    /// Signed by an authority the house does not trust.
    UnknownAuthority,
    /// It answers, but not with TLS.
    NoTls,
    /// It did not answer.
    Unreachable,
    /// Something this build does not know.
    #[serde(other)]
    NotKnown,
}

impl ServedState {
    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            ServedState::Valid => "valid",
            ServedState::WrongName => "wrong_name",
            ServedState::Expired => "expired",
            ServedState::SelfSignedDefault => "self_signed_default",
            ServedState::SelfSigned => "self_signed",
            ServedState::UnknownAuthority => "unknown_authority",
            ServedState::NoTls => "no_tls",
            ServedState::Unreachable => "unreachable",
            ServedState::NotKnown => "not_known",
        }
    }

    /// Whether a browser would warn.
    #[must_use]
    pub fn warns(self) -> bool {
        !matches!(
            self,
            ServedState::Valid | ServedState::Unreachable | ServedState::NotKnown
        )
    }
}

/// What one address served when asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Served {
    /// The address asked.
    pub address: String,
    /// What it served.
    pub state: ServedState,
    /// Its certificate's subject.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Its certificate's issuer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// The names it is for.
    #[serde(default)]
    pub names: Vec<String>,
    /// When it stops being valid, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
    /// What went wrong, in the adapter's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Checks what an address serves, trusting the public roots, the extra
/// authorities of `[http]` and the given internal authorities. Sends
/// nothing past the handshake.
#[async_trait]
pub trait ServedCheck: Send + Sync {
    /// What `address` (an `https` or `http` address) serves.
    async fn check(&self, address: &str, authorities: &[Authority]) -> Served;
}

/// Subjects of the placeholder certificates reverse proxies serve when a
/// route has none: Traefik's, ingress-nginx's, Caddy's local authority.
const PLACEHOLDERS: [&str; 4] = [
    "traefik default cert",
    "kubernetes ingress controller fake certificate",
    "caddy local authority",
    "haproxy default",
];

/// Whether a self-signed certificate with `subject` is a reverse proxy's
/// placeholder.
///
/// # Examples
///
/// ```
/// use paapeos_core::exposure::certs::placeholder;
///
/// assert!(placeholder("CN=TRAEFIK DEFAULT CERT"));
/// assert!(placeholder("O=Acme Co, CN=Kubernetes Ingress Controller Fake Certificate"));
/// assert!(!placeholder("CN=nas.home.example.org"));
/// ```
#[must_use]
pub fn placeholder(subject: &str) -> bool {
    let subject = subject.to_ascii_lowercase();
    PLACEHOLDERS.iter().any(|known| subject.contains(known))
}

/// The SHA-256 of `der`, in uppercase hex pairs separated by `:`, the way
/// systems show a certificate's fingerprint.
///
/// # Examples
///
/// ```
/// use paapeos_core::exposure::certs::fingerprint;
///
/// assert_eq!(fingerprint(b"").len(), 32 * 3 - 1);
/// assert!(fingerprint(b"").starts_with("E3:B0:C4:42"));
/// ```
#[must_use]
pub fn fingerprint(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(der);
    let mut out = String::with_capacity(95);
    for (index, byte) in digest.iter().enumerate() {
        if index > 0 {
            out.push(':');
        }
        let _ = write!(out, "{byte:02X}");
    }
    out
}

/// Whether two fingerprints are the same, ignoring case, `:` and spaces.
#[must_use]
pub fn same_fingerprint(a: &str, b: &str) -> bool {
    let clean = |text: &str| -> String {
        text.chars()
            .filter(char::is_ascii_hexdigit)
            .map(|c| c.to_ascii_uppercase())
            .collect()
    };
    let (a, b) = (clean(a), clean(b));
    a.len() == 64 && a == b
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `bytes` in standard base64 with padding.
#[must_use]
pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        let symbols = [18, 12, 6, 0].map(|shift| ALPHABET[((n >> shift) & 63) as usize] as char);
        out.push(symbols[0]);
        out.push(symbols[1]);
        out.push(if chunk.len() > 1 { symbols[2] } else { '=' });
        out.push(if chunk.len() > 2 { symbols[3] } else { '=' });
    }
    out
}

/// `der` as a PEM `CERTIFICATE` block.
#[must_use]
pub fn pem(der: &[u8]) -> String {
    let body = base64(der);
    let mut out = String::from("-----BEGIN CERTIFICATE-----\n");
    for line in body.as_bytes().chunks(64) {
        out.push_str(&String::from_utf8_lossy(line));
        out.push('\n');
    }
    out.push_str("-----END CERTIFICATE-----\n");
    out
}

/// The DER of the first `CERTIFICATE` block of `pem`, when there is one.
#[must_use]
pub fn der_of(pem: &str) -> Option<Vec<u8>> {
    let start = pem.find("-----BEGIN CERTIFICATE-----")? + 27;
    let end = start + pem[start..].find("-----END CERTIFICATE-----")?;
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in pem[start..end].bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Who a configuration profile is signed as: public data of the
/// certificate, never its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedBy {
    /// The certificate's subject.
    pub subject: String,
    /// Who issued it.
    pub issuer: String,
    /// When it stops being valid, in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_after: Option<u64>,
}

/// A configuration profile, signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedProfile {
    /// What a device downloads: the profile inside its signature.
    pub bytes: Vec<u8>,
    /// Who signed it.
    pub by: SignedBy,
}

/// Signs the configuration profile of [`apple_profile`] with a certificate
/// the owner names (ADR 55). The key is read for each signature: it is not
/// kept, and no answer and no error carries it.
#[async_trait]
pub trait ProfileSigner: Send + Sync {
    /// `profile`, signed at `now` (Unix seconds).
    ///
    /// # Errors
    ///
    /// Why it cannot be signed: a file that cannot be read, a key that is
    /// not the certificate's, a certificate out of date.
    async fn sign(&self, profile: &[u8], now: u64) -> ProviderResult<SignedProfile>;
}

/// An Apple configuration profile that installs `der` as a trusted root:
/// for iPhone, iPad and Mac. Unsigned until a [`ProfileSigner`] signs it, so
/// by itself the device shows it as not verified; signed or not, the
/// fingerprint is how the person checks it. The identifiers
/// come from the certificate's fingerprint, so the same authority always
/// gives the same profile and installing it again replaces it.
#[must_use]
pub fn apple_profile(name: &str, der: &[u8]) -> String {
    let print = fingerprint(der).replace(':', "");
    let uuid = |salt: usize| -> String {
        let hex = &print[salt..salt + 32];
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    };
    let name = xml(name);
    let id = &print[..16].to_ascii_lowercase();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>PayloadContent</key>
  <array>
    <dict>
      <key>PayloadCertificateFileName</key>
      <string>house.cer</string>
      <key>PayloadContent</key>
      <data>{data}</data>
      <key>PayloadDisplayName</key>
      <string>{name}</string>
      <key>PayloadIdentifier</key>
      <string>org.paapeos.trust.{id}.root</string>
      <key>PayloadType</key>
      <string>com.apple.security.root</string>
      <key>PayloadUUID</key>
      <string>{inner}</string>
      <key>PayloadVersion</key>
      <integer>1</integer>
    </dict>
  </array>
  <key>PayloadDescription</key>
  <string>The certificate authority of the server. SHA-256 {fingerprint}</string>
  <key>PayloadDisplayName</key>
  <string>{name}</string>
  <key>PayloadIdentifier</key>
  <string>org.paapeos.trust.{id}</string>
  <key>PayloadRemovalDisallowed</key>
  <false/>
  <key>PayloadType</key>
  <string>Configuration</string>
  <key>PayloadUUID</key>
  <string>{outer}</string>
  <key>PayloadVersion</key>
  <integer>1</integer>
</dict>
</plist>
"#,
        data = base64(der),
        inner = uuid(0),
        outer = uuid(32),
        fingerprint = fingerprint(der),
    )
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A device's system, for the one right step to trust the house.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum System {
    /// iPhone, iPad and Mac: a configuration profile.
    Apple,
    /// Android: the certificate, installed from Settings.
    Android,
    /// Windows: the certificate, or `paapeos trust install`.
    Windows,
    /// Linux: `paapeos trust install`.
    Linux,
}

impl System {
    /// Every system, in the order the page lists them.
    pub const ALL: [System; 4] = [
        System::Apple,
        System::Android,
        System::Windows,
        System::Linux,
    ];

    /// Its name in the API and the screens.
    #[must_use]
    pub fn slug(self) -> &'static str {
        match self {
            System::Apple => "apple",
            System::Android => "android",
            System::Windows => "windows",
            System::Linux => "linux",
        }
    }

    /// The system of `slug`.
    #[must_use]
    pub fn from_slug(slug: &str) -> Option<System> {
        System::ALL.into_iter().find(|s| s.slug() == slug)
    }

    /// The system a browser's `User-Agent` names, when it names one.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::exposure::certs::System;
    ///
    /// let phone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)";
    /// assert_eq!(System::from_user_agent(phone), Some(System::Apple));
    /// let android = "Mozilla/5.0 (Linux; Android 15; Pixel)";
    /// assert_eq!(System::from_user_agent(android), Some(System::Android));
    /// assert_eq!(System::from_user_agent("curl/8"), None);
    /// ```
    #[must_use]
    pub fn from_user_agent(agent: &str) -> Option<System> {
        let agent = agent.to_ascii_lowercase();
        if agent.contains("android") {
            Some(System::Android)
        } else if ["iphone", "ipad", "macintosh", "mac os x"]
            .iter()
            .any(|w| agent.contains(w))
        {
            Some(System::Apple)
        } else if agent.contains("windows") {
            Some(System::Windows)
        } else if agent.contains("linux") || agent.contains("x11") {
            Some(System::Linux)
        } else {
            None
        }
    }
}

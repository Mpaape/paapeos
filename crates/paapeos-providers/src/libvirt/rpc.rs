//! The part of libvirt's remote protocol the adapter needs (ADR 57), as
//! `src/remote/remote_protocol.x` and `src/rpc/virnetprotocol.x` of its
//! source define it: nine procedures, none of which changes anything.
//!
//! A message is, in big endian: its length (these four bytes included),
//! program, version, procedure, type, serial, status, then a body in XDR.
//! Nothing here has a time limit of its own: the caller puts one around a
//! whole reading.

use crate::comms::roots;
use crate::http::HttpSettings;
use libvirt_xdr::opaque::FixedOpaque16;
use paapeos_core::ports::{ProviderError, ProviderResult};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::{rustls, TlsConnector};
use url::{Host, Url};

/// The longest message read: a list of the 16384 virtual machines the
/// protocol allows fits.
pub(super) const MAX_MESSAGE: usize = 4 << 20;
/// The length word and the six words of the header.
const HEADER: usize = 28;
/// `REMOTE_PROGRAM` and `REMOTE_PROTOCOL_VERSION`.
const PROGRAM: u32 = 0x2000_8086;
const VERSION: u32 = 1;
/// Message types.
const CALL: u32 = 0;
const REPLY: u32 = 1;
/// Statuses.
const OK: u32 = 0;
const ERROR: u32 = 1;
/// The port libvirt listens on for TLS.
const TLS_PORT: u16 = 16514;
/// `VIR_CONNECT_RO`: the connection can change nothing.
const READ_ONLY: u32 = 1;

/// The procedures called, with their numbers in the protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub(super) enum Procedure {
    ConnectOpen = 1,
    ConnectClose = 2,
    NodeGetInfo = 6,
    ConnectGetHostname = 59,
    AuthList = 66,
    AuthPolkit = 70,
    ConnectGetLibVersion = 157,
    DomainGetState = 212,
    ConnectListAllDomains = 273,
}

/// `remote_connect_open_args`.
#[derive(Serialize, Deserialize)]
pub(super) struct OpenArgs {
    pub(super) name: Option<String>,
    pub(super) flags: u32,
}

/// `remote_node_get_info_ret`. In XDR a `char` takes four bytes, so the
/// model takes 128.
#[derive(Serialize, Deserialize)]
pub(super) struct NodeInfo {
    pub(super) model: [i8; 32],
    /// In KiB.
    pub(super) memory: u64,
    pub(super) cpus: i32,
    pub(super) mhz: i32,
    pub(super) nodes: i32,
    pub(super) sockets: i32,
    pub(super) cores: i32,
    pub(super) threads: i32,
}

/// `remote_connect_list_all_domains_args`: with no flag, every domain,
/// running or not.
#[derive(Serialize, Deserialize)]
pub(super) struct ListArgs {
    pub(super) need_results: i32,
    pub(super) flags: u32,
}

/// `remote_nonnull_domain`: what libvirt calls a virtual machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Domain {
    pub(super) name: String,
    pub(super) uuid: FixedOpaque16,
    pub(super) id: i32,
}

/// `remote_connect_list_all_domains_ret`.
#[derive(Serialize, Deserialize)]
pub(super) struct ListAnswer {
    pub(super) domains: Vec<Domain>,
    pub(super) count: u32,
}

/// `remote_domain_get_state_args`.
#[derive(Serialize, Deserialize)]
pub(super) struct StateArgs {
    pub(super) domain: Domain,
    pub(super) flags: u32,
}

/// `remote_domain_get_state_ret`.
#[derive(Serialize, Deserialize)]
pub(super) struct StateAnswer {
    pub(super) state: i32,
    pub(super) reason: i32,
}

/// The first field of `remote_error`. The rest, its message included, is not
/// read: it can name paths of the host, and whoever sees the section reads
/// our sentence.
#[derive(Serialize, Deserialize)]
struct Failure {
    code: i32,
}

/// One whole message.
pub(super) fn message(
    procedure: u32,
    kind: u32,
    serial: u32,
    status: u32,
    body: &[u8],
) -> ProviderResult<Vec<u8>> {
    let length = HEADER + body.len();
    let word = u32::try_from(length)
        .ok()
        .filter(|_| length <= MAX_MESSAGE)
        .ok_or_else(|| ProviderError::Invalid("libvirt: the request is too long".into()))?;
    let mut bytes = Vec::with_capacity(length);
    for word in [word, PROGRAM, VERSION, procedure, kind, serial, status] {
        bytes.extend_from_slice(&word.to_be_bytes());
    }
    bytes.extend_from_slice(body);
    Ok(bytes)
}

/// Anything a connection runs over: a Unix socket, or TLS over TCP.
pub(super) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Where the daemon answers.
pub(super) enum Endpoint {
    /// Its read-only socket on this machine.
    #[cfg(unix)]
    Socket(PathBuf),
    /// TLS with a client certificate, from anywhere.
    Tls(TlsEndpoint),
    /// Plain TCP, for the tests of the protocol alone.
    #[cfg(test)]
    Plain(std::net::SocketAddr),
}

/// Where the daemon answers over TLS, and the files that identify paapeOS
/// there. They are read at each connection, so a renewed one needs no
/// restart.
pub(super) struct TlsEndpoint {
    host: String,
    port: u16,
    ca_file: Option<PathBuf>,
    cert_file: PathBuf,
    key_file: PathBuf,
    http: HttpSettings,
}

impl TlsEndpoint {
    pub(super) fn new(
        url: &str,
        ca_file: Option<PathBuf>,
        cert_file: PathBuf,
        key_file: PathBuf,
        http: &HttpSettings,
    ) -> Result<TlsEndpoint, String> {
        let parsed = Url::parse(url).map_err(|error| format!("invalid url: {error}"))?;
        let bare = matches!(parsed.path(), "" | "/")
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none();
        if parsed.scheme() != "tls" || !bare {
            return Err(
                "url must be tls://host[:port]; options.uri says which connection to open"
                    .to_string(),
            );
        }
        let host = match parsed.host() {
            Some(Host::Domain(name)) if !name.is_empty() => name.to_string(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            _ => return Err("url has no host".to_string()),
        };
        ServerName::try_from(host.as_str())
            .map_err(|_| "the host in url is not a name or an address".to_string())?;
        Ok(TlsEndpoint {
            host,
            port: parsed.port().unwrap_or(TLS_PORT),
            ca_file,
            cert_file,
            key_file,
            http: http.clone(),
        })
    }

    /// The TLS settings, from the files as they are now. An error never
    /// names a file: the sentence reaches whoever sees the section.
    fn config(&self) -> Result<rustls::ClientConfig, String> {
        let roots = roots(&self.http, self.ca_file.as_deref())
            .map_err(|_| "cannot read the authorities to trust (ca_file, extra_ca_files)")?;
        let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(&self.cert_file)
            .and_then(Iterator::collect)
            .map_err(|_| "cannot read the client certificate (cert_file)")?;
        let key = PrivateKeyDer::from_pem_file(&self.key_file)
            .map_err(|_| "cannot read the client key (key_file)")?;
        // ring, as the HTTP client and the SMTP channel use.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| format!("TLS: {error}"))?
            .with_root_certificates(roots)
            .with_client_auth_cert(chain, key)
            .map_err(|error| format!("the client certificate cannot be used: {error}"))
    }

    async fn connect(&self) -> ProviderResult<Box<dyn Io>> {
        let config = self
            .config()
            .map_err(|error| ProviderError::Invalid(format!("libvirt: {error}")))?;
        let name = ServerName::try_from(self.host.clone())
            .map_err(|_| ProviderError::Invalid("libvirt: the host name is not valid".into()))?;
        let tcp = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(broken)?;
        let mut tls = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(broken)?;
        // The server judges our certificate after the handshake: one byte of
        // value 1 says it is accepted; otherwise it closes the connection.
        match tls.read_u8().await {
            Ok(1) => Ok(Box::new(tls)),
            Ok(_) => Err(unreadable("the greeting")),
            Err(_) => Err(ProviderError::Unauthorized(
                "libvirt: the server did not accept the client certificate".into(),
            )),
        }
    }
}

impl Endpoint {
    /// The address, as a machine's.
    pub(super) fn address(&self) -> String {
        match self {
            #[cfg(unix)]
            Endpoint::Socket(path) => path.display().to_string(),
            Endpoint::Tls(tls) if tls.host.contains(':') => format!("[{}]:{}", tls.host, tls.port),
            Endpoint::Tls(tls) => format!("{}:{}", tls.host, tls.port),
            #[cfg(test)]
            Endpoint::Plain(address) => address.to_string(),
        }
    }

    async fn connect(&self) -> ProviderResult<Box<dyn Io>> {
        match self {
            #[cfg(unix)]
            Endpoint::Socket(path) => Ok(Box::new(
                tokio::net::UnixStream::connect(path)
                    .await
                    .map_err(broken)?,
            )),
            Endpoint::Tls(tls) => tls.connect().await,
            #[cfg(test)]
            Endpoint::Plain(address) => {
                Ok(Box::new(TcpStream::connect(address).await.map_err(broken)?))
            }
        }
    }
}

/// An open, read-only connection.
pub(super) struct Session {
    io: Box<dyn Io>,
    /// Requests sent, which numbers the next one.
    sent: u32,
}

impl Session {
    /// Connects, signs in and opens `uri` for reading only.
    pub(super) async fn open(endpoint: &Endpoint, uri: &str) -> ProviderResult<Session> {
        let mut session = Session {
            io: endpoint.connect().await?,
            sent: 0,
        };
        session.sign_in().await?;
        let args = OpenArgs {
            name: Some(uri.to_string()),
            flags: READ_ONLY,
        };
        session.call::<()>(Procedure::ConnectOpen, &args).await?;
        Ok(session)
    }

    /// Settles who paapeOS is, by the first way the server names, as
    /// libvirt's own client does.
    async fn sign_in(&mut self) -> ProviderResult<()> {
        let ways: Vec<i32> = self.call(Procedure::AuthList, &()).await?;
        match ways.first() {
            None | Some(0) => Ok(()),
            // The daemon asks polkit about the process at our end of the
            // socket; the answer is a number its own client ignores too.
            Some(2) => self
                .call::<i32>(Procedure::AuthPolkit, &())
                .await
                .map(|_| ()),
            Some(1) => Err(ProviderError::Unsupported(
                "libvirt: the server asks for a SASL sign-in, which is not supported; use the read-only socket or TLS with a client certificate"
                    .into(),
            )),
            Some(_) => Err(ProviderError::Unsupported(
                "libvirt: the server asks for a kind of sign-in that is not known".into(),
            )),
        }
    }

    /// Calls `procedure` and reads its answer. Requests go one at a time, so
    /// the next message is the answer or the connection is of no use.
    pub(super) async fn call<R: DeserializeOwned>(
        &mut self,
        procedure: Procedure,
        args: &impl Serialize,
    ) -> ProviderResult<R> {
        self.sent += 1;
        let number = procedure as u32;
        let body = libvirt_xdr::to_bytes(args)
            .map_err(|error| ProviderError::Invalid(format!("libvirt: {error}")))?;
        let request = message(number, CALL, self.sent, OK, &body)?;
        self.io.write_all(&request).await.map_err(broken)?;
        self.io.flush().await.map_err(broken)?;

        let length = self.io.read_u32().await.map_err(broken)? as usize;
        if length > MAX_MESSAGE {
            return Err(ProviderError::Invalid(format!(
                "libvirt: the answer is longer than {MAX_MESSAGE} bytes"
            )));
        }
        if length < HEADER {
            return Err(unreadable("the length of a message"));
        }
        let mut header = [0_u32; 6];
        for word in &mut header {
            *word = self.io.read_u32().await.map_err(broken)?;
        }
        let mut body = vec![0; length - HEADER];
        self.io.read_exact(&mut body).await.map_err(broken)?;

        let [program, version, answered, kind, serial, status] = header;
        if [program, version, answered, kind, serial]
            != [PROGRAM, VERSION, number, REPLY, self.sent]
        {
            return Err(unreadable("a message that answers nothing asked"));
        }
        match status {
            OK => libvirt_xdr::from_bytes(&body)
                .map_err(|_| unreadable(&format!("the answer to {procedure:?}"))),
            ERROR => Err(match libvirt_xdr::from_bytes::<Failure>(&body) {
                Ok(failure) => failed(procedure, failure.code),
                Err(_) => unreadable("an error"),
            }),
            _ => Err(unreadable("the status of a message")),
        }
    }

    /// Says goodbye; the reading is complete whether or not it is heard.
    pub(super) async fn close(mut self) {
        let _ = self.call::<()>(Procedure::ConnectClose, &()).await;
        let _ = self.io.shutdown().await;
    }
}

fn broken(error: std::io::Error) -> ProviderError {
    ProviderError::Unreachable(format!("libvirt: connection failed: {error}"))
}

fn unreadable(what: &str) -> ProviderError {
    ProviderError::Invalid(format!("libvirt: cannot read {what}"))
}

/// The error the server answered with, by its `virErrorNumber`.
fn failed(procedure: Procedure, code: i32) -> ProviderError {
    match code {
        // VIR_ERR_NO_DOMAIN.
        42 => ProviderError::NotFound("libvirt: the virtual machine is gone".into()),
        // OPERATION_DENIED, AUTH_FAILED, AUTH_CANCELLED, ACCESS_DENIED and
        // AUTH_UNAVAILABLE.
        29 | 45 | 79 | 88 | 94 => ProviderError::Unauthorized(format!(
            "libvirt: the server refused {procedure:?} (error {code})"
        )),
        _ => ProviderError::Unreachable(format!("libvirt: {procedure:?} failed (error {code})")),
    }
}

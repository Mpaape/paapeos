//! Worker-only bindings. No access to browser cookies or persistent storage.
use crate::film::{Dial, Film};
use crate::http;
use rustls::{CipherSuite, ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use rustls_pki_types::{pem::PemObject, CertificateDer, ServerName};
use serde::Deserialize;
use std::io::{self, Read, Write};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch)]
    fn listenLocal() -> Result<i32, JsValue>;
    #[wasm_bindgen(catch)]
    fn localPort(fd: i32) -> Result<u16, JsValue>;
    #[wasm_bindgen(catch)]
    fn acceptLocal(fd: i32) -> Result<i32, JsValue>;
    #[wasm_bindgen(catch)]
    fn anotherWaits(fd: i32) -> Result<bool, JsValue>;
    #[wasm_bindgen(catch)]
    fn takesMore(fd: i32, ms: i32) -> Result<bool, JsValue>;
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn recv(fd: i32, buf: &mut [u8], flags: i32) -> Result<i32, JsValue>;
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn send(fd: i32, buf: &[u8], flags: i32) -> Result<i32, JsValue>;
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn close(fd: i32) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    fn connectServer(name: &str, port: u16) -> Result<i32, JsValue>;
}

/// How often a player that takes nothing is looked at, in milliseconds, and
/// how many times before its connection is given up: a paused film is asked
/// for again from where it was.
const LOOK_MS: i32 = 100;
const LOOKS: u32 = 100;

/// How much is taken from the network at once. The TLS library asks for 4 KB
/// at a time, and a call out of WebAssembly costs a television as much as
/// copying far more: a film of 80 Mbit/s came too slowly for that alone.
const INBOX: usize = 256 * 1024;

/// A socket, closed when it goes, and read in large pieces.
struct Tcp {
    fd: i32,
    inbox: Vec<u8>,
    from: usize,
    to: usize,
}

impl Tcp {
    fn new(fd: i32) -> Tcp {
        Tcp {
            fd,
            inbox: Vec::new(),
            from: 0,
            to: 0,
        }
    }
}

fn size(result: Result<i32, JsValue>) -> io::Result<usize> {
    let n = result.map_err(|_| io::Error::other("TCP socket error"))?;
    n.try_into()
        .map_err(|_| io::Error::other("TCP socket count"))
}

impl Read for Tcp {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.from == self.to {
            self.inbox.resize(INBOX, 0);
            self.from = 0;
            self.to = size(recv(self.fd, &mut self.inbox, 0))?;
        }
        let read = buf.len().min(self.to - self.from);
        buf[..read].copy_from_slice(&self.inbox[self.from..self.from + read]);
        self.from += read;
        Ok(read)
    }
}

impl Write for Tcp {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        size(send(self.fd, buf, 0))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

fn chacha(suite: CipherSuite) -> bool {
    matches!(
        suite,
        CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256
            | CipherSuite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256
    )
}

#[derive(Deserialize)]
struct Server {
    origin: String,
    host: String,
    port: u16,
    ca: Option<String>,
}

impl Server {
    /// The server of the package's settings. A package made for none has the
    /// one `url` names, trusted by the public authorities alone.
    fn of(settings: &str, url: &str) -> Result<Server, JsError> {
        if let Some(server) = serde_json::from_str(settings)? {
            return Ok(server);
        }
        let (origin, host, port) = http::server_of(url)?;
        Ok(Server {
            origin,
            host,
            port,
            ca: None,
        })
    }
}

impl Server {
    fn connect(&self) -> Result<StreamOwned<ClientConnection, Tcp>, JsError> {
        let mut roots = RootCertStore::empty();
        if let Some(ca) = &self.ca {
            roots.add(CertificateDer::from_pem_slice(ca.as_bytes())?)?;
        } else {
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        }
        // The ring backend targets wasm32-unknown-unknown. The default AWS-LC
        // provider with post-quantum support does not target this web runtime.
        #[allow(deprecated)]
        let mut provider = rustls::crypto::ring::default_provider();
        // WebAssembly has no instructions for AES: without them ChaCha20 is
        // several times faster, which is what a 3840x2160 film needs. A
        // server that weighs both sides follows the one that puts it first.
        provider
            .cipher_suites
            .sort_by_key(|suite| !chacha(suite.suite()));
        let config = ClientConfig::builder_with_provider(provider.into())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let conn = ClientConnection::new(config.into(), ServerName::try_from(self.host.clone())?)?;
        let fd = connectServer(&self.host, self.port)
            .map_err(|_| JsError::new("cannot reach TLS server"))?;
        Ok(StreamOwned::new(conn, Tcp::new(fd)))
    }
}

#[derive(Deserialize)]
struct Request<'a> {
    url: String,
    #[serde(default)]
    method: String,
    #[serde(default)]
    relay: bool,
    #[serde(default)]
    local: String,
    #[serde(default)]
    cookie: String,
    token: Option<String>,
    body: Option<String>,
    content_type: Option<&'a str>,
    #[serde(default)]
    language: Option<&'a str>,
}

/// Serve the signed origin only, or the one the page asks when the package is
/// for no server. Rejected redirects are returned as statuses.
///
/// # Errors
///
/// Returns a failure on a malformed request, an untrusted peer, an unavailable
/// socket, or a response outside the TV client's supported formats.
#[wasm_bindgen]
pub fn exchange(settings: &str, args: &str) -> Result<String, JsError> {
    let ask: Request<'_> = serde_json::from_str(args)?;
    let server = Server::of(settings, &ask.url)?;
    if ask.relay {
        return playback(server, ask);
    }
    let bytes = http::request(
        &server.origin,
        &ask.url,
        &ask.method,
        ask.token.as_deref(),
        ask.body.as_deref(),
        ask.content_type,
        ask.language,
    )?;
    let mut conn = server.connect()?;
    conn.write_all(&bytes)?;
    conn.flush()?;
    let answer = http::response(conn)?;
    Ok(serde_json::to_string(&answer)?)
}

impl Dial for Server {
    type Link = StreamOwned<ClientConnection, Tcp>;

    fn dial(&mut self) -> io::Result<Self::Link> {
        self.connect()
            .map_err(|_| io::Error::other("cannot reach TLS server"))
    }
}

/// Every how many quiet turns, of half a second, the connection to the
/// server is used so that it is not closed.
const KEEP_EVERY: u32 = 40;

fn playback(server: Server, ask: Request<'_>) -> Result<String, JsError> {
    use crate::relay;
    // Validate the ticket before opening a local socket.
    let request = relay::upstream(&server.origin, &ask.url, &ask.cookie)?;
    let mut film = Film::new(server, request);
    let error = |_| JsError::new("loopback unavailable");
    let listener = Tcp::new(listenLocal().map_err(error)?);
    let port = localPort(listener.fd).map_err(error)?;
    let mut quiet = 0;
    // One player owns this worker. The UI terminates it on stop, exit or
    // replacement. Polling lets the runtime interrupt an idle worker.
    loop {
        let fd = acceptLocal(listener.fd).map_err(error)?;
        if fd < 0 {
            // Nobody waits: the moment to leave the connection ready.
            film.drop_rest();
            quiet += 1;
            if quiet % KEEP_EVERY == 0 {
                film.keep();
            }
            continue;
        }
        quiet = 0;
        let mut client = Tcp::new(fd);
        let request = http::read_head(
            &mut std::io::BufReader::new(&mut client),
            relay::MAX_REQUEST,
        )
        .and_then(|head| relay::parse_request(&head, &ask.local, port));
        let Ok(request) = request else {
            let _ = client.write_all(
                b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            continue;
        };
        // A film is read in parts, and a player asks for the next one before
        // it closes the last: moving in a film, or only opening one, takes
        // several. The newest is the one it waits for.
        let player = client.fd;
        let ready = || {
            let failed = |_| io::Error::other("TCP socket error");
            for _ in 0..LOOKS {
                if anotherWaits(listener.fd).map_err(failed)? {
                    return Err(io::ErrorKind::ConnectionReset.into());
                }
                if takesMore(player, LOOK_MS).map_err(failed)? {
                    return Ok(());
                }
            }
            Err(io::ErrorKind::TimedOut.into())
        };
        let _ = film.serve(&request, client, ready);
    }
}

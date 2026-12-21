//! Worker-only bindings. No access to browser cookies or persistent storage.
use crate::http;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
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
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn recv(fd: i32, buf: &mut [u8], flags: i32) -> Result<i32, JsValue>;
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn send(fd: i32, buf: &[u8], flags: i32) -> Result<i32, JsValue>;
    #[wasm_bindgen(catch, js_namespace = ["tizentvwasm", "SocketsManager"])]
    fn close(fd: i32) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    fn connectServer(name: &str, port: u16) -> Result<i32, JsValue>;
}

struct Tcp(i32);

fn size(result: Result<i32, JsValue>) -> io::Result<usize> {
    let n = result.map_err(|_| io::Error::other("TCP socket error"))?;
    n.try_into()
        .map_err(|_| io::Error::other("TCP socket count"))
}

impl Read for Tcp {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        size(recv(self.0, buf, 0))
    }
}

impl Write for Tcp {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        size(send(self.0, buf, 0))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Tcp {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

#[derive(Deserialize)]
struct Server {
    origin: String,
    host: String,
    port: u16,
    ca: Option<String>,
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
        let provider = rustls::crypto::ring::default_provider();
        let config = ClientConfig::builder_with_provider(provider.into())
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let conn = ClientConnection::new(config.into(), ServerName::try_from(self.host.clone())?)?;
        let fd = connectServer(&self.host, self.port)
            .map_err(|_| JsError::new("cannot reach TLS server"))?;
        Ok(StreamOwned::new(conn, Tcp(fd)))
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
}

/// Serve the signed origin only. Rejected redirects are returned as statuses.
///
/// # Errors
///
/// Returns a failure on a malformed request, an untrusted peer, an unavailable
/// socket, or a response outside the TV client's supported formats.
#[wasm_bindgen]
pub fn exchange(settings: &str, args: &str) -> Result<String, JsError> {
    let server: Server = serde_json::from_str(settings)?;
    let ask: Request<'_> = serde_json::from_str(args)?;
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
    )?;
    let mut conn = server.connect()?;
    conn.write_all(&bytes)?;
    conn.flush()?;
    let answer = http::response(conn)?;
    Ok(serde_json::to_string(&answer)?)
}

fn playback(server: Server, ask: Request<'_>) -> Result<String, JsError> {
    use crate::relay;
    // Validate the ticket before opening a local socket.
    relay::RelayRequest {
        method: "HEAD".into(),
        range: None,
    }
    .upstream(&server.origin, &ask.url, &ask.cookie)?;
    let error = |_| JsError::new("loopback unavailable");
    let listener = Tcp(listenLocal().map_err(error)?);
    let port = localPort(listener.0).map_err(error)?;
    // One player owns this worker. The UI terminates it on stop, exit or
    // replacement. Polling lets the runtime interrupt an idle worker.
    loop {
        let fd = acceptLocal(listener.0).map_err(error)?;
        if fd < 0 {
            continue;
        }
        let mut client = Tcp(fd);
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
        let bytes = request.upstream(&server.origin, &ask.url, &ask.cookie)?;
        let Ok(mut tls) = server.connect() else {
            continue;
        };
        if tls.write_all(&bytes).is_err() || tls.flush().is_err() {
            continue;
        }
        // A seek closes the previous range. Discard just this connection.
        let _ = http::stream(tls, client, request.method == "HEAD");
    }
}

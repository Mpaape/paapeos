//! E-mail through an SMTP server (RFC 5321), in pure Rust over rustls.
//!
//! [`prepare`](Channel::prepare) does the whole conversation up to the
//! mail's data: connect, TLS (implicit, or `STARTTLS` that is required and
//! never skipped), `EHLO`, authentication, `MAIL FROM`, `RCPT TO`, `DATA`
//! and the data itself. [`commit`](PreparedDelivery::commit) only sends the
//! final dot and reads the answer. A server that does not answer that dot
//! may or may not have taken the mail, so that outcome is
//! [`Reason::Interrupted`], which the use case keeps as uncertain instead
//! of sending again.
//!
//! The server is not trusted: every line it sends is bounded, every reply
//! has a bounded number of lines, every read has a time limit and the
//! whole conversation a deadline, bytes sent after the answer to
//! `STARTTLS` (an injection) end the conversation, and what it says is
//! kept only as a clipped, cleaned detail.

use super::{roots, Secret};
use crate::http::HttpSettings;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use paapeos_core::async_trait;
use paapeos_core::comms::{validate_address, AddressKind, Envelope, Outcome, Reason};
use paapeos_core::model::time;
use paapeos_core::ports::{Channel, PreparedDelivery};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The longest line a server may send, in bytes (RFC 5321 says 512).
const LINE_MAX: usize = 2048;
/// The most lines of one reply.
const REPLY_LINES_MAX: usize = 64;
/// The longest wait for `QUIT` to be answered.
const QUIT_WAIT: Duration = Duration::from_secs(2);

/// How the connection is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    /// Plain at first, then `STARTTLS`, which the server must offer (port
    /// 587 by default).
    Starttls,
    /// TLS from the first byte (port 465 by default).
    Implicit,
    /// No TLS at all (port 25 by default). Only without credentials: a
    /// password is never sent in clear.
    None,
}

fn starttls() -> TlsMode {
    TlsMode::Starttls
}

fn thirty() -> u64 {
    30
}

/// `[comms.channels.<name>]` with `adapter = "smtp"`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SmtpOptions {
    host: String,
    port: Option<u16>,
    #[serde(default = "starttls")]
    tls: TlsMode,
    from: String,
    from_name: Option<String>,
    username: Option<String>,
    password_file: Option<PathBuf>,
    helo_name: Option<String>,
    #[serde(default = "thirty")]
    timeout_seconds: u64,
    ca_file: Option<PathBuf>,
}

/// The SMTP channel.
pub struct SmtpChannel {
    host: String,
    port: u16,
    tls: TlsMode,
    from: String,
    from_name: Option<String>,
    auth: Option<(String, Secret)>,
    helo: String,
    timeout: Duration,
    tls_config: Arc<rustls::ClientConfig>,
}

impl std::fmt::Debug for SmtpChannel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpChannel")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("from", &self.from)
            .finish_non_exhaustive()
    }
}

fn plain_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 253
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':'))
}

impl SmtpChannel {
    /// Builds the channel `name` from its options, reading the password
    /// file now.
    pub(crate) fn new(
        name: &str,
        options: SmtpOptions,
        http: &HttpSettings,
    ) -> Result<SmtpChannel, String> {
        let at = |text: String| format!("[comms.channels.{name}] {text}");
        if !plain_name(&options.host) {
            return Err(at(format!(
                "host \"{}\" is not a host name or an address",
                options.host.escape_default()
            )));
        }
        validate_address(&options.from).map_err(|error| at(format!("from: {error}")))?;
        if let Some(display) = &options.from_name {
            if display.is_empty()
                || display.chars().count() > 100
                || display.chars().any(char::is_control)
            {
                return Err(at(
                    "from_name must be one line of at most 100 characters".to_string()
                ));
            }
        }
        let auth = match (&options.username, &options.password_file) {
            (Some(user), Some(file)) => {
                if user.is_empty() || user.chars().any(char::is_control) {
                    return Err(at("username must be one line".to_string()));
                }
                let secret = Secret::from_file(file)
                    .map_err(|error| at(format!("password_file: {error}")))?;
                Some((user.clone(), secret))
            }
            (None, None) => None,
            _ => return Err(at("username and password_file go together".to_string())),
        };
        if auth.is_some() && options.tls == TlsMode::None {
            return Err(at(
                "tls = \"none\" with a username would send the password in clear; use starttls or implicit".to_string(),
            ));
        }
        let helo = match &options.helo_name {
            Some(helo) if plain_name(helo) => helo.clone(),
            Some(helo) => {
                return Err(at(format!(
                    "helo_name \"{}\" is not a host name",
                    helo.escape_default()
                )))
            }
            None => options
                .from
                .rsplit_once('@')
                .map_or("localhost", |(_, domain)| domain)
                .to_string(),
        };
        if options.timeout_seconds == 0 || options.timeout_seconds > 600 {
            return Err(at("timeout_seconds must be between 1 and 600".to_string()));
        }
        let roots = roots(http, options.ca_file.as_deref()).map_err(at)?;
        // ring, the provider the HTTP client already uses: rustls marks it
        // deprecated for lacking post-quantum key exchange, and the other
        // provider (aws-lc) would add a C toolchain to every build.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls_config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| at(format!("TLS: {error}")))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let port = options.port.unwrap_or(match options.tls {
            TlsMode::Starttls => 587,
            TlsMode::Implicit => 465,
            TlsMode::None => 25,
        });
        Ok(SmtpChannel {
            host: options.host,
            port,
            tls: options.tls,
            from: options.from,
            from_name: options.from_name,
            auth,
            helo,
            timeout: Duration::from_secs(options.timeout_seconds),
            tls_config: Arc::new(tls_config),
        })
    }
}

/// Anything the conversation runs over: TCP, or TLS over TCP.
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// Why the conversation stopped, before it is turned into an outcome.
#[derive(Debug)]
enum Stop {
    /// Reading or writing failed.
    Io(String),
    /// A read or the whole conversation took too long.
    Timeout,
    /// The server did not speak SMTP.
    Protocol(String),
    /// TLS could not be set up.
    Tls(String),
    /// The server answered with an unexpected code.
    Reply(u16, String),
    /// paapeOS refuses to go on.
    Refused(Reason, String),
}

/// One reply: its code and its text, lines joined.
struct Reply {
    code: u16,
    text: String,
    lines: Vec<String>,
}

/// An SMTP conversation.
struct Conversation {
    io: Box<dyn Io>,
    buffer: Vec<u8>,
    timeout: Duration,
}

impl Conversation {
    async fn line(&mut self) -> Result<String, Stop> {
        loop {
            if let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let raw: Vec<u8> = self.buffer.drain(..=end).collect();
                let text = String::from_utf8_lossy(&raw);
                return Ok(text.trim_end_matches(['\r', '\n']).to_string());
            }
            if self.buffer.len() > LINE_MAX {
                return Err(Stop::Protocol(format!(
                    "the server sent a line longer than {LINE_MAX} bytes"
                )));
            }
            let mut chunk = [0u8; 1024];
            let read = tokio::time::timeout(self.timeout, self.io.read(&mut chunk))
                .await
                .map_err(|_| Stop::Timeout)?
                .map_err(|error| Stop::Io(error.to_string()))?;
            if read == 0 {
                return Err(Stop::Io("the server closed the connection".to_string()));
            }
            self.buffer.extend_from_slice(&chunk[..read]);
        }
    }

    async fn reply(&mut self) -> Result<Reply, Stop> {
        let mut lines = Vec::new();
        let mut code = None;
        loop {
            if lines.len() >= REPLY_LINES_MAX {
                return Err(Stop::Protocol(format!(
                    "the server sent a reply of more than {REPLY_LINES_MAX} lines"
                )));
            }
            let line = self.line().await?;
            let bytes = line.as_bytes();
            let number = line
                .get(..3)
                .filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|digits| digits.parse::<u16>().ok())
                .filter(|number| (200..600).contains(number))
                .ok_or_else(|| {
                    Stop::Protocol(format!("the server sent \"{line}\", not a reply"))
                })?;
            if code.is_some_and(|code| code != number) {
                return Err(Stop::Protocol(
                    "the lines of one reply had different codes".to_string(),
                ));
            }
            code = Some(number);
            let last = match bytes.get(3) {
                None | Some(b' ') => true,
                Some(b'-') => false,
                Some(_) => {
                    return Err(Stop::Protocol(format!(
                        "the server sent \"{line}\", not a reply"
                    )))
                }
            };
            lines.push(line.get(4..).unwrap_or_default().to_string());
            if last {
                let code = number;
                return Ok(Reply {
                    code,
                    text: format!("{code} {}", lines.join(" ")),
                    lines,
                });
            }
        }
    }

    async fn send(&mut self, data: &[u8]) -> Result<(), Stop> {
        tokio::time::timeout(self.timeout, async {
            self.io.write_all(data).await?;
            self.io.flush().await
        })
        .await
        .map_err(|_| Stop::Timeout)?
        .map_err(|error| Stop::Io(error.to_string()))
    }

    /// Sends a command and expects one of `codes`.
    async fn command(&mut self, line: &str, codes: &[u16]) -> Result<Reply, Stop> {
        self.send(format!("{line}\r\n").as_bytes()).await?;
        self.expect(codes).await
    }

    async fn expect(&mut self, codes: &[u16]) -> Result<Reply, Stop> {
        let reply = self.reply().await?;
        if codes.contains(&reply.code) {
            Ok(reply)
        } else {
            Err(Stop::Reply(reply.code, reply.text))
        }
    }
}

/// What the server offers after `EHLO`.
struct Offers {
    starttls: bool,
    plain: bool,
    login: bool,
}

fn offers(reply: &Reply) -> Offers {
    let mut found = Offers {
        starttls: false,
        plain: false,
        login: false,
    };
    for line in reply.lines.iter().skip(1) {
        let upper = line.to_ascii_uppercase();
        let mut words = upper.split_whitespace();
        match words.next() {
            Some("STARTTLS") => found.starttls = true,
            Some("AUTH") => {
                for mechanism in words {
                    found.plain |= mechanism == "PLAIN";
                    found.login |= mechanism == "LOGIN";
                }
            }
            _ => {}
        }
    }
    found
}

/// Which step a reply answered, to name the reason of a refusal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Greeting,
    Hello,
    Tls,
    Auth,
    Sender,
    Recipient,
    Data,
}

fn outcome(step: Step, stop: Stop) -> Outcome {
    match stop {
        Stop::Io(detail) => Outcome::deferred(Reason::Unreachable, detail),
        Stop::Timeout => Outcome::deferred(Reason::Timeout, "the server took too long"),
        Stop::Protocol(detail) => Outcome::deferred(Reason::Protocol, detail),
        Stop::Tls(detail) => Outcome::deferred(Reason::Tls, detail),
        Stop::Refused(reason, detail) => Outcome::failed(reason, detail),
        Stop::Reply(code, text) => {
            let reason = match step {
                Step::Auth => Reason::Auth,
                Step::Recipient => Reason::RecipientRejected,
                Step::Tls => Reason::Tls,
                _ if code == 421 || code == 450 || code == 451 || code == 452 => Reason::Throttled,
                _ => Reason::Rejected,
            };
            if (400..500).contains(&code) {
                Outcome::deferred(reason, text)
            } else if (500..600).contains(&code) {
                Outcome::failed(reason, text)
            } else {
                Outcome::deferred(Reason::Protocol, format!("unexpected reply: {text}"))
            }
        }
    }
}

/// The data of a mail, dot-stuffed (RFC 5321 4.5.2), without the final
/// dot.
fn stuffed(mail: &str) -> String {
    let mut out = String::with_capacity(mail.len() + 16);
    for line in mail.split_inclusive("\r\n") {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
    }
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out
}

impl SmtpChannel {
    async fn connect(&self) -> Result<Box<dyn Io>, (Step, Stop)> {
        let tcp = tokio::time::timeout(
            self.timeout,
            tokio::net::TcpStream::connect((self.host.as_str(), self.port)),
        )
        .await
        .map_err(|_| (Step::Greeting, Stop::Timeout))?
        .map_err(|error| {
            (
                Step::Greeting,
                Stop::Io(format!("{}:{}: {error}", self.host, self.port)),
            )
        })?;
        if self.tls == TlsMode::Implicit {
            return self
                .wrap(Box::new(tcp))
                .await
                .map_err(|stop| (Step::Tls, stop));
        }
        Ok(Box::new(tcp))
    }

    async fn wrap(&self, io: Box<dyn Io>) -> Result<Box<dyn Io>, Stop> {
        let name = rustls_pki_types::ServerName::try_from(self.host.clone())
            .map_err(|error| Stop::Tls(format!("{}: {error}", self.host)))?;
        let connector = tokio_rustls::TlsConnector::from(self.tls_config.clone());
        let stream = tokio::time::timeout(self.timeout, connector.connect(name, io))
            .await
            .map_err(|_| Stop::Timeout)?
            .map_err(|error| Stop::Tls(error.to_string()))?;
        Ok(Box::new(stream))
    }

    /// The conversation up to the last line of data.
    async fn converse(&self, envelope: &Envelope) -> Result<Conversation, (Step, Stop)> {
        let io = self.connect().await?;
        let mut talk = Conversation {
            io,
            buffer: Vec::new(),
            timeout: self.timeout,
        };
        let step = |step| move |stop| (step, stop);
        talk.expect(&[220]).await.map_err(step(Step::Greeting))?;
        let hello = format!("EHLO {}", self.helo);
        let mut offered = offers(
            &talk
                .command(&hello, &[250])
                .await
                .map_err(step(Step::Hello))?,
        );
        if self.tls == TlsMode::Starttls {
            if !offered.starttls {
                return Err((
                    Step::Tls,
                    Stop::Refused(
                        Reason::Tls,
                        "the server does not offer STARTTLS, and this channel never sends in clear"
                            .to_string(),
                    ),
                ));
            }
            talk.command("STARTTLS", &[220])
                .await
                .map_err(step(Step::Tls))?;
            if !talk.buffer.is_empty() {
                return Err((
                    Step::Tls,
                    Stop::Protocol(
                        "the server sent data after agreeing to STARTTLS (an injection)"
                            .to_string(),
                    ),
                ));
            }
            let Conversation { io, timeout, .. } = talk;
            let io = self.wrap(io).await.map_err(step(Step::Tls))?;
            talk = Conversation {
                io,
                buffer: Vec::new(),
                timeout,
            };
            offered = offers(
                &talk
                    .command(&hello, &[250])
                    .await
                    .map_err(step(Step::Hello))?,
            );
        }
        if let Some((user, secret)) = &self.auth {
            if offered.plain {
                let token = STANDARD.encode(format!("\0{user}\0{}", secret.expose()));
                talk.command(&format!("AUTH PLAIN {token}"), &[235])
                    .await
                    .map_err(step(Step::Auth))?;
            } else if offered.login {
                talk.command("AUTH LOGIN", &[334])
                    .await
                    .map_err(step(Step::Auth))?;
                talk.command(&STANDARD.encode(user), &[334])
                    .await
                    .map_err(step(Step::Auth))?;
                talk.command(&STANDARD.encode(secret.expose()), &[235])
                    .await
                    .map_err(step(Step::Auth))?;
            } else {
                return Err((
                    Step::Auth,
                    Stop::Refused(
                        Reason::Auth,
                        "the server offers neither AUTH PLAIN nor AUTH LOGIN".to_string(),
                    ),
                ));
            }
        }
        talk.command(&format!("MAIL FROM:<{}>", self.from), &[250])
            .await
            .map_err(step(Step::Sender))?;
        talk.command(&format!("RCPT TO:<{}>", envelope.address), &[250, 251])
            .await
            .map_err(step(Step::Recipient))?;
        talk.command("DATA", &[354])
            .await
            .map_err(step(Step::Data))?;
        let mail = super::mail(
            envelope,
            &self.from,
            self.from_name.as_deref(),
            time::now_unix(),
        );
        talk.send(stuffed(&mail).as_bytes())
            .await
            .map_err(step(Step::Data))?;
        Ok(talk)
    }
}

/// A mail whose data is sent, waiting for its final dot.
struct ReadyMail {
    talk: Conversation,
}

#[async_trait]
impl PreparedDelivery for ReadyMail {
    async fn commit(mut self: Box<Self>) -> Outcome {
        let maybe = |detail: String| {
            Outcome::deferred(
                Reason::Interrupted,
                format!("{detail}; the server may have taken the mail"),
            )
        };
        if let Err(stop) = self.talk.send(b".\r\n").await {
            return maybe(format!("sending the end of the data failed ({stop:?})"));
        }
        // A deadline for the whole answer, as for the conversation before
        // it, so a server that drips its answer cannot hold the worker.
        let deadline = self.talk.timeout.saturating_mul(4);
        let answer = tokio::time::timeout(deadline, self.talk.reply())
            .await
            .unwrap_or(Err(Stop::Timeout));
        let outcome = match answer {
            Ok(reply) if reply.code == 250 => Outcome::delivered(reply.text),
            Ok(reply) => outcome(Step::Data, Stop::Reply(reply.code, reply.text)),
            Err(Stop::Timeout) => {
                maybe("the server did not answer the end of the data".to_string())
            }
            Err(stop) => maybe(format!(
                "the answer to the end of the data was lost ({stop:?})"
            )),
        };
        let _ = tokio::time::timeout(QUIT_WAIT, async {
            if self.talk.send(b"QUIT\r\n").await.is_ok() {
                let _ = self.talk.reply().await;
            }
        })
        .await;
        outcome
    }
}

#[async_trait]
impl Channel for SmtpChannel {
    fn adapter(&self) -> &'static str {
        "smtp"
    }

    fn address_kind(&self) -> AddressKind {
        AddressKind::Email
    }

    fn target(&self) -> String {
        let tls = match self.tls {
            TlsMode::Starttls => "starttls",
            TlsMode::Implicit => "tls",
            TlsMode::None => "plain",
        };
        format!("smtp {}:{} ({tls})", self.host, self.port)
    }

    async fn prepare(&self, envelope: &Envelope) -> Result<Box<dyn PreparedDelivery>, Outcome> {
        if let Err(error) = validate_address(&envelope.address) {
            return Err(Outcome::failed(Reason::Policy, error.to_string()));
        }
        // A deadline for the whole conversation, so a server that answers
        // just in time, byte by byte, cannot hold a delivery forever.
        let deadline = self.timeout.saturating_mul(4);
        match tokio::time::timeout(deadline, self.converse(envelope)).await {
            Err(_) => Err(Outcome::deferred(
                Reason::Timeout,
                "the conversation took too long",
            )),
            Ok(Err((step, stop))) => Err(outcome(step, stop)),
            Ok(Ok(talk)) => Ok(Box::new(ReadyMail { talk })),
        }
    }
}

#[cfg(test)]
mod tests;

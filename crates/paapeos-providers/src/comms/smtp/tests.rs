//! The SMTP channel against local servers: a well-behaved one (plain,
//! STARTTLS, implicit TLS, authentication) and hostile ones that lie,
//! stall, flood or inject.

use super::*;
use paapeos_core::comms::{DeliveryId, Message, MessageId, MessageKind, Priority, Recipient};
use std::sync::Mutex;
use tokio::net::TcpListener;

/// A self-signed certificate for `localhost`, written as PEM to a fresh
/// directory, with the server's TLS acceptor.
struct Tls {
    dir: PathBuf,
    acceptor: tokio_rustls::TlsAcceptor,
}

impl Tls {
    fn new(name: &str) -> Tls {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_string()]).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "paapeos-smtp-{}-{name}-{}",
            std::process::id(),
            time::now_unix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ca.pem"), certified.cert.pem()).unwrap();
        std::fs::write(dir.join("password"), "hunter2-hunter2\n").unwrap();
        let key =
            rustls_pki_types::PrivateKeyDer::Pkcs8(certified.signing_key.serialize_der().into());
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certified.cert.der().clone()], key)
            .unwrap();
        Tls {
            dir,
            acceptor: tokio_rustls::TlsAcceptor::from(Arc::new(config)),
        }
    }
}

impl Drop for Tls {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the well-behaved server saw.
#[derive(Default, Debug)]
struct Seen {
    commands: Vec<String>,
    data: String,
    dot: bool,
    tls: bool,
}

/// How the well-behaved server behaves.
#[derive(Clone)]
struct Mta {
    implicit: bool,
    offer_starttls: bool,
    offer_auth: bool,
    auth_reply: &'static str,
    mail_reply: &'static str,
    rcpt_reply: &'static str,
    dot_reply: Option<&'static str>,
}

impl Default for Mta {
    fn default() -> Self {
        Mta {
            implicit: false,
            offer_starttls: true,
            offer_auth: true,
            auth_reply: "235 ok",
            mail_reply: "250 ok",
            rcpt_reply: "250 ok",
            dot_reply: Some("250 queued as 42"),
        }
    }
}

async fn say(io: &mut Box<dyn Io>, text: String) {
    let _ = io.write_all(format!("{text}\r\n").as_bytes()).await;
}

async fn read_line(io: &mut Box<dyn Io>, buffer: &mut Vec<u8>) -> Option<String> {
    loop {
        if let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            return Some(String::from_utf8_lossy(&line).trim_end().to_string());
        }
        let mut chunk = [0u8; 4096];
        let read = io.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

/// Serves one conversation; what it saw is in the returned cell.
async fn serve(mta: Mta, tls: Option<tokio_rustls::TlsAcceptor>) -> (u16, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let record = seen.clone();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let mut io: Box<dyn Io> = Box::new(tcp);
        if mta.implicit {
            io = Box::new(tls.clone().unwrap().accept(io).await.unwrap());
            record.lock().unwrap().tls = true;
        }
        let mut buffer = Vec::new();
        say(&mut io, "220 mail.example.com ready".into()).await;
        let mut in_data = false;
        while let Some(line) = read_line(&mut io, &mut buffer).await {
            if in_data {
                if line == "." {
                    in_data = false;
                    record.lock().unwrap().dot = true;
                    match mta.dot_reply {
                        Some(reply) => say(&mut io, reply.into()).await,
                        None => std::future::pending::<()>().await,
                    }
                } else {
                    let mut seen = record.lock().unwrap();
                    seen.data.push_str(&line);
                    seen.data.push('\n');
                }
                continue;
            }
            record.lock().unwrap().commands.push(line.clone());
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("EHLO") {
                let secure = record.lock().unwrap().tls;
                let mut lines = vec!["250-mail.example.com".to_string()];
                if mta.offer_starttls && !secure {
                    lines.push("250-STARTTLS".into());
                }
                if mta.offer_auth {
                    lines.push("250-AUTH PLAIN LOGIN".into());
                }
                lines.push("250 SIZE 1000000".into());
                say(&mut io, lines.join("\r\n")).await;
            } else if upper == "STARTTLS" {
                say(&mut io, "220 go ahead".into()).await;
                io = Box::new(tls.clone().unwrap().accept(io).await.unwrap());
                record.lock().unwrap().tls = true;
            } else if upper.starts_with("AUTH") {
                say(&mut io, mta.auth_reply.into()).await;
            } else if upper.starts_with("MAIL FROM") {
                say(&mut io, mta.mail_reply.into()).await;
            } else if upper.starts_with("RCPT TO") {
                say(&mut io, mta.rcpt_reply.into()).await;
            } else if upper == "DATA" {
                in_data = true;
                say(&mut io, "354 go".into()).await;
            } else if upper == "QUIT" {
                say(&mut io, "221 bye".into()).await;
                break;
            } else {
                say(&mut io, "500 what".into()).await;
            }
        }
    });
    (port, seen)
}

/// A hostile server: answers the connection with `script` and nothing
/// else.
async fn hostile<F, Fut>(script: F) -> u16
where
    F: FnOnce(tokio::net::TcpStream) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        script(tcp).await;
    });
    port
}

fn channel(
    port: u16,
    tls: &str,
    auth: Option<&Tls>,
    ca: Option<&Tls>,
    timeout: u64,
) -> SmtpChannel {
    let mut raw = format!(
        "host = \"{}\"\nport = {port}\ntls = \"{tls}\"\nfrom = \"lab@example.com\"\nfrom_name = \"Lab\"\ntimeout_seconds = {timeout}\n",
        if ca.is_some() { "localhost" } else { "127.0.0.1" }
    );
    if let Some(tls) = auth {
        raw.push_str(&format!(
            "username = \"lab\"\npassword_file = {}\n",
            toml::Value::String(tls.dir.join("password").to_string_lossy().into_owned())
        ));
    }
    if let Some(tls) = ca {
        raw.push_str(&format!(
            "ca_file = {}\n",
            toml::Value::String(tls.dir.join("ca.pem").to_string_lossy().into_owned())
        ));
    }
    let options: SmtpOptions = toml::from_str(&raw).unwrap();
    SmtpChannel::new("mail", options, &HttpSettings::default()).unwrap()
}

fn envelope() -> Envelope {
    Envelope {
        delivery: DeliveryId(9),
        message_id: MessageId(4),
        attempt: 1,
        message: Message {
            kind: MessageKind::Alert,
            priority: Priority::High,
            recipient: Recipient::Address("ops@example.com".into()),
            subject: "Disk full".into(),
            text: "node-1 is at 97%".into(),
            html: Some("<p>node-1</p>".into()),
            dedup_key: None,
            place: None,
        },
        address: "ops@example.com".into(),
        source: "monitoring".into(),
        created_at: 0,
    }
}

async fn send(channel: &SmtpChannel) -> Outcome {
    match channel.prepare(&envelope()).await {
        Ok(ready) => ready.commit().await,
        Err(outcome) => outcome,
    }
}

fn reason(outcome: &Outcome) -> (&'static str, Option<Reason>) {
    (outcome.slug(), outcome.reason())
}

#[tokio::test]
async fn starttls_authenticates_and_holds_the_final_dot_until_commit() {
    let tls = Tls::new("starttls");
    let (port, seen) = serve(Mta::default(), Some(tls.acceptor.clone())).await;
    let channel = channel(port, "starttls", Some(&tls), Some(&tls), 5);
    let ready = channel.prepare(&envelope()).await.expect("prepared");
    tokio::time::sleep(Duration::from_millis(100)).await;
    {
        let seen = seen.lock().unwrap();
        assert!(seen.tls, "upgraded before authenticating");
        assert!(!seen.data.is_empty(), "the data went in prepare");
        assert!(!seen.dot, "but not the final dot");
        let auth = seen
            .commands
            .iter()
            .find(|c| c.starts_with("AUTH"))
            .unwrap();
        let token = auth.trim_start_matches("AUTH PLAIN ");
        assert_eq!(STANDARD.decode(token).unwrap(), b"\0lab\0hunter2-hunter2");
        assert!(seen
            .commands
            .contains(&"RCPT TO:<ops@example.com>".to_string()));
    }
    let outcome = ready.commit().await;
    assert_eq!(outcome, Outcome::delivered("250 queued as 42"));
    let seen = seen.lock().unwrap();
    assert!(seen.dot);
    assert!(seen.data.contains("Message-ID: <paapeos.9@example.com>"));
    assert!(seen.data.contains("Auto-Submitted: auto-generated"));
    assert!(seen.data.contains("From: \"Lab\" <lab@example.com>"));
}

#[tokio::test]
async fn implicit_tls_delivers() {
    let tls = Tls::new("implicit");
    let mta = Mta {
        implicit: true,
        offer_starttls: false,
        ..Mta::default()
    };
    let (port, seen) = serve(mta, Some(tls.acceptor.clone())).await;
    let outcome = send(&channel(port, "implicit", Some(&tls), Some(&tls), 5)).await;
    assert_eq!(reason(&outcome), ("delivered", None));
    assert!(seen.lock().unwrap().tls);
}

#[tokio::test]
async fn a_server_without_starttls_never_gets_the_password() {
    let tls = Tls::new("nostarttls");
    let mta = Mta {
        offer_starttls: false,
        ..Mta::default()
    };
    let (port, seen) = serve(mta, None).await;
    let outcome = send(&channel(port, "starttls", Some(&tls), Some(&tls), 5)).await;
    assert_eq!(reason(&outcome), ("failed", Some(Reason::Tls)));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!seen
        .lock()
        .unwrap()
        .commands
        .iter()
        .any(|c| c.starts_with("AUTH")));
}

#[tokio::test]
async fn a_certificate_nobody_signed_is_refused() {
    let tls = Tls::new("untrusted");
    let other = Tls::new("other-ca");
    let (port, seen) = serve(Mta::default(), Some(tls.acceptor.clone())).await;
    let outcome = send(&channel(port, "starttls", Some(&tls), Some(&other), 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Tls)));
    assert!(!seen
        .lock()
        .unwrap()
        .commands
        .iter()
        .any(|c| c.starts_with("AUTH")));
}

#[tokio::test]
async fn refusals_are_typed() {
    for (mta, expected) in [
        (
            Mta {
                auth_reply: "535 bad credentials",
                ..Mta::default()
            },
            ("failed", Some(Reason::Auth)),
        ),
        (
            Mta {
                auth_reply: "454 try later",
                ..Mta::default()
            },
            ("deferred", Some(Reason::Auth)),
        ),
        (
            Mta {
                rcpt_reply: "550 no such user",
                ..Mta::default()
            },
            ("failed", Some(Reason::RecipientRejected)),
        ),
        (
            Mta {
                mail_reply: "451 greylisted",
                ..Mta::default()
            },
            ("deferred", Some(Reason::Throttled)),
        ),
        (
            Mta {
                dot_reply: Some("554 spam"),
                ..Mta::default()
            },
            ("failed", Some(Reason::Rejected)),
        ),
    ] {
        let tls = Tls::new("refusals");
        let (port, _) = serve(mta, Some(tls.acceptor.clone())).await;
        let outcome = send(&channel(port, "starttls", Some(&tls), Some(&tls), 5)).await;
        assert_eq!(reason(&outcome), expected, "{outcome:?}");
    }
}

#[tokio::test]
async fn a_server_that_never_answers_the_dot_leaves_it_uncertain() {
    let mta = Mta {
        offer_starttls: false,
        offer_auth: false,
        dot_reply: None,
        ..Mta::default()
    };
    let (port, seen) = serve(mta, None).await;
    let outcome = send(&channel(port, "none", None, None, 1)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Interrupted)));
    assert!(seen.lock().unwrap().dot);
}

#[tokio::test]
async fn data_injected_after_starttls_ends_the_conversation() {
    let tls = Tls::new("inject");
    let port = hostile(|mut tcp| async move {
        let mut buffer = [0u8; 1024];
        let _ = tcp.write_all(b"220 hi\r\n").await;
        let _ = tcp.read(&mut buffer).await; // EHLO
        let _ = tcp.write_all(b"250-x\r\n250 STARTTLS\r\n").await;
        let _ = tcp.read(&mut buffer).await; // STARTTLS
                                             // The answer, and a plaintext reply that would be read as if it
                                             // came over TLS.
        let _ = tcp.write_all(b"220 go\r\n250 AUTH PLAIN\r\n").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    let outcome = send(&channel(port, "starttls", Some(&tls), Some(&tls), 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Protocol)));
}

#[tokio::test]
async fn floods_and_garbage_are_bounded() {
    let endless = hostile(|mut tcp| async move {
        let _ = tcp.write_all(&vec![b'2'; 64 * 1024]).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    let outcome = send(&channel(endless, "none", None, None, 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Protocol)));

    let many = hostile(|mut tcp| async move {
        let _ = tcp.write_all("220-x\r\n".repeat(500).as_bytes()).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    let outcome = send(&channel(many, "none", None, None, 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Protocol)));

    let garbage = hostile(|mut tcp| async move {
        let _ = tcp.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    let outcome = send(&channel(garbage, "none", None, None, 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Protocol)));

    let mixed = hostile(|mut tcp| async move {
        let _ = tcp.write_all(b"220-x\r\n554 y\r\n").await;
        tokio::time::sleep(Duration::from_secs(2)).await;
    })
    .await;
    let outcome = send(&channel(mixed, "none", None, None, 5)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Protocol)));
}

#[tokio::test]
async fn silent_and_dripping_servers_time_out() {
    let silent = hostile(|tcp| async move {
        let _held = tcp;
        tokio::time::sleep(Duration::from_secs(5)).await;
    })
    .await;
    let outcome = send(&channel(silent, "none", None, None, 1)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Timeout)));

    // One byte every 0.4 seconds: each read is in time, the whole
    // conversation is not.
    let drip = hostile(|mut tcp| async move {
        for byte in "220-x\r\n".repeat(60).bytes() {
            if tcp.write_all(&[byte]).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
    })
    .await;
    let started = std::time::Instant::now();
    let outcome = send(&channel(drip, "none", None, None, 1)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Timeout)));
    assert!(started.elapsed() < Duration::from_secs(10));

    let closed = hostile(|tcp| async move { drop(tcp) }).await;
    let outcome = send(&channel(closed, "none", None, None, 1)).await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Unreachable)));
}

#[tokio::test]
async fn hostile_replies_never_reach_a_log_line_raw() {
    let port = hostile(|mut tcp| async move {
        let _ = tcp
            .write_all(b"554 go away\x1b[31m fake\x07 entry\r\n")
            .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    })
    .await;
    let outcome = send(&channel(port, "none", None, None, 2)).await;
    assert_eq!(reason(&outcome), ("failed", Some(Reason::Rejected)));
    assert!(
        !outcome.detail().chars().any(char::is_control),
        "{:?}",
        outcome.detail()
    );
}

#[test]
fn options_are_checked() {
    let tls = Tls::new("options");
    let http = HttpSettings::default();
    let build = |raw: &str| {
        let options: SmtpOptions = toml::from_str(raw).unwrap();
        SmtpChannel::new("mail", options, &http)
    };
    let password = toml::Value::String(tls.dir.join("password").to_string_lossy().into_owned());
    assert!(build("host = \"mail.example.com\"\nfrom = \"lab@example.com\"").is_ok());
    let plain_with_password = format!(
        "host = \"mail.example.com\"\ntls = \"none\"\nfrom = \"lab@example.com\"\nusername = \"u\"\npassword_file = {password}"
    );
    assert!(build(&plain_with_password)
        .unwrap_err()
        .contains("in clear"));
    assert!(
        build("host = \"mail.example.com\"\nfrom = \"lab@example.com\"\nusername = \"u\"").is_err()
    );
    assert!(build("host = \"mail example\"\nfrom = \"lab@example.com\"").is_err());
    assert!(build("host = \"mail.example.com\"\nfrom = \"not an address\"").is_err());
    assert!(build(
        "host = \"mail.example.com\"\nfrom = \"lab@example.com\"\nfrom_name = \"a\\nb\""
    )
    .is_err());
    let channel = build("host = \"mail.example.com\"\nfrom = \"lab@example.com\"").unwrap();
    assert_eq!(channel.target(), "smtp mail.example.com:587 (starttls)");
    assert!(!format!("{channel:?}").contains("hunter2"));
    let with = build(&format!(
        "host = \"mail.example.com\"\ntls = \"implicit\"\nfrom = \"lab@example.com\"\nusername = \"u\"\npassword_file = {password}"
    ))
    .unwrap();
    assert!(!format!("{with:?}").contains("hunter2"));
    assert_eq!(with.port, 465);
}

#[test]
fn dots_are_stuffed() {
    assert_eq!(stuffed(".a\r\nb\r\n..c\r\n"), "..a\r\nb\r\n...c\r\n");
    assert_eq!(stuffed("x"), "x\r\n");
}

#[tokio::test]
async fn an_invalid_address_is_never_sent() {
    let channel = channel(1, "none", None, None, 1);
    let mut bad = envelope();
    bad.address = "ops@example.com>\r\nRCPT TO:<x@example.org".into();
    let outcome = match channel.prepare(&bad).await {
        Ok(_) => panic!("prepared"),
        Err(outcome) => outcome,
    };
    assert_eq!(reason(&outcome), ("failed", Some(Reason::Policy)));
}

#[tokio::test]
async fn a_server_that_drips_its_answer_to_the_dot_cannot_hold_the_worker() {
    // Polite up to the data, then one line of the answer to the final dot
    // every half second: each read is in time, the answer never ends.
    let port = hostile(|tcp| async move {
        let mut io: Box<dyn Io> = Box::new(tcp);
        let mut buffer = Vec::new();
        say(&mut io, "220 hi".into()).await;
        let mut in_data = false;
        while let Some(line) = read_line(&mut io, &mut buffer).await {
            if in_data {
                if line == "." {
                    for _ in 0..60 {
                        say(&mut io, "250-still thinking".into()).await;
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    return;
                }
                continue;
            }
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("DATA") {
                in_data = true;
                say(&mut io, "354 go".into()).await;
            } else {
                say(&mut io, "250 ok".into()).await;
            }
        }
    })
    .await;
    let channel = channel(port, "none", None, None, 1);
    let ready = channel.prepare(&envelope()).await.expect("prepared");
    let started = std::time::Instant::now();
    let outcome = ready.commit().await;
    assert_eq!(reason(&outcome), ("deferred", Some(Reason::Interrupted)));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );
}

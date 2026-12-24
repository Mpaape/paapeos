//! Gaming computers that stream with Sunshine (ADR 50).
//!
//! Its state is `GET /serverinfo`, XML that needs no sign-in. Over plain
//! HTTP its `mac` is all zeros, so the address to wake is configured; its
//! `PairStatus` means nothing without a client certificate, so it is not
//! read; its app list needs the host's admin password, so the apps are
//! declared. Waking is a magic packet, sent with `wakey`.
//!
//! What it streams is ended with `POST /api/apps/close` of its web interface
//! (HTTPS, one port after the one above), which asks for the administrator's
//! name and password. They are optional: without them it is not offered. Its
//! certificate is its own and names no host, so it is pinned.

use crate::http::{base, capped_body, describe, secret, status_error};
use async_trait::async_trait;
use paapeos_core::gaming::{game_key, ComputerApp, ComputerState, ComputerStatus, GamingComputer};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::path::PathBuf;
use std::time::Duration;
use wakey::WolPacket;

/// The program a person opens on their device to play.
const CLIENT: &str = "Moonlight";
/// How long one look waits: a computer that is asleep answers nothing.
const LOOK: Duration = Duration::from_secs(2);
/// The longest answer taken.
const ANSWER_MAX: usize = 64 * 1024;
/// The port magic packets are sent to, when the broadcast names none.
const WAKE_PORT: u16 = 9;
/// How long a wake-up is waited for, unless configured.
pub const WAKE_SECONDS: u64 = 180;
/// The longest wait that may be configured.
pub const WAKE_SECONDS_MAX: u64 = 900;

/// How long ending what it streams may take: it asks the game to close, and
/// waits for it and for the commands that undo what its start did.
const CLOSE: Duration = Duration::from_secs(20);
/// The apps it is installed with, which are no game.
const NOT_GAMES: [&str; 3] = ["Desktop", "Low Res Desktop", "Steam Big Picture"];

/// What ends what it streams.
#[derive(Debug, Clone)]
pub struct Admin {
    /// Its web interface; the port after the one of its address when `None`.
    pub url: Option<String>,
    /// The administrator's name there.
    pub username: String,
    /// The file with the password, read at each use.
    pub password_file: PathBuf,
    /// The client that takes its certificate.
    pub client: Client,
}

/// What the adapter is built from, besides its address.
#[derive(Debug, Clone, Default)]
pub struct SunshineOptions {
    /// The network card's address, as `aa:bb:cc:dd:ee:ff`; without it the
    /// computer cannot be woken.
    pub mac: Option<String>,
    /// Where the magic packet goes, as `address` or `address:port`; the
    /// local broadcast address, port 9, when not given.
    pub broadcast: Option<String>,
    /// The apps it streams, as they are named there.
    pub apps: Vec<ComputerApp>,
    /// How long a wake-up waits, in seconds.
    pub wake_seconds: Option<u64>,
    /// What ends what it streams; without it, that is not offered.
    pub admin: Option<Admin>,
}

/// One declared app: its name, or `{ name, game }` where `game` is the name
/// of the game it is, or `false` for none.
///
/// # Errors
///
/// What is wrong with it.
pub fn declared_app(value: &toml::Value) -> Result<ComputerApp, String> {
    let wrong = || "options.apps must be names, or { name, game } with a name or false".to_string();
    let (name, game) = match value {
        toml::Value::String(name) => (name.as_str(), None),
        toml::Value::Table(table) => {
            if table.keys().any(|key| key != "name" && key != "game") {
                return Err(wrong());
            }
            let name = table.get("name").and_then(toml::Value::as_str);
            (name.ok_or_else(wrong)?, table.get("game"))
        }
        _ => return Err(wrong()),
    };
    let text = |text: &str| !text.trim().is_empty() && !text.chars().any(char::is_control);
    let game = match game {
        None => {
            let own = NOT_GAMES.iter().all(|one| game_key(one) != game_key(name));
            own.then(|| name.to_string())
        }
        Some(toml::Value::Boolean(false)) => None,
        Some(toml::Value::String(game)) if text(game) => Some(game.clone()),
        Some(_) => return Err(wrong()),
    };
    if !text(name) {
        return Err("options.apps must be names, none empty".to_string());
    }
    Ok(ComputerApp {
        name: name.to_string(),
        game,
    })
}

/// A [`GamingComputer`] that streams with Sunshine.
pub struct Sunshine {
    client: Client,
    url: String,
    address: String,
    name: String,
    packet: Option<WolPacket>,
    broadcast: SocketAddr,
    apps: Vec<ComputerApp>,
    wake_wait: Duration,
    admin: Option<Admin>,
}

impl Sunshine {
    /// A Sunshine at `url` (`http://host:47989`), called `name`.
    ///
    /// # Errors
    ///
    /// Why an option is not valid.
    pub fn new(
        client: Client,
        url: &str,
        name: &str,
        options: SunshineOptions,
    ) -> Result<Sunshine, String> {
        let url = base(url);
        let parsed = url::Url::parse(&url).map_err(|_| "url is not an address".to_string())?;
        let address = match (parsed.host_str(), parsed.port_or_known_default()) {
            (Some(host), Some(port)) => format!("{host}:{port}"),
            _ => return Err("url names no host".to_string()),
        };
        let packet = options.mac.as_deref().map(magic_packet).transpose()?;
        let broadcast = match options.broadcast.as_deref() {
            Some(text) => broadcast_address(text)?,
            None => SocketAddr::from((Ipv4Addr::BROADCAST, WAKE_PORT)),
        };
        let wake_wait = match options.wake_seconds {
            None => WAKE_SECONDS,
            Some(seconds) if (1..=WAKE_SECONDS_MAX).contains(&seconds) => seconds,
            Some(_) => {
                return Err(format!(
                    "options.wake_seconds must be from 1 to {WAKE_SECONDS_MAX}"
                ))
            }
        };
        let mut admin = options.admin;
        if let Some(admin) = &mut admin {
            let its_own = || {
                let mut own = parsed.clone();
                let port = parsed.port_or_known_default()?.checked_add(1)?;
                own.set_scheme("https").ok()?;
                own.set_port(Some(port)).ok()?;
                Some(own.origin().ascii_serialization())
            };
            let web = match &admin.url {
                Some(url) => Some(base(url)).filter(|url| {
                    url::Url::parse(url)
                        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
                }),
                None => its_own(),
            };
            admin.url = Some(web.ok_or("options.admin_url is not an address")?);
        }
        Ok(Sunshine {
            client,
            url,
            address,
            name: name.to_string(),
            packet,
            broadcast,
            apps: options.apps,
            wake_wait: Duration::from_secs(wake_wait),
            admin,
        })
    }
}

/// The magic packet for `mac`, written with `:` or `-`.
fn magic_packet(mac: &str) -> Result<WolPacket, String> {
    let wrong = || "options.mac must be a hardware address, as aa:bb:cc:dd:ee:ff".to_string();
    let parts: Vec<&str> = mac.split([':', '-']).collect();
    // Checked here: `wakey` does not take every malformed text well.
    let well_formed = parts.len() == 6
        && parts
            .iter()
            .all(|part| part.len() == 2 && part.bytes().all(|b| b.is_ascii_hexdigit()));
    if !well_formed {
        return Err(wrong());
    }
    WolPacket::from_string(parts.join(":"), ':').map_err(|_| wrong())
}

fn broadcast_address(text: &str) -> Result<SocketAddr, String> {
    text.parse::<SocketAddrV4>()
        .ok()
        .or_else(|| {
            let address = text.parse::<Ipv4Addr>().ok()?;
            Some(SocketAddrV4::new(address, WAKE_PORT))
        })
        .map(SocketAddr::V4)
        .ok_or_else(|| {
            "options.broadcast must be an IPv4 address, with a port or without".to_string()
        })
}

#[async_trait]
impl GamingComputer for Sunshine {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn address(&self) -> String {
        self.address.clone()
    }

    fn apps(&self) -> Vec<ComputerApp> {
        self.apps.clone()
    }

    fn program(&self) -> String {
        CLIENT.to_string()
    }

    fn can_wake(&self) -> bool {
        self.packet.is_some()
    }

    fn wake_wait(&self) -> Duration {
        self.wake_wait
    }

    async fn state(&self) -> ProviderResult<ComputerState> {
        let request = self
            .client
            .get(format!("{}/serverinfo", self.url))
            .timeout(LOOK);
        let response = match request.send().await {
            Ok(response) => response,
            // A computer that is off or asleep answers nothing.
            Err(error) if error.is_timeout() || error.is_connect() => {
                return Ok(ComputerState::off())
            }
            Err(error) => {
                return Err(ProviderError::Unreachable(format!(
                    "sunshine: {}",
                    describe(&error)
                )))
            }
        };
        let status = response.status();
        if !status.is_success() {
            return Err(status_error("sunshine", status.as_u16()));
        }
        let body = capped_body(response, "sunshine", ANSWER_MAX).await?;
        parse_server_info(&String::from_utf8_lossy(&body))
    }

    async fn wake(&self) -> ProviderResult<()> {
        let Some(packet) = self.packet.clone() else {
            return Err(ProviderError::Invalid(
                "sunshine: options.mac is not set, so there is nothing to wake".to_string(),
            ));
        };
        let to = self.broadcast;
        let from = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0));
        tokio::task::spawn_blocking(move || packet.send_magic_to(from, to))
            .await
            .map_err(|error| ProviderError::Invalid(format!("sunshine: {error}")))?
            .map_err(|error| {
                ProviderError::Unreachable(format!(
                    "sunshine: the magic packet could not be sent: {error}"
                ))
            })
    }

    fn can_release(&self) -> bool {
        self.admin.is_some()
    }

    async fn release(&self) -> ProviderResult<()> {
        let Some((admin, url)) = self
            .admin
            .as_ref()
            .and_then(|admin| Some((admin, admin.url.as_ref()?)))
        else {
            return Err(ProviderError::Invalid(
                "sunshine: options.username is not set, so nothing can be ended there".to_string(),
            ));
        };
        let password = secret(&admin.password_file, "password").await?;
        // Without `Origin` or `Referer` it asks no token against forgery; the
        // versions before 2026 take the call only as JSON.
        let response = admin
            .client
            .post(format!("{url}/api/apps/close"))
            .basic_auth(&admin.username, Some(password))
            .json(&serde_json::json!({}))
            .timeout(CLOSE)
            .send()
            .await
            .map_err(|error| {
                ProviderError::Unreachable(format!("sunshine: {}", describe(&error)))
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(status_error("sunshine", status.as_u16()));
        }
        let body = capped_body(response, "sunshine", ANSWER_MAX).await?;
        let done = serde_json::from_slice::<serde_json::Value>(&body)
            .is_ok_and(|answer| answer["status"] == true);
        if done {
            Ok(())
        } else {
            Err(ProviderError::Invalid(
                "sunshine: it did not say that it ended what it streams".to_string(),
            ))
        }
    }
}

/// Reads `/serverinfo`: `state` says free or busy.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not that XML, says it failed
/// or names no state.
pub fn parse_server_info(xml: &str) -> ProviderResult<ComputerState> {
    let invalid = |why: &str| ProviderError::Invalid(format!("sunshine: {why}"));
    let document = roxmltree::Document::parse(xml).map_err(|_| invalid("the answer is not XML"))?;
    let root = document.root_element();
    if !root.has_tag_name("root") || root.attribute("status_code").is_some_and(|c| c != "200") {
        return Err(invalid("the answer is not the server's information"));
    }
    let field = |name: &str| {
        root.children()
            .find(|child| child.has_tag_name(name))
            .and_then(|child| child.text())
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let status = match field("state") {
        Some(state) if state.ends_with("_SERVER_FREE") => ComputerStatus::Free,
        Some(state) if state.ends_with("_SERVER_BUSY") => ComputerStatus::Busy,
        _ => return Err(invalid("the answer says neither free nor busy")),
    };
    let text = |name: &str| field(name).map(|value| value.chars().take(128).collect());
    Ok(ComputerState {
        status,
        hostname: text("hostname"),
        client_id: text("uniqueid"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Sunshine answers over plain HTTP, the fields not read left out.
    fn server_info(state: &str, app: u32) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">\
             <hostname>tower</hostname><appversion>7.1.431.-1</appversion>\
             <uniqueid>6F1E0A52-0000-4000-8000-000000000001</uniqueid>\
             <mac>00:00:00:00:00:00</mac><PairStatus>0</PairStatus>\
             <currentgame>{app}</currentgame><state>{state}</state></root>"
        )
    }

    fn sunshine(options: SunshineOptions) -> Result<Sunshine, String> {
        Sunshine::new(Client::new(), "http://192.0.2.40:47989/", "Tower", options)
    }

    #[test]
    fn free_and_busy_are_read_from_the_state() {
        let free = parse_server_info(&server_info("SUNSHINE_SERVER_FREE", 0)).unwrap();
        assert_eq!(free.status, ComputerStatus::Free);
        assert_eq!(free.hostname.as_deref(), Some("tower"));
        assert_eq!(
            free.client_id.as_deref(),
            Some("6F1E0A52-0000-4000-8000-000000000001")
        );
        let busy = parse_server_info(&server_info("SUNSHINE_SERVER_BUSY", 881)).unwrap();
        assert_eq!(busy.status, ComputerStatus::Busy);
    }

    #[test]
    fn an_answer_that_says_neither_is_refused_not_guessed() {
        for body in [
            "not xml",
            "<html></html>",
            "<root status_code=\"401\"><state>SUNSHINE_SERVER_FREE</state></root>",
            "<root status_code=\"200\"><hostname>tower</hostname></root>",
        ] {
            assert!(parse_server_info(body).is_err(), "{body}");
        }
    }

    #[test]
    fn options_are_checked_when_it_is_built() {
        let plain = sunshine(SunshineOptions::default()).unwrap();
        assert!(!plain.can_wake());
        assert_eq!(plain.address(), "192.0.2.40:47989");
        assert_eq!(plain.broadcast.to_string(), "255.255.255.255:9");
        assert_eq!(plain.wake_wait(), Duration::from_secs(WAKE_SECONDS));
        let woken = sunshine(SunshineOptions {
            mac: Some("02-00-5E-10-00-01".into()),
            broadcast: Some("192.0.2.255".into()),
            ..SunshineOptions::default()
        })
        .unwrap();
        assert!(woken.can_wake());
        assert_eq!(woken.broadcast.to_string(), "192.0.2.255:9");
        for mac in [
            "",
            "02:00:5e:10:00",
            "0200:5e:10:00:01:02",
            "zz:00:5e:10:00:01",
        ] {
            let options = SunshineOptions {
                mac: Some(mac.into()),
                ..SunshineOptions::default()
            };
            assert!(sunshine(options).is_err(), "{mac}");
        }
        for options in [
            SunshineOptions {
                broadcast: Some("tower.example.org".into()),
                ..SunshineOptions::default()
            },
            SunshineOptions {
                wake_seconds: Some(0),
                ..SunshineOptions::default()
            },
        ] {
            assert!(sunshine(options).is_err());
        }
    }

    #[test]
    fn an_app_is_a_game_unless_it_is_said_not_to_be() {
        let apps: toml::Table = toml::from_str(
            r#"apps = ["Desktop", "steam big picture", "Rally",
                { name = "rally.exe", game = "Rally" }, { name = "Launcher", game = false },
                { name = "Desktop", game = "Desk Race" }, { name = "Chess" }]"#,
        )
        .unwrap();
        let read: Vec<_> = apps["apps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|app| declared_app(app).unwrap().game)
            .collect();
        let game = |name: &str| Some(name.to_string());
        assert_eq!(
            read,
            [
                None,
                None,
                game("Rally"),
                game("Rally"),
                None,
                game("Desk Race"),
                game("Chess")
            ]
        );
        for wrong in [
            r#"" ""#,
            "7",
            r#"{ game = "Rally" }"#,
            r#"{ name = "Rally", game = true }"#,
            r#"{ name = "Rally", game = "" }"#,
            r#"{ name = "Rally", cover = "x" }"#,
        ] {
            let table: toml::Table = toml::from_str(&format!("app = {wrong}")).unwrap();
            assert!(declared_app(&table["app"]).is_err(), "{wrong}");
        }
    }

    /// Its web interface, as `confighttp.cpp` answers: over TLS with a
    /// certificate of its own that names no host, `401` without the right
    /// name and password, `400` for what is not JSON.
    async fn web_interface(pem: &std::path::Path) -> (u16, tokio::sync::mpsc::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let key = rcgen::KeyPair::generate().unwrap();
        let mut its_own = rcgen::CertificateParams::default();
        its_own
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Sunshine Gamestream Host");
        let certificate = its_own.self_signed(&key).unwrap();
        std::fs::write(pem, certificate.pem()).unwrap();
        let key = rustls_pki_types::PrivateKeyDer::Pkcs8(key.serialize_der().into());
        #[allow(deprecated)]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, asked) = tokio::sync::mpsc::channel(8);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Ok(mut stream) = acceptor.accept(stream).await else {
                    continue;
                };
                let mut request = String::new();
                while !request.ends_with("{}") {
                    let mut part = [0u8; 1024];
                    match stream.read(&mut part).await {
                        Ok(read) if read > 0 => {
                            request.push_str(&String::from_utf8_lossy(&part[..read]));
                        }
                        _ => break,
                    }
                }
                let head = request.to_ascii_lowercase();
                // "admin:secret"
                let answer = if !request.contains("Basic YWRtaW46c2VjcmV0") {
                    ("401 Unauthorized", r#"{"status":false}"#)
                } else if !head.contains("content-type: application/json\r\n") {
                    ("400 Bad Request", r#"{"status":false}"#)
                } else {
                    ("200 OK", r#"{"status":true}"#)
                };
                let answer = format!(
                    "HTTP/1.1 {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    answer.0,
                    answer.1.len(),
                    answer.1
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
                let _ = seen.send(request).await;
            }
        });
        (port, asked)
    }

    #[tokio::test]
    async fn what_it_streams_is_ended_with_the_password_and_only_at_its_own_certificate() {
        let dir = std::env::temp_dir().join(format!("paapeos-sunshine-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (own, other) = (dir.join("own.pem"), dir.join("other.pem"));
        let (port, mut asked) = web_interface(&own).await;
        let _ = web_interface(&other).await;
        let password_file = dir.join("password");
        std::fs::write(&password_file, "secret\n").unwrap();
        let computer = |certificate: &std::path::Path| {
            let admin = Admin {
                url: None,
                username: "admin".into(),
                password_file: password_file.clone(),
                client: crate::pinned::client(&crate::http::HttpSettings::default(), certificate)
                    .unwrap(),
            };
            let options = SunshineOptions {
                admin: Some(admin),
                ..SunshineOptions::default()
            };
            // The web interface is one port after the one that needs no
            // sign-in.
            let url = format!("http://127.0.0.1:{}", port - 1);
            Sunshine::new(Client::new(), &url, "Tower", options).unwrap()
        };
        // Another certificate is refused before the password is sent.
        let refused = computer(&other).release().await;
        assert!(
            matches!(refused, Err(ProviderError::Unreachable(_))),
            "{refused:?}"
        );
        assert!(asked.try_recv().is_err());
        let right = computer(&own);
        assert!(right.can_release());
        right.release().await.unwrap();
        let request = asked.recv().await.unwrap();
        assert!(
            request.starts_with("POST /api/apps/close HTTP/1.1"),
            "{request}"
        );
        let head = request.to_ascii_lowercase();
        assert!(!head.contains("origin:") && !head.contains("referer:"));
        std::fs::write(&password_file, "wrong").unwrap();
        assert!(right.release().await.is_err());
        // Without the password nothing is offered.
        let plain = sunshine(SunshineOptions::default()).unwrap();
        assert!(!plain.can_release() && plain.release().await.is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_computer_that_answers_nothing_is_off() {
        // Nothing listens on a port just freed.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|listener| listener.local_addr())
            .unwrap()
            .port();
        let computer = Sunshine::new(
            Client::new(),
            &format!("http://127.0.0.1:{port}"),
            "Tower",
            SunshineOptions::default(),
        )
        .unwrap();
        assert_eq!(computer.state().await.unwrap(), ComputerState::off());
    }
}

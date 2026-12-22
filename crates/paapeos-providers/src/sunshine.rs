//! Gaming computers that stream with Sunshine (ADR 50).
//!
//! Its state is `GET /serverinfo`, XML that needs no sign-in. Over plain
//! HTTP its `mac` is all zeros, so the address to wake is configured; its
//! `PairStatus` means nothing without a client certificate, so it is not
//! read; its app list needs the host's admin password, so the apps are
//! declared. Waking is a magic packet, sent with `wakey`.

use crate::http::{base, capped_body, describe, status_error};
use async_trait::async_trait;
use paapeos_core::gaming::{ComputerState, ComputerStatus, GamingComputer};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::Client;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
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
    pub apps: Vec<String>,
    /// How long a wake-up waits, in seconds.
    pub wake_seconds: Option<u64>,
}

/// A [`GamingComputer`] that streams with Sunshine.
pub struct Sunshine {
    client: Client,
    url: String,
    address: String,
    name: String,
    packet: Option<WolPacket>,
    broadcast: SocketAddr,
    apps: Vec<String>,
    wake_wait: Duration,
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
        if options
            .apps
            .iter()
            .any(|app| app.trim().is_empty() || app.chars().any(char::is_control))
        {
            return Err("options.apps must be names, none empty".to_string());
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

    fn apps(&self) -> Vec<String> {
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
            SunshineOptions {
                apps: vec![" ".into()],
                ..SunshineOptions::default()
            },
        ] {
            assert!(sunshine(options).is_err());
        }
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

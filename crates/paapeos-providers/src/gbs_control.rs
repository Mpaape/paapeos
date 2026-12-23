//! Consoles behind a video converter that runs the open firmware
//! gbs-control (ADR 61).
//!
//! Read in the firmware's source, `ramapcsx2/gbs-control` at `2fb1fde5`, and
//! in the one the boards sold as "Pro" ship, `retroscalerlab/GBS-C-Pro` at
//! `deee8dae`; both agree on everything below. In `gbs-control.ino`:
//!
//! - `startWebserver`: plain HTTP on port 80, no sign-in. `/slot/set?slot=B`
//!   chooses a slot and answers `true`; it loads nothing. `/uc?X` and
//!   `/sc?X` keep the one character `X` for `loop` and answer 200 before it
//!   is carried out; a second one that comes earlier takes its place.
//!   `/gbs/restore-filters` sets the scan lines and the filters to what the
//!   slot was saved with, and answers `true`. A device short of memory
//!   answers nothing.
//! - `handleType2Command` (`/uc`): `3` loads the profile of the slot chosen;
//!   `f`, `p`, `g`, `h`, `s` and `L` draw at 1280x960, 1280x1024, 1280x720,
//!   480 or 576 lines, 1920x1080 and downscaled; `7` and `m` **toggle** the
//!   scan lines and the line filter.
//! - `loop` (`/sc`): `K` passes the source through; `f` and `V` **toggle**
//!   the peaking and the step response.
//! - `updateWebSocketData`: a web socket on port 81 sends, about once a
//!   second and after each command, six characters: `#`, the output (`1` to
//!   `6`, `8` passed through, `9` the slot's own profile, `0` none), the
//!   slot, and three with one option a bit. The firmware's log goes over the
//!   same socket, as other texts.
//! - `slotIndexMap`: the 72 characters that name a slot.
//!
//! So a toggle is sent only after reading that it is needed, and every
//! change is waited for in what the socket says before the next one. A slot
//! with no profile saved for the console's signal loads the firmware's own
//! default, which the state does not tell apart: it is not reported.
//!
//! Whoever reaches the device controls it, and it speaks no TLS: only a
//! private address is accepted. A name is resolved again for every use, and
//! the connection goes to the address that was checked.

use crate::http::{capped_body, describe, status_error};
use async_trait::async_trait;
use futures::StreamExt;
use paapeos_core::consoles::{
    Console, ConverterCommand, ConverterState, Filter, VideoConverter, SCANLINES,
};
use paapeos_core::network::address::{reach, Reach};
use paapeos_core::ports::{ProviderError, ProviderResult};
use reqwest::{redirect, Client};
use serde::Deserialize;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

#[cfg(test)]
mod stand_in;

/// The port of the firmware's web socket.
pub const SOCKET_PORT: u16 = 81;
/// The characters that name a slot (`slotIndexMap`).
const SLOTS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~()!*:,";
/// How long one request, or opening the socket, waits.
const REQUEST: Duration = Duration::from_secs(4);
/// How long the first state is waited for: one comes about every second.
const FIRST_STATE: Duration = Duration::from_secs(4);
/// How long a change is waited for in the state.
const SETTLE: Duration = Duration::from_secs(8);
/// How long resolving a name may hold the start.
const RESOLVE: Duration = Duration::from_secs(3);
/// The longest text taken from the socket: a state is six characters, and a
/// line of the log a few dozen.
const TEXT_MAX: usize = 16 * 1024;
/// The longest answer taken: the ones used are `true`, `false` or empty.
const ANSWER_MAX: usize = 1024;
/// The resolution the firmware reports for a slot's own profile.
const CUSTOM: &str = "custom";
/// Loads the profile of the slot chosen.
const LOAD: &str = "/uc?3";

/// An output resolution: its name here, the state's character, the request.
const RESOLUTIONS: [(&str, u8, &str); 7] = [
    ("1080p", b'5', "/uc?s"),
    ("1024p", b'2', "/uc?p"),
    ("960p", b'1', "/uc?f"),
    ("720p", b'3', "/uc?g"),
    ("480p", b'4', "/uc?h"),
    ("downscale", b'6', "/uc?L"),
    ("passthrough", b'8', "/sc?K"),
];

/// An option that is toggled: its id, the state's character and bit that
/// tell it, and the request.
const TOGGLES: [(&str, usize, u8, &str); 4] = [
    (SCANLINES, 3, 1 << 1, "/uc?7"),
    ("line_filter", 3, 1 << 2, "/uc?m"),
    ("peaking", 3, 1 << 3, "/sc?f"),
    ("step_response", 4, 1 << 4, "/sc?V"),
];

/// One console of `options.consoles`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredConsole {
    /// The name people read.
    pub name: String,
    /// The slot saved for it, as the converter's page shows it.
    pub slot: String,
    /// The television's input the converter is on.
    pub input: String,
}

/// What the adapter is built from, besides its address.
#[derive(Debug, Clone, Default)]
pub struct GbsControlOptions {
    /// The consoles connected to it.
    pub consoles: Vec<DeclaredConsole>,
    /// The port of its web socket, when something forwards it elsewhere:
    /// [`SOCKET_PORT`] otherwise.
    pub socket_port: Option<u16>,
}

/// A [`VideoConverter`] that runs gbs-control.
pub struct GbsControl {
    client: Client,
    name: String,
    host: String,
    port: u16,
    socket_port: u16,
    consoles: Vec<Console>,
    /// The device is small: one conversation with it at a time.
    turn: Mutex<()>,
}

fn unreachable(why: impl std::fmt::Display) -> ProviderError {
    ProviderError::Unreachable(format!("gbs-control: {why}"))
}

fn invalid(why: impl std::fmt::Display) -> ProviderError {
    ProviderError::Invalid(format!("gbs-control: {why}"))
}

/// The address to connect to among those `host` stands for, or why none is:
/// one that is not private refuses them all. IPv4 first, the only one the
/// device has.
fn private_only(host: &str, addresses: &[IpAddr]) -> Result<IpAddr, String> {
    if addresses
        .iter()
        .any(|address| !matches!(reach(*address), Reach::Loopback | Reach::Private))
    {
        return Err(format!(
            "url: {host} is not only a private address. The converter asks nobody to sign in, so it is used only on the house's own network (loopback, 10/8, 172.16/12, 192.168/16, link-local or unique local addresses)"
        ));
    }
    addresses
        .iter()
        .find(|address| address.is_ipv4())
        .or(addresses.first())
        .copied()
        .ok_or_else(|| format!("url: {host} has no address"))
}

/// Refuses `host` when it stands for an address that is not private. A name
/// nothing resolves now is judged when it is used: a server does not stay
/// down because its DNS is not up yet.
fn check_host(host: &str) -> Result<(), String> {
    if let Ok(address) = host.parse::<IpAddr>() {
        return private_only(host, &[address]).map(|_| ());
    }
    let (send, receive) = std::sync::mpsc::channel();
    let name = host.to_string();
    std::thread::spawn(move || {
        let found = (name.as_str(), 0)
            .to_socket_addrs()
            .map(|all| all.map(|one| one.ip()).collect::<Vec<_>>());
        let _ = send.send(found);
    });
    match receive.recv_timeout(RESOLVE) {
        Ok(Ok(found)) if !found.is_empty() => private_only(host, &found).map(|_| ()),
        _ => Ok(()),
    }
}

impl GbsControl {
    /// The converter at `url` (`http://address`), called `name`.
    ///
    /// # Errors
    ///
    /// Why the address or an option is not valid; an address that is not
    /// private among them.
    pub fn new(url: &str, name: &str, options: GbsControlOptions) -> Result<GbsControl, String> {
        let parsed = url::Url::parse(url).map_err(|_| "url is not an address".to_string())?;
        if parsed.scheme() != "http" {
            return Err("url must start with http://: the converter speaks no TLS".to_string());
        }
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.path() != "/"
            || parsed.query().is_some()
        {
            return Err("url must be only the converter's address, with a port or without".into());
        }
        let host = match parsed.host() {
            Some(url::Host::Ipv6(address)) => address.to_string(),
            Some(host) => host.to_string(),
            None => return Err("url names no host".to_string()),
        };
        check_host(&host)?;
        let consoles = declared(options.consoles)?;
        let client = Client::builder()
            .timeout(REQUEST)
            .redirect(redirect::Policy::none())
            // The address checked is the address connected to.
            .no_proxy()
            .build()
            .map_err(|_| "cannot build the HTTP client".to_string())?;
        Ok(GbsControl {
            client,
            name: name.to_string(),
            host,
            port: parsed.port_or_known_default().unwrap_or(80),
            socket_port: options.socket_port.unwrap_or(SOCKET_PORT),
            consoles,
            turn: Mutex::new(()),
        })
    }

    /// Finds the converter and opens its socket.
    async fn open(&self) -> ProviderResult<Link<'_>> {
        let found: Vec<IpAddr> = match self.host.parse() {
            Ok(address) => vec![address],
            Err(_) => tokio::time::timeout(
                REQUEST,
                tokio::net::lookup_host((self.host.as_str(), self.port)),
            )
            .await
            .map_err(|_| unreachable("its name did not resolve in time"))?
            .map_err(|_| unreachable("its name does not resolve"))?
            .map(|address| address.ip())
            .collect(),
        };
        let address = private_only(&self.host, &found).map_err(invalid)?;
        let to = SocketAddr::new(address, self.socket_port);
        let opening = async {
            let stream = TcpStream::connect(to)
                .await
                .map_err(|_| unreachable("nothing answers at its web socket"))?;
            let limits = WebSocketConfig::default()
                .max_message_size(Some(TEXT_MAX))
                .max_frame_size(Some(TEXT_MAX));
            let address = format!("ws://{to}/");
            tokio_tungstenite::client_async_with_config(address, stream, Some(limits))
                .await
                .map_err(|_| invalid("what answers is not its web socket"))
        };
        let (socket, _) = tokio::time::timeout(REQUEST, opening)
            .await
            .map_err(|_| ProviderError::Timeout("gbs-control: timed out".to_string()))??;
        Ok(Link {
            client: &self.client,
            base: format!("http://{}", SocketAddr::new(address, self.port)),
            socket,
        })
    }
}

/// The consoles of `options.consoles`, checked and numbered.
fn declared(consoles: Vec<DeclaredConsole>) -> Result<Vec<Console>, String> {
    if consoles.is_empty() {
        return Err(
            "options.consoles must name at least one console, as { name, slot, input }".into(),
        );
    }
    let plain = |text: &str| {
        !text.trim().is_empty() && text.chars().count() <= 64 && !text.chars().any(char::is_control)
    };
    consoles
        .into_iter()
        .enumerate()
        .map(|(place, console)| {
            if !plain(&console.name) || !plain(&console.input) {
                return Err(
                    "options.consoles: name and input must be texts of 1 to 64 characters"
                        .to_string(),
                );
            }
            if console.slot.len() != 1 || !SLOTS.contains(&console.slot) {
                return Err(format!(
                    "options.consoles: the slot of {} must be one character, as the converter's page names it: one of {SLOTS}",
                    console.name
                ));
            }
            Ok(Console {
                id: format!("console-{}", place + 1),
                name: console.name,
                slot: console.slot,
                input: console.input,
            })
        })
        .collect()
}

/// Reads the six characters of a state; `None` for a line of the log.
fn parse_state(text: &str) -> Option<ConverterState> {
    let bytes: [u8; 6] = text.as_bytes().try_into().ok()?;
    if bytes[0] != b'#' || bytes[3..].iter().any(|byte| byte & 0xc0 != 0x40) {
        return None;
    }
    let slot = char::from(bytes[2]);
    let mut options = TOGGLES
        .iter()
        .map(|(id, place, bit, _)| ((*id).to_string(), bytes[*place] & bit != 0));
    let scanlines = options.next().is_some_and(|(_, on)| on);
    Some(ConverterState {
        slot: SLOTS.contains(slot).then(|| slot.to_string()),
        resolution: match bytes[1] {
            b'9' => Some(CUSTOM.to_string()),
            code => RESOLUTIONS
                .iter()
                .find(|(_, known, _)| *known == code)
                .map(|(name, _, _)| (*name).to_string()),
        },
        scanlines,
        filters: options.map(|(id, on)| Filter { id, on }).collect(),
    })
}

/// Whether the option `id` is on in `state`.
fn is_on(state: &ConverterState, id: &str) -> bool {
    if id == SCANLINES {
        return state.scanlines;
    }
    state.filters.iter().any(|one| one.id == id && one.on)
}

/// One conversation with the converter.
struct Link<'a> {
    client: &'a Client,
    base: String,
    socket: WebSocketStream<TcpStream>,
}

impl Link<'_> {
    /// The next state the converter sends, by `deadline`.
    async fn state(&mut self, deadline: Instant) -> ProviderResult<ConverterState> {
        let next = async {
            loop {
                match self.socket.next().await {
                    Some(Ok(Message::Text(text))) => {
                        if let Some(state) = parse_state(&text) {
                            return Ok(state);
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => {
                        return Err(unreachable("it closed its web socket"))
                    }
                    Some(Ok(_)) => {}
                }
            }
        };
        tokio::time::timeout_at(deadline, next).await.map_err(|_| {
            ProviderError::Timeout("gbs-control: it did not say its state in time".to_string())
        })?
    }

    /// Asks for `path`, and gives what it answers.
    async fn ask(&self, path: &str) -> ProviderResult<String> {
        let response = self
            .client
            .get(format!("{}{path}", self.base))
            .send()
            .await
            .map_err(|error| {
                let why = format!("gbs-control: {}", describe(&error));
                if error.is_timeout() {
                    ProviderError::Timeout(why)
                } else {
                    ProviderError::Unreachable(why)
                }
            })?;
        let status = response.status();
        if status.is_redirection() {
            return Err(invalid(format!(
                "HTTP {}: it answers with a redirect, which is never followed",
                status.as_u16()
            )));
        }
        if !status.is_success() {
            return Err(status_error("gbs-control", status.as_u16()));
        }
        let body = capped_body(response, "gbs-control", ANSWER_MAX).await?;
        Ok(String::from_utf8_lossy(&body).trim().to_string())
    }

    /// Asks for `path`, which answers whether it was done.
    async fn ask_done(&self, path: &str, refusal: &str) -> ProviderResult<()> {
        if self.ask(path).await? == "true" {
            Ok(())
        } else {
            Err(invalid(refusal))
        }
    }

    /// Waits until the state is as `wanted`, looking at `least` states: what
    /// is already true before the command says nothing of it, and the second
    /// state after a command is one sent after it was carried out.
    async fn settle(
        &mut self,
        least: usize,
        what: &str,
        wanted: impl Fn(&ConverterState) -> bool,
    ) -> ProviderResult<ConverterState> {
        let deadline = Instant::now() + SETTLE;
        let mut seen = 0;
        loop {
            let state = match self.state(deadline).await {
                Err(ProviderError::Timeout(_)) if seen > 0 => {
                    return Err(ProviderError::Timeout(format!(
                        "gbs-control: it took the command, but its state does not show {what}"
                    )))
                }
                other => other?,
            };
            seen += 1;
            if seen >= least && wanted(&state) {
                return Ok(state);
            }
        }
    }

    async fn choose_slot(&mut self, slot: &str) -> ProviderResult<()> {
        // Every character of `SLOTS` may stand in a query as it is.
        self.ask_done(
            &format!("/slot/set?slot={slot}"),
            "it did not take the slot",
        )
        .await?;
        self.settle(1, "the slot", |state| state.slot.as_deref() == Some(slot))
            .await?;
        Ok(())
    }

    async fn load(&mut self) -> ProviderResult<ConverterState> {
        self.ask(LOAD).await?;
        self.settle(2, "the profile", |_| true).await
    }

    async fn draw(&mut self, resolution: &str) -> ProviderResult<ConverterState> {
        let (_, _, path) = RESOLUTIONS
            .iter()
            .find(|(name, _, _)| *name == resolution)
            .ok_or_else(|| invalid("there is no such resolution"))?;
        self.ask(path).await?;
        self.settle(2, "the resolution", |state| {
            state.resolution.as_deref() == Some(resolution)
        })
        .await
    }

    /// Turns the option `id` on or off, unless `now` says it is so already.
    async fn turn(&mut self, now: &ConverterState, id: &str, on: bool) -> ProviderResult<()> {
        let (_, _, _, path) = TOGGLES
            .iter()
            .find(|(known, _, _, _)| *known == id)
            .ok_or_else(|| invalid("there is no such filter"))?;
        if is_on(now, id) != on {
            self.ask(path).await?;
            self.settle(1, "the change", |state| is_on(state, id) == on)
                .await?;
        }
        Ok(())
    }
}

#[async_trait]
impl VideoConverter for GbsControl {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn consoles(&self) -> Vec<Console> {
        self.consoles.clone()
    }

    fn resolutions(&self) -> Vec<String> {
        RESOLUTIONS
            .iter()
            .map(|(name, _, _)| (*name).to_string())
            .collect()
    }

    async fn state(&self) -> ProviderResult<ConverterState> {
        let _turn = self.turn.lock().await;
        let mut link = self.open().await?;
        link.state(Instant::now() + FIRST_STATE).await
    }

    async fn apply(&self, command: &ConverterCommand) -> ProviderResult<()> {
        let _turn = self.turn.lock().await;
        let mut link = self.open().await?;
        let now = link.state(Instant::now() + FIRST_STATE).await?;
        match command {
            ConverterCommand::Slot(slot) => {
                if !self.consoles.iter().any(|console| console.slot == *slot) {
                    return Err(invalid("no console declares that slot"));
                }
                link.choose_slot(slot).await?;
                link.load().await?;
            }
            ConverterCommand::Resolution(resolution) => {
                // Without a picture the firmware keeps the choice for later
                // and reports nothing to check or to go back to.
                if now.resolution.is_none() {
                    return Err(invalid(
                        "it draws no picture now: turn the console on, then choose the resolution",
                    ));
                }
                if now.resolution.as_ref() != Some(resolution) {
                    link.draw(resolution).await?;
                }
            }
            ConverterCommand::Scanlines(on) => link.turn(&now, SCANLINES, *on).await?,
            ConverterCommand::Filter(id, on) => link.turn(&now, id, *on).await?,
            ConverterCommand::Restore => {
                link.ask_done(
                    "/gbs/restore-filters",
                    "it has nothing saved for the slot chosen",
                )
                .await?;
                link.load().await?;
            }
        }
        Ok(())
    }

    async fn put_back(&self, kept: &ConverterState) -> ProviderResult<()> {
        let _turn = self.turn.lock().await;
        let mut link = self.open().await?;
        let mut now = link.state(Instant::now() + FIRST_STATE).await?;
        let custom = kept.resolution.as_deref() == Some(CUSTOM);
        // Choosing a slot also chooses its own profile over a resolution, so
        // the resolution is chosen again after it.
        let slot = kept.slot.as_deref().filter(|slot| {
            now.slot.as_deref() != Some(*slot) || (custom && now.resolution != kept.resolution)
        });
        if let Some(slot) = slot {
            link.choose_slot(slot).await?;
            if custom {
                now = link.load().await?;
            }
        }
        if let Some(resolution) = kept.resolution.as_ref().filter(|_| !custom) {
            if slot.is_some() || now.resolution.as_ref() != Some(resolution) {
                now = link.draw(resolution).await?;
            }
        }
        for (id, _, _, _) in &TOGGLES {
            link.turn(&now, id, is_on(kept, id)).await?;
        }
        link.settle(1, "what it was before", |state| state == kept)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;

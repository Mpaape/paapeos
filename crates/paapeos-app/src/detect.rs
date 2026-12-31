//! The network that measures itself (ADR 94): who measures, when, and what is
//! known since.
//!
//! [`Detector`] gives the turns. The machines of the pool come to it with
//! their heartbeats, and the server itself, when it stands on the network,
//! with [`Detector::tick`]. One machine of a network measures at a time. What
//! the measurements mean is decided in [`paapeos_core::detect`]; what the
//! screens read of it is a [`Detected`].
//!
//! Only the network the server is on is measured, unless the operator names
//! another. Of a device its addresses, its name, the kinds of its services and
//! when it last answered are kept, and no history of when it was there.

mod network;
#[cfg(test)]
mod tests;
mod view;

pub use view::{Detected, Place, SeenDevice, SeenMove, SeenNetwork, SeenPoint, Why};

use network::{Kept, Network};
use paapeos_core::detect::report::{Look, NetworkReport, Seat, Turn, TurnResult};
use paapeos_core::detect::Eye;
use paapeos_core::events::EventKind;
use paapeos_core::ports::{Clock, EventSink, ProviderResult, StateStore};
use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tokio::sync::Mutex;

/// Where what is known of each network is kept.
const PREFIX: &str = "network.measured/";

/// Whether the network is measured, and which: `[network] measure` and
/// `measure_networks`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rules {
    /// Whether anything is measured.
    pub on: bool,
    /// The networks measured besides the server's own, as `192.0.2.0/24`.
    pub also: Vec<String>,
}

impl From<&paapeos_core::config::Network> for Rules {
    fn from(network: &paapeos_core::config::Network) -> Rules {
        Rules {
            on: network.measure,
            also: network.measure_networks.clone(),
        }
    }
}

/// How often, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pace {
    /// Between two rounds while a network is new or something moved.
    pub first: u64,
    /// Between two rounds of a network that is known.
    pub settled: u64,
    /// Between two looks at who answers.
    pub presence: u64,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            first: 600,
            settled: 6 * 3600,
            presence: 600,
        }
    }
}

/// Who measures: the server itself, or a machine of the pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Watcher {
    /// The server.
    Server,
    /// The machine with this id.
    Machine(u64),
}

/// What a watcher says of itself.
#[derive(Debug, Clone, Copy)]
pub struct Caller<'a> {
    /// Which one it is.
    pub watcher: Watcher,
    /// The name of its machine; none for the server.
    pub name: Option<&'a str>,
    /// Whether it may be asked to measure: not a phone, and not on its
    /// battery.
    pub able: bool,
}

/// Gives the turns and keeps what they found.
pub struct Detector {
    state: Arc<dyn StateStore>,
    clock: Arc<dyn Clock>,
    events: Option<Arc<dyn EventSink>>,
    pace: Pace,
    rules: RwLock<Rules>,
    networks: Mutex<BTreeMap<String, Network>>,
}

/// What names a network: its gateway and its addresses. The same addresses
/// behind another gateway are another network.
fn key(seat: &Seat) -> String {
    format!("{} {}", seat.gateway_hardware, seat.network())
}

impl Detector {
    /// A detector that keeps what it finds in `state`. It measures nothing
    /// until [`set_rules`](Self::set_rules) turns it on.
    #[must_use]
    pub fn new(state: Arc<dyn StateStore>, clock: Arc<dyn Clock>) -> Detector {
        Detector {
            state,
            clock,
            events: None,
            pace: Pace::default(),
            rules: RwLock::default(),
            networks: Mutex::default(),
        }
    }

    /// The same, telling what moved to `events`.
    #[must_use]
    pub fn with_events(mut self, events: Arc<dyn EventSink>) -> Detector {
        self.events = Some(events);
        self
    }

    /// The same, at another pace.
    #[must_use]
    pub fn with_pace(mut self, pace: Pace) -> Detector {
        self.pace = pace;
        self
    }

    fn rules(&self) -> Rules {
        let rules = self.rules.read().unwrap_or_else(PoisonError::into_inner);
        rules.clone()
    }

    /// Whether anything is measured.
    #[must_use]
    pub fn on(&self) -> bool {
        self.rules().on
    }

    /// Reads what was kept before the server started.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn load(&self) -> ProviderResult<()> {
        let mut networks = self.networks.lock().await;
        for at in self.state.keys(PREFIX).await? {
            let Some(bytes) = self.state.get(&at).await? else {
                continue;
            };
            // What an older server kept in another way is measured again.
            if let Ok(kept) = serde_json::from_slice::<Kept>(&bytes) {
                let key = at.trim_start_matches(PREFIX).to_string();
                networks.insert(key, Network::of(kept));
            }
        }
        Ok(())
    }

    /// Follows `rules` from now on. Turned off, it forgets everything that
    /// was measured.
    ///
    /// # Errors
    ///
    /// When what was kept cannot be erased.
    pub async fn set_rules(&self, rules: Rules) -> ProviderResult<()> {
        let on = rules.on;
        *self.rules.write().unwrap_or_else(PoisonError::into_inner) = rules;
        if !on {
            self.networks.lock().await.clear();
            for at in self.state.keys(PREFIX).await? {
                self.state.delete(&at).await?;
            }
        }
        Ok(())
    }

    /// Hears `caller`, with what it sees and what came of its turn, and
    /// answers the turn it has now.
    pub async fn hear(&self, caller: &Caller<'_>, report: Option<NetworkReport>) -> Option<Turn> {
        let rules = self.rules();
        if !rules.on {
            return None;
        }
        let now = self.clock.now_unix();
        let mut networks = self.networks.lock().await;
        let report = report.unwrap_or_default();
        if let Some(look) = report.look {
            place(&mut networks, &rules, caller, look, now);
        }
        let own = networks
            .iter()
            .find(|(_, network)| network.has(caller.watcher))
            .map(|(key, _)| key.clone())?;
        let network = networks.get_mut(&own)?;
        network.saw(caller, now);
        if let Some(result) = report.result {
            network.take(caller.watcher, result, now);
        }
        self.advance(&own, network, now).await;
        network.turn(caller.watcher)
    }

    /// Lets time act on every network, and lets the server itself measure
    /// with `eye` when it has a turn.
    pub async fn tick(&self, eye: &dyn Eye, look: bool) {
        if !self.on() {
            return;
        }
        let server = Caller {
            watcher: Watcher::Server,
            name: None,
            able: true,
        };
        let seen = if look { Some(eye.look().await) } else { None };
        let mut seat = None;
        let mut report = seen.map(|look| NetworkReport {
            look: Some(look),
            result: None,
        });
        // One turn after another while the server has one.
        while let Some(turn) = self.hear(&server, report.take()).await {
            if seat.is_none() {
                seat = eye.look().await.seat;
            }
            let result = match &seat {
                Some(seat) => eye.measure(seat, &turn).await,
                None => TurnResult {
                    id: turn.id,
                    failed: Some("the server is on no network now".to_string()),
                    ..TurnResult::default()
                },
            };
            report = Some(NetworkReport {
                look: None,
                result: Some(result),
            });
        }
        let now = self.clock.now_unix();
        let mut networks = self.networks.lock().await;
        for (key, network) in networks.iter_mut() {
            self.advance(key, network, now).await;
        }
    }

    /// Runs [`tick`](Self::tick) for as long as the server does. The first
    /// look waits a minute: a server that is only tried out sends nothing.
    pub async fn run(self: Arc<Self>, eye: Arc<dyn Eye>) {
        const EVERY: Duration = Duration::from_secs(10);
        tokio::time::sleep(6 * EVERY).await;
        let mut round = 0u32;
        loop {
            // The system's tables once a minute.
            self.tick(eye.as_ref(), round.is_multiple_of(6)).await;
            round = round.wrapping_add(1);
            tokio::time::sleep(EVERY).await;
        }
    }

    /// Ends what is over on `network`, begins what is due, keeps what is new
    /// and tells what moved.
    async fn advance(&self, key: &str, network: &mut Network, now: u64) {
        let moves = network.advance(&self.pace, now).await;
        if network.changed() {
            let bytes = serde_json::to_vec(network.kept());
            match bytes {
                Ok(bytes) => {
                    if let Err(error) = self.state.put(&format!("{PREFIX}{key}"), bytes).await {
                        tracing::warn!(%error, "what was measured of the network is not kept");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "what was measured of the network is not kept")
                }
            }
        }
        let Some(events) = &self.events else {
            return;
        };
        for one in moves {
            let told = events
                .publish(EventKind::DeviceMoved {
                    device: one.device,
                    from: one.from,
                    to: one.to,
                })
                .await;
            if let Err(error) = told {
                tracing::warn!(%error, "a device that moved is not told");
            }
        }
    }

    /// What is known of every network that is measured.
    pub async fn detected(&self) -> Detected {
        let mut networks = self.networks.lock().await;
        Detected {
            on: self.on(),
            networks: networks.values_mut().filter_map(Network::view).collect(),
        }
    }
}

/// Puts `caller` where it says it stands, and out of where it stood. One
/// inside a virtual machine or a container sees nothing of the network, and
/// one on a network that is not to be measured is not asked about it.
fn place(
    networks: &mut BTreeMap<String, Network>,
    rules: &Rules,
    caller: &Caller<'_>,
    look: Look,
    now: u64,
) {
    let seat = look.seat.filter(|seat| !seat.inside);
    let own = seat.as_ref().map(key);
    for (key, network) in networks.iter_mut() {
        if own.as_ref() != Some(key) {
            network.leave(caller.watcher);
        }
    }
    let (Some(seat), Some(own)) = (seat, own) else {
        return;
    };
    let ours = seat.beside_server
        || rules.also.contains(&seat.network())
        || networks.get(&own).is_some_and(Network::ours);
    if ours {
        let network = networks.entry(own).or_default();
        network.look(caller, seat, &look.neighbours, now);
    }
}

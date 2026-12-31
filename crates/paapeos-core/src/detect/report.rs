//! What a measuring machine and the server say to each other: where the
//! machine stands, whom it has met, whom to time, and the times.

use super::MacAddr;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// The most devices timed in one turn.
pub const TARGETS_MAX: usize = 32;
/// The most neighbours a machine reports.
pub const NEIGHBOURS_MAX: usize = 512;
/// How many echoes of each size a turn sends.
pub const DECKS: u8 = 50;
/// The most of them that are accepted.
pub const DECKS_MAX: usize = 64;
/// How many sizes an echo has.
pub const SIZES: usize = 8;
/// The most announcements of one turn, and the most kinds of one.
const ANNOUNCED_MAX: usize = 128;
/// The longest name, in bytes.
const TEXT_MAX: usize = 128;

/// How a machine is joined, as it reads it of its own interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Medium {
    /// By a cable.
    Cable,
    /// Without one.
    Air,
    /// The system does not say, or a word of a newer agent.
    #[default]
    #[serde(other)]
    Unknown,
}

/// The place of a machine on the network its default route goes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    /// Its address there.
    pub address: Ipv4Addr,
    /// How many bits of it name the network.
    pub prefix: u8,
    /// The address of its interface.
    pub hardware: MacAddr,
    /// The gateway.
    pub gateway: Ipv4Addr,
    /// The gateway's own interface: with it, one network is told from another
    /// that uses the same addresses.
    pub gateway_hardware: MacAddr,
    /// How it is joined.
    pub medium: Medium,
    /// The speed of its cable, in Mbit/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u32>,
    /// Whether it is a virtual machine, or a container with a network of its
    /// own: what it sees from there is not the network.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inside: bool,
    /// Whether it reaches this server at an address of that network.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beside_server: bool,
}

impl Seat {
    /// The network, as an operator writes it: `192.0.2.0/24`.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_core::detect::invented::Layout;
    ///
    /// let layout = Layout::two_switches();
    /// assert_eq!(layout.seat("alfa").network(), "192.0.2.0/24");
    /// ```
    #[must_use]
    pub fn network(&self) -> String {
        network_of(self.address, self.prefix)
    }

    /// Whether `address` is on the same network.
    #[must_use]
    pub fn reaches(&self, address: Ipv4Addr) -> bool {
        network_of(address, self.prefix) == self.network()
    }

    fn valid(&self) -> bool {
        (8..=30).contains(&self.prefix)
            && plain_device(self.address)
            && self.reaches(self.gateway)
            && self.gateway != self.address
            && real(self.hardware)
            && real(self.gateway_hardware)
    }
}

/// `address` without the bits after `prefix`, and `prefix`.
fn network_of(address: Ipv4Addr, prefix: u8) -> String {
    let prefix = prefix.min(32);
    let mask = u32::MAX.checked_shl(u32::from(32 - prefix)).unwrap_or(0);
    format!("{}/{prefix}", Ipv4Addr::from(u32::from(address) & mask))
}

/// Whether an address may be that of one device.
fn plain_device(address: Ipv4Addr) -> bool {
    !(address.is_loopback()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_unspecified()
        || address.is_link_local())
}

/// Whether a hardware address is that of one device.
#[must_use]
pub fn real(hardware: MacAddr) -> bool {
    hardware != MacAddr::zero() && hardware.is_unicast()
}

/// A device a machine has met, in its table of neighbours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Neighbour {
    /// Its address.
    pub address: Ipv4Addr,
    /// Its interface.
    pub hardware: MacAddr,
}

/// What a machine sees without sending anything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    /// Where it stands, when it is on a network that can be measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<Seat>,
    /// Whom it has met there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub neighbours: Vec<Neighbour>,
}

/// What a device is, by what it announces of itself or by its part in the
/// network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Kind {
    /// The gateway of the network.
    Router,
    /// A printer or a scanner.
    Printer,
    /// A television, a speaker or another player.
    Media,
    /// A phone or a tablet.
    Phone,
    /// A game console.
    Console,
    /// Something that shares files.
    Storage,
    /// A computer.
    Computer,
    /// A device that hides its address, as phones and notebooks do.
    Portable,
    /// Not known, or a word of a newer agent.
    #[serde(other)]
    Unknown,
}

/// What one device announces of itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Announced {
    /// The name it gives itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What the services it announces say it is, most telling first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<Kind>,
}

/// One turn to measure, given by the server to one machine at a time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Names it in the result.
    pub id: u64,
    /// Whom to time, one after the other.
    pub targets: Vec<Ipv4Addr>,
    /// How many echoes of each size to send to each; with none, only three
    /// small ones, to know who answers.
    pub decks: u8,
    /// Whether to ask the devices to announce themselves too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub names: bool,
}

impl Turn {
    /// How long it may take, in seconds: what each device costs when it
    /// answers all, and some room.
    #[must_use]
    pub fn patience(&self) -> u64 {
        let each = if self.decks == 0 { 2 } else { 14 };
        60 + each * self.targets.len() as u64
    }
}

/// How a device answered a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Answer {
    /// It was timed at every size.
    Timed,
    /// It answers slowly, as a device without a cable does: its place is not
    /// measured.
    Slow,
    /// It answered the small echoes, which was all that was asked.
    Heard,
    /// It answered no echo, but it is there: its hardware address answered.
    Present,
    /// It did not answer at all.
    #[default]
    Silent,
    /// It lost too many echoes to be timed.
    Lossy,
    /// A word of a newer agent.
    #[serde(other)]
    Unknown,
}

/// The times of one device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Burst {
    /// The device.
    pub address: Option<Ipv4Addr>,
    /// How it answered.
    pub answer: Answer,
    /// The sizes of the echoes, in bytes, the smallest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<u16>,
    /// The round-trip times of each size, in tenths of a microsecond.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub times: Vec<Vec<u32>>,
}

impl Burst {
    fn valid(&self) -> bool {
        self.address.is_some_and(plain_device)
            && self.sizes.len() == self.times.len()
            && self.sizes.len() <= SIZES
            && self.sizes.windows(2).all(|two| two[0] < two[1])
            && self.times.iter().all(|times| times.len() <= DECKS_MAX)
    }
}

/// What came of a turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnResult {
    /// The turn.
    pub id: u64,
    /// The times of each device, in the order they were asked for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bursts: Vec<Burst>,
    /// What devices announced of themselves, by address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub announced: Vec<(Ipv4Addr, Announced)>,
    /// Why nothing could be measured from there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// What an agent's heartbeat says of the network, to a server that asks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkReport {
    /// What it sees; absent while it is as it was last told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Look>,
    /// What came of the turn the last answer gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<TurnResult>,
}

impl NetworkReport {
    /// Checks that it is bounded and says what a network can hold.
    ///
    /// # Errors
    ///
    /// The part at fault.
    pub fn validate(&self) -> Result<(), &'static str> {
        if let Some(look) = &self.look {
            if look.seat.as_ref().is_some_and(|seat| !seat.valid()) {
                return Err("network.look.seat is not a place on a network");
            }
            if look.neighbours.len() > NEIGHBOURS_MAX {
                return Err("network.look.neighbours has too many");
            }
        }
        let Some(result) = &self.result else {
            return Ok(());
        };
        if result.bursts.len() > TARGETS_MAX || !result.bursts.iter().all(Burst::valid) {
            return Err("network.result.bursts are not the times of a turn");
        }
        let text = |text: &str| text.len() <= TEXT_MAX && !text.chars().any(char::is_control);
        let said = |(_, one): &(Ipv4Addr, Announced)| {
            one.name.as_deref().is_none_or(text) && one.kinds.len() <= SIZES
        };
        if result.announced.len() > ANNOUNCED_MAX || !result.announced.iter().all(said) {
            return Err("network.result.announced is not a list of names");
        }
        if !result.failed.as_deref().is_none_or(text) {
            return Err("network.result.failed is not a short text");
        }
        Ok(())
    }
}

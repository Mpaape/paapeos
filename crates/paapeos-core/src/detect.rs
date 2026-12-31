//! The network that measures itself (ADR 94): which devices are joined at the
//! same point, decided from measurements given as data. Nothing here reads a
//! clock, a socket or a file.
//!
//! A device that stores a frame before it passes it on adds the time the frame
//! takes on the next cable. So the time of an echo grows with its size by the
//! number of such devices on the way, and by what the two machines at the ends
//! cost. [`slopes`] reads that growth from the times of one sender. [`fit`]
//! finds the splits of the devices that the growths of every sender ask for:
//! each split is an edge of the tree, and what the machines cost cancels.
//! [`memory`] keeps the last rounds, pools them, and says what moved.
//! [`points`] turns a fit into the meeting points that a map draws.
//!
//! What can be said is less than what a map would like to say, and the words
//! of this module keep to it:
//!
//! - Two devices are joined **at the same point**, or are not. Never "on the
//!   same switch": a switch that serves one device alone or only devices
//!   that do not measure, or a cable faster than 1 Gb/s between two switches,
//!   is not seen.
//! - How many cables or switches are between two points is never said.
//! - Nothing is said before three rounds are pooled, nor when the measurements
//!   do not agree with each other.
//! - From outside, "has a cable" and "has none" are only likely.
//!
//! # Examples
//!
//! ```
//! use paapeos_core::detect::invented::Layout;
//! use paapeos_core::detect::memory::Memory;
//! use paapeos_core::detect::fit::Verdict;
//!
//! // Two switches: a router and a desk on the first, three machines on the other.
//! let layout = Layout::two_switches();
//! let mut memory = Memory::default();
//! for round in 0..3 {
//!     memory.hear(layout.round(round, 1_000 + round * 600));
//! }
//! let found = memory.found();
//! let [one, other] = [layout.device("alfa"), layout.device("beta")];
//! assert_eq!(found.fit.verdict(one, other), Verdict::Together);
//! assert_eq!(found.fit.verdict(one, layout.device("edge")), Verdict::Apart);
//! ```

pub mod fit;
pub mod invented;
pub mod memory;
pub mod points;
pub mod report;
pub mod slopes;

#[cfg(test)]
mod tests;

pub use mac_addr::MacAddr;

use report::{Look, Seat, Turn, TurnResult};

/// Something that can look at the network it is on and time echoes across it:
/// the server itself, when it stands on the network and not inside a virtual
/// machine or a container.
#[async_trait::async_trait]
pub trait Eye: Send + Sync {
    /// Where it stands and whom it has met. No packet is sent.
    async fn look(&self) -> Look;

    /// Carries out `turn` from `seat`.
    async fn measure(&self, seat: &Seat, turn: &Turn) -> TurnResult;
}

//! One echo to one device, and how long its answer took.

#[cfg(target_os = "linux")]
#[path = "echo/linux.rs"]
mod system;
#[cfg(windows)]
#[path = "echo/windows.rs"]
mod system;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "echo/none.rs"]
mod system;

pub(crate) use system::Pinger;

use std::time::Duration;

/// Sends echoes to one device.
pub(crate) trait Echo {
    /// How long the answer to an echo of `size` bytes took; none when none
    /// came within `wait`.
    fn echo(&mut self, size: u16, wait: Duration) -> Option<Duration>;

    /// The largest echo that crosses the way there uncut, in bytes.
    fn largest(&self) -> u16;
}

/// What an echo adds to the bytes it carries: the headers of IP and of ICMP.
#[cfg(any(target_os = "linux", windows))]
const HEADERS: u16 = 28;

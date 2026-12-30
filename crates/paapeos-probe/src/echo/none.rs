//! Systems nothing is measured from.

use super::Echo;
use std::net::Ipv4Addr;
use std::time::Duration;

pub(crate) struct Pinger;

impl Pinger {
    /// # Errors
    ///
    /// Always: this system is not measured from.
    pub(crate) fn to(_: Ipv4Addr) -> Result<Pinger, String> {
        Err("nothing is measured from this system".to_string())
    }
}

impl Echo for Pinger {
    fn echo(&mut self, _: u16, _: Duration) -> Option<Duration> {
        None
    }

    fn largest(&self) -> u16 {
        0
    }
}

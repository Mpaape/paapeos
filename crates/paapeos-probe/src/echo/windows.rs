//! The system's own echo, which any account may send. It has no time of the
//! kernel's: the program's clock is read before and after.

use super::{Echo, HEADERS};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};
use winping::Buffer;

/// What an Ethernet network carries at once. A larger echo than the way takes
/// is refused, never cut.
const WHOLE: u16 = 1500;

pub(crate) struct Pinger {
    system: winping::Pinger,
    target: Ipv4Addr,
    buffer: Buffer,
}

impl Pinger {
    /// Echoes to `target`.
    ///
    /// # Errors
    ///
    /// When the system refuses to send any.
    pub(crate) fn to(target: Ipv4Addr) -> Result<Pinger, String> {
        let mut system =
            winping::Pinger::new_v4().ok_or_else(|| "no echo can be sent".to_string())?;
        system.set_df(true);
        Ok(Pinger {
            system,
            target,
            buffer: Buffer::new(),
        })
    }
}

impl Echo for Pinger {
    fn echo(&mut self, size: u16, wait: Duration) -> Option<Duration> {
        self.buffer.request_data.resize(usize::from(size), 0);
        self.system
            .set_timeout(u32::try_from(wait.as_millis()).unwrap_or(u32::MAX));
        let begun = Instant::now();
        self.system.send4(self.target, &mut self.buffer).ok()?;
        Some(begun.elapsed())
    }

    fn largest(&self) -> u16 {
        WHOLE - HEADERS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_answers_itself() {
        let mut pinger = Pinger::to(Ipv4Addr::LOCALHOST).unwrap();
        let took = pinger.echo(56, Duration::from_secs(1));
        assert!(took.is_some_and(|took| took < Duration::from_secs(1)));
    }
}

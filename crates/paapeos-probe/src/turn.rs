//! One turn: the devices the server named, timed one after the other.

use crate::echo::{Echo, Pinger};
use crate::table::neighbours;
use paapeos_core::detect::report::{
    Answer, Burst, Seat, Turn, TurnResult, DECKS_MAX, SIZES, TARGETS_MAX,
};
use std::net::Ipv4Addr;
use std::time::{Duration, Instant};

/// The echo that wakes both ends, and the smallest that is timed, in bytes.
const SMALL: u16 = 56;
/// The largest that is timed where the way carries it, in bytes.
const LARGE: u16 = 1456;
/// The time from one timed echo to the next: under a hundred packets a second.
const GAP: Duration = Duration::from_millis(21);
/// How long an answer is awaited, and how long once a device is slow.
const WAIT: Duration = Duration::from_millis(250);
const WAIT_SLOW: Duration = Duration::from_secs(1);
/// How many echoes without an answer make a device silent.
const SILENT: usize = 6;
/// After how many answers a device is judged slow, by what its middle answer
/// takes, and how many echoes it gets then.
const JUDGED: usize = 20;
const SLOW: Duration = Duration::from_millis(2);
const SLOW_ECHOES: usize = 64;
/// How many echoes a turn that only asks who answers sends.
const HEARD: usize = 3;
/// How long the system takes to give up on a neighbour that is gone.
const GONE: Duration = Duration::from_secs(9);

/// The sizes to time, up to the largest that crosses the way uncut.
fn sizes(largest: u16) -> [u16; SIZES] {
    let largest = largest.clamp(SMALL, LARGE);
    let steps = u16::try_from(SIZES - 1).unwrap_or(1);
    let step = (largest - SMALL) / steps;
    let mut sizes: [u16; SIZES] =
        std::array::from_fn(|at| SMALL + step * u16::try_from(at).unwrap_or(0));
    sizes[SIZES - 1] = largest;
    sizes
}

/// In tenths of a microsecond.
fn tenths(took: Duration) -> u32 {
    u32::try_from(took.as_nanos() / 100).unwrap_or(u32::MAX)
}

/// The smallest echoes of one device, only to know whether it answers.
fn heard(echo: &mut dyn Echo, address: Ipv4Addr) -> Burst {
    let times: Vec<u32> = (0..HEARD)
        .filter_map(|_| echo.echo(SMALL, WAIT).map(tenths))
        .collect();
    if times.is_empty() {
        return silent(address);
    }
    Burst {
        address: Some(address),
        answer: Answer::Heard,
        sizes: vec![SMALL],
        times: vec![times],
    }
}

fn silent(address: Ipv4Addr) -> Burst {
    Burst {
        address: Some(address),
        ..Burst::default()
    }
}

/// Times one device: `decks` echoes of each size, in an order drawn for each
/// deck, each after a small one that both ends wake for.
fn timed(echo: &mut dyn Echo, address: Ipv4Addr, decks: usize) -> Burst {
    let sizes = sizes(echo.largest());
    let mut times: Vec<Vec<u32>> = vec![Vec::new(); SIZES];
    let mut dice = fastrand::Rng::new();
    let (mut total, mut wait) = (SIZES * decks, WAIT);
    let (mut sent, mut lost, mut slow) = (0, 0, false);
    let mut first: Vec<Duration> = Vec::new();
    let mut deck: Vec<usize> = Vec::new();
    while sent < total {
        if deck.is_empty() {
            deck = (0..SIZES).collect();
            dice.shuffle(&mut deck);
        }
        let Some(size) = deck.pop() else { break };
        let begun = Instant::now();
        let _ = echo.echo(SMALL, wait);
        match echo.echo(sizes[size], wait) {
            Some(took) => {
                times[size].push(tenths(took));
                if first.len() < JUDGED {
                    first.push(took);
                }
            }
            None => lost += 1,
        }
        sent += 1;
        if sent == SILENT && first.is_empty() {
            return silent(address);
        }
        if sent == JUDGED && !first.is_empty() {
            first.sort_unstable();
            if first[first.len() / 2] > SLOW {
                (slow, wait) = (true, WAIT_SLOW);
                total = total.min(SLOW_ECHOES);
            }
        }
        if lost > 40 && lost > sent / 2 {
            break;
        }
        std::thread::sleep(GAP.saturating_sub(begun.elapsed()));
    }
    let answer = if slow {
        Answer::Slow
    } else if lost > sent / 2 || sizes[SIZES - 1] > echo.largest() {
        // Or the way grew narrower meanwhile, and the largest was cut.
        Answer::Lossy
    } else {
        Answer::Timed
    };
    Burst {
        address: Some(address),
        answer,
        sizes: sizes.to_vec(),
        times,
    }
}

/// Carries out `turn` from `seat`. It blocks for as long as the turn takes:
/// about nine seconds for each device that answers.
#[must_use]
pub fn measure(seat: &Seat, turn: &Turn) -> TurnResult {
    let mut out = TurnResult {
        id: turn.id,
        ..TurnResult::default()
    };
    let decks = usize::from(turn.decks).min(DECKS_MAX);
    let mut silent_at = None;
    for target in turn.targets.iter().copied().take(TARGETS_MAX) {
        // Only the network the machine stands on is ever measured.
        if !seat.reaches(target) || target == seat.address {
            continue;
        }
        let burst = match Pinger::to(target) {
            Ok(mut pinger) if decks == 0 => heard(&mut pinger, target),
            Ok(mut pinger) => timed(&mut pinger, target, decks),
            Err(why) => {
                out.failed = Some(why);
                return out;
            }
        };
        if burst.answer == Answer::Silent {
            silent_at = Some(Instant::now());
        }
        out.bursts.push(burst);
    }
    #[cfg(any(target_os = "linux", windows))]
    if turn.names {
        out.announced = crate::names::announced(seat);
    }
    // One that answers no echo may still be there: the system asked for its
    // hardware address, and by now has given up on one that is gone.
    if let Some(at) = silent_at {
        std::thread::sleep(GONE.saturating_sub(at.elapsed()));
        let met = neighbours(seat);
        for burst in &mut out.bursts {
            let there = met.iter().any(|one| Some(one.address) == burst.address);
            if burst.answer == Answer::Silent && there {
                burst.answer = Answer::Present;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A device that answers in `took`, all but every `lost`th echo.
    struct Device {
        took: Duration,
        lost: usize,
        sent: usize,
        largest: u16,
    }

    impl Echo for Device {
        fn echo(&mut self, size: u16, _: Duration) -> Option<Duration> {
            assert!(size <= self.largest, "an echo that would be cut");
            self.sent += 1;
            let grows = Duration::from_nanos(u64::from(size) * 50);
            (!self.sent.is_multiple_of(self.lost)).then(|| self.took + grows)
        }

        fn largest(&self) -> u16 {
            self.largest
        }
    }

    fn device(took: u64, lost: usize) -> Device {
        Device {
            took: Duration::from_micros(took),
            lost,
            sent: 0,
            largest: 1472,
        }
    }

    const ADDRESS: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);

    #[test]
    fn a_device_is_timed_at_every_size() {
        let burst = timed(&mut device(100, 0), ADDRESS, 3);
        assert_eq!(burst.answer, Answer::Timed);
        assert_eq!(burst.sizes, [56, 256, 456, 656, 856, 1056, 1256, 1456]);
        assert!(burst.times.iter().all(|times| times.len() == 3));
        assert_eq!(burst.times[0][0], 1028);
    }

    #[test]
    fn a_slow_one_gets_few_echoes_and_a_silent_one_fewer() {
        let mut slow = device(3000, 0);
        assert_eq!(timed(&mut slow, ADDRESS, 50).answer, Answer::Slow);
        assert_eq!(slow.sent, 2 * SLOW_ECHOES);
        let mut gone = device(100, 1);
        let burst = timed(&mut gone, ADDRESS, 50);
        assert_eq!((burst.answer, gone.sent), (Answer::Silent, 2 * SILENT));
        assert_eq!(heard(&mut device(100, 1), ADDRESS).answer, Answer::Silent);
        let burst = heard(&mut device(100, 2), ADDRESS);
        assert_eq!((burst.answer, burst.times[0].len()), (Answer::Heard, 2));
    }

    #[test]
    fn no_echo_is_larger_than_the_way_carries() {
        let mut narrow = device(100, 0);
        narrow.largest = 1422;
        let burst = timed(&mut narrow, ADDRESS, 2);
        assert_eq!(burst.sizes.last(), Some(&1422));
        assert_eq!(sizes(0), [56; SIZES]);
    }

    #[test]
    fn nothing_outside_the_network_is_asked() {
        let seat = paapeos_core::detect::invented::Layout::two_switches().seat("alfa");
        let turn = Turn {
            id: 4,
            targets: vec![Ipv4Addr::new(198, 51, 100, 7), seat.address],
            decks: 50,
            names: false,
        };
        let out = measure(&seat, &turn);
        assert_eq!((out.id, out.bursts.len(), out.failed), (4, 0, None));
    }
}

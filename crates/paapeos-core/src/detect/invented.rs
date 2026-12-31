//! Invented networks, and the times their devices would answer in: for tests
//! and for the lab of the interface. No address, name or number of it is of a
//! real network.

use super::fit::{Reading, HOP};
use super::memory::{Growth, Round};
use super::report::{Answer, Burst, Medium, Neighbour, Seat, DECKS, SIZES};
use super::slopes::REPLICAS;
use super::MacAddr;
use std::net::Ipv4Addr;

/// The sizes of the echoes, in bytes.
const BYTES: [u16; SIZES] = [56, 256, 456, 656, 856, 1056, 1256, 1456];

/// One device of an invented network.
#[derive(Debug, Clone)]
pub struct Device {
    /// Its name.
    pub name: &'static str,
    /// The switch, or the router, its cable goes to.
    pub at: &'static str,
    /// Whether a program there measures.
    pub sends: bool,
    /// Whether it answers echoes.
    pub answers: bool,
    /// What sending and answering cost it, in microseconds.
    pub costs: [f64; 2],
    /// How much its times are disturbed, in microseconds.
    pub noise: f64,
}

/// A place where cables meet, what it is joined to and how much further that
/// is, in microseconds.
type Place = (&'static str, Option<(&'static str, f64)>);

/// An invented network.
#[derive(Debug, Clone)]
pub struct Layout {
    /// The places where cables meet.
    pub places: Vec<Place>,
    /// The devices, the router first.
    pub devices: Vec<Device>,
}

/// One value of the bell curve round nothing, of a width of one.
fn bell(dice: &mut fastrand::Rng) -> f64 {
    let (far, turn) = (1.0 - dice.f64(), dice.f64());
    (-2.0 * far.ln()).sqrt() * (std::f64::consts::TAU * turn).cos()
}

impl Layout {
    /// A router and a desk computer on one switch; three machines and a
    /// storage server on another, with a third between the two.
    #[must_use]
    pub fn two_switches() -> Layout {
        let device = |name, at, sends, answers, costs, noise| Device {
            name,
            at,
            sends,
            answers,
            costs,
            noise,
        };
        Layout {
            places: vec![("hall", None), ("rack", Some(("hall", 2.0 * HOP)))],
            devices: vec![
                device("edge", "hall", false, true, [0.0, 10.0], 3.0),
                device("desk", "hall", true, false, [60.0, 0.0], 5.0),
                device("alfa", "rack", true, true, [34.0, 48.0], 3.0),
                device("beta", "rack", true, true, [35.0, 47.0], 3.0),
                device("gama", "rack", true, true, [33.0, 48.0], 3.0),
                device("vault", "rack", true, true, [26.0, 38.0], 3.0),
            ],
        }
    }

    /// The same network with one device more, that runs nothing.
    #[must_use]
    pub fn with(mut self, name: &'static str, at: &'static str) -> Layout {
        self.devices.push(Device {
            name,
            at,
            sends: false,
            answers: true,
            costs: [0.0, 44.0],
            noise: 3.0,
        });
        self
    }

    /// The same network without `name`: it was turned off.
    #[must_use]
    pub fn without(mut self, name: &str) -> Layout {
        self.devices.retain(|one| one.name != name);
        self
    }

    /// The same network, with the cable of `name` moved to `at`.
    #[must_use]
    pub fn moved(mut self, name: &str, at: &'static str) -> Layout {
        for one in self.devices.iter_mut().filter(|one| one.name == name) {
            one.at = at;
        }
        self
    }

    fn find(&self, name: &str) -> Option<&Device> {
        self.devices.iter().find(|one| one.name == name)
    }

    /// The last number of the addresses of `name`: always the same one.
    fn number(name: &str) -> u8 {
        name.bytes()
            .fold(7u8, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte))
            % 200
            + 10
    }

    /// The hardware address of `name`.
    #[must_use]
    pub fn device(&self, name: &str) -> MacAddr {
        MacAddr::new(0x00, 0x00, 0x5e, 0x00, 0x53, Self::number(name))
    }

    /// The address of `name`.
    #[must_use]
    pub fn address(&self, name: &str) -> Ipv4Addr {
        Ipv4Addr::new(192, 0, 2, Self::number(name))
    }

    /// Where `name` stands, as its program would say.
    #[must_use]
    pub fn seat(&self, name: &str) -> Seat {
        let gateway = self.devices.first().map_or("edge", |first| first.name);
        Seat {
            address: self.address(name),
            prefix: 24,
            hardware: self.device(name),
            gateway: self.address(gateway),
            gateway_hardware: self.device(gateway),
            medium: Medium::Cable,
            speed: Some(1000),
            inside: false,
            beside_server: true,
        }
    }

    /// Whom `name` has met: every other device.
    #[must_use]
    pub fn neighbours(&self, name: &str) -> Vec<Neighbour> {
        let others = self.devices.iter().filter(|one| one.name != name);
        others
            .map(|one| Neighbour {
                address: self.address(one.name),
                hardware: self.device(one.name),
            })
            .collect()
    }

    /// The name of the device at `address`.
    #[must_use]
    pub fn at(&self, address: Ipv4Addr) -> Option<&'static str> {
        let named = |one: &&Device| self.address(one.name) == address;
        self.devices.iter().find(named).map(|one| one.name)
    }

    /// How far two places are from each other, in microseconds.
    #[must_use]
    pub fn between(&self, a: &str, b: &str) -> f64 {
        let up = |mut at: &'static str| {
            let mut way = vec![(at, 0.0)];
            let mut far = 0.0;
            while let Some((_, Some((next, more)))) = self.places.iter().find(|one| one.0 == at) {
                far += more;
                at = *next;
                way.push((at, far));
            }
            way
        };
        let name = |one: &str| self.places.iter().find(|p| p.0 == one).map_or("", |p| p.0);
        let (a, b) = (up(name(a)), up(name(b)));
        let meets = a.iter().filter_map(|(place, far)| {
            let other = b.iter().find(|(other, _)| other == place)?;
            Some(far + other.1)
        });
        meets.fold(f64::INFINITY, f64::min)
    }

    /// The growth from `a` to `x`, without a disturbance.
    fn growth(&self, a: &Device, x: &Device) -> f64 {
        a.costs[0] + x.costs[1] + self.between(a.at, x.at)
    }

    /// Every pair that can be timed.
    fn pairs(&self) -> impl Iterator<Item = (&Device, &Device)> {
        let senders = self.devices.iter().filter(|one| one.sends);
        senders.flat_map(move |a| {
            let targets = self.devices.iter().filter(|one| one.answers);
            targets
                .filter(move |x| x.name != a.name)
                .map(move |x| (a, x))
        })
    }

    /// The growths of `rounds` rounds pooled, disturbed as real ones are.
    pub fn readings(&self, dice: &mut fastrand::Rng, rounds: u32) -> Vec<Reading> {
        let pairs = self.pairs().map(|(a, x)| {
            let wide = a.noise.hypot(x.noise) / f64::from(rounds).sqrt();
            let us = self.growth(a, x) + bell(dice) * wide + bell(dice) * 1.5;
            Reading {
                from: self.device(a.name),
                to: self.device(x.name),
                us,
                replicas: (0..REPLICAS).map(|_| us + bell(dice) * wide).collect(),
                rounds,
            }
        });
        pairs.collect()
    }

    /// One round, ended at `at`, as growths.
    #[must_use]
    pub fn growths(&self, seed: u64, at: u64) -> Round {
        let mut dice = fastrand::Rng::with_seed(seed);
        #[expect(clippy::cast_possible_truncation, reason = "microseconds of an echo")]
        let short = |us: f64| us as f32;
        let readings = self.readings(&mut dice, 1);
        Round {
            at,
            growths: readings
                .into_iter()
                .map(|one| Growth {
                    from: one.from,
                    to: one.to,
                    us: short(one.us),
                    replicas: one.replicas.into_iter().map(short).collect(),
                })
                .collect(),
            floors: Vec::new(),
        }
    }

    /// The times `to` would answer `from` in.
    #[must_use]
    pub fn burst(&self, from: &str, to: &str, seed: u64) -> Burst {
        let address = Some(self.address(to));
        let (Some(a), Some(x)) = (self.find(from), self.find(to)) else {
            return Burst {
                address,
                ..Burst::default()
            };
        };
        if !x.answers {
            return Burst {
                address,
                answer: Answer::Present,
                ..Burst::default()
            };
        }
        let mix = u64::from(Self::number(from)) * 256 + u64::from(Self::number(to));
        let mut dice = fastrand::Rng::with_seed(seed * 65_536 + mix);
        let grows = self.growth(a, x) / super::slopes::SPAN;
        // Most times are close to the least, and a few are much longer.
        let late = 3.0 * a.noise.hypot(x.noise);
        let mut time = |size: u16| {
            let us = 90.0 + grows * f64::from(size) - (1.0 - dice.f64()).ln() * late;
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "tenths of a microsecond of an echo"
            )]
            let tenths = (us * 10.0) as u32;
            tenths
        };
        Burst {
            address,
            answer: Answer::Timed,
            sizes: BYTES.to_vec(),
            times: BYTES
                .iter()
                .map(|size| (0..DECKS).map(|_| time(*size)).collect())
                .collect(),
        }
    }

    /// One round, ended at `at`, read from the times.
    #[must_use]
    pub fn round(&self, seed: u64, at: u64) -> Round {
        let mut round = Round {
            at,
            ..Round::default()
        };
        for a in self.devices.iter().filter(|one| one.sends) {
            let bursts: Vec<(MacAddr, Burst)> = self
                .pairs()
                .filter(|(from, _)| from.name == a.name)
                .map(|(_, x)| (self.device(x.name), self.burst(a.name, x.name, seed)))
                .collect();
            let bursts: Vec<(MacAddr, &Burst)> =
                bursts.iter().map(|(to, burst)| (*to, burst)).collect();
            round.add(self.device(a.name), &bursts);
        }
        round
    }
}

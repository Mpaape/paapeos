//! One network: who measures it, the round that goes on, and its devices.

use super::view::{SeenMove, SeenNetwork};
use super::{Caller, Pace, Watcher};
use paapeos_core::detect::memory::{Memory, Move, Round};
use paapeos_core::detect::report::{
    Announced, Answer, Burst, Medium, Neighbour, Seat, Turn, TurnResult, DECKS, TARGETS_MAX,
};
use paapeos_core::detect::MacAddr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

/// A watcher that was not heard for this long is not asked, in seconds.
const HEARD_WITHIN: u64 = 180;
/// One that could not measure is not asked again for this long, in seconds.
const FAILED_FOR: u64 = 3600;
/// A neighbour that nobody has met for this long is not timed, in seconds.
const MET_WITHIN: u64 = 1800;
/// A device that answers again after this long is new to the round, in
/// seconds.
const BACK_AFTER: u64 = 3600;
/// How many times in a row a device does not answer before it is absent.
pub(super) const MISSED: u32 = 3;
/// How long a device that is gone is remembered, in seconds.
const REMEMBERED: u64 = 30 * 86_400;
/// How often the devices are asked for their names, in seconds.
const NAMES_EVERY: u64 = 1200;
/// How many rounds make a network known.
const SETTLED: u32 = 6;
/// The most addresses kept of one device.
const ADDRESSES_MAX: usize = 8;
/// The most devices kept of one network. Whoever is on a network can fill the
/// tables of its neighbours with addresses nobody answers at.
pub(super) const DEVICES_KEPT: usize = 256;

/// A device of the network, by its hardware address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Device {
    pub hardware: MacAddr,
    /// Its addresses, the one it is timed at first.
    pub addresses: Vec<Ipv4Addr>,
    /// When a watcher last met it.
    met: u64,
    /// When it last answered.
    pub answered: Option<u64>,
    /// How many times in a row it did not answer.
    pub missed: u32,
    /// How it answered the last round.
    pub answer: Answer,
    #[serde(default)]
    pub announced: Announced,
}

/// What of a network outlives the server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Kept {
    /// Its addresses, as `192.0.2.0/24`.
    pub prefix: String,
    pub gateway: Option<Neighbour>,
    pub devices: Vec<Device>,
    pub memory: Memory,
    /// When the last round ended, and the last look at who answers.
    last: [u64; 2],
    /// How many rounds ended since it was new or something moved.
    since_new: u32,
    /// When the devices were last asked for their names.
    named: u64,
}

/// A watcher and where it stands.
#[derive(Debug, Clone)]
pub(super) struct Seen {
    pub name: Option<String>,
    pub seat: Seat,
    able: bool,
    heard: u64,
    failed: u64,
}

/// A round, or a look at who answers, that goes on.
#[derive(Debug, Default)]
struct Running {
    /// Whether the devices are timed.
    timed: bool,
    left: Vec<Watcher>,
    /// Whose turn it is, and until when it is awaited.
    given: Option<(Watcher, Turn, u64)>,
    round: Round,
    /// How each device answered, the best of all watchers.
    answers: BTreeMap<MacAddr, Answer>,
}

/// One network that is measured.
#[derive(Debug, Default)]
pub(super) struct Network {
    kept: Kept,
    seen: BTreeMap<Watcher, Seen>,
    running: Option<Running>,
    /// Whether something came that asks for a round before its time.
    stirred: bool,
    /// Whether what is kept changed since it was last asked.
    dirty: bool,
    turns: u64,
}

/// How much an answer says, to keep the best of several.
fn worth(answer: Answer) -> u8 {
    match answer {
        Answer::Timed => 5,
        Answer::Slow => 4,
        Answer::Heard | Answer::Lossy => 3,
        Answer::Present => 2,
        _ => 0,
    }
}

impl Network {
    pub(super) fn of(kept: Kept) -> Network {
        Network {
            kept,
            ..Network::default()
        }
    }

    pub(super) fn kept(&self) -> &Kept {
        &self.kept
    }

    pub(super) fn seen(&self) -> impl Iterator<Item = &Seen> {
        self.seen.values()
    }

    /// Whether it was found beside the server before.
    pub(super) fn ours(&self) -> bool {
        self.kept.gateway.is_some()
    }

    pub(super) fn has(&self, watcher: Watcher) -> bool {
        self.seen.contains_key(&watcher)
    }

    /// Whether what is kept changed since the last time this was asked.
    pub(super) fn changed(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    pub(super) fn leave(&mut self, watcher: Watcher) {
        self.seen.remove(&watcher);
    }

    pub(super) fn saw(&mut self, caller: &Caller<'_>, now: u64) {
        if let Some(seen) = self.seen.get_mut(&caller.watcher) {
            seen.heard = now;
            seen.able = caller.able;
            seen.name = caller.name.map(str::to_string);
        }
    }

    /// Takes what `caller` sees from `seat`.
    pub(super) fn look(&mut self, caller: &Caller<'_>, seat: Seat, met: &[Neighbour], now: u64) {
        let gateway = Neighbour {
            address: seat.gateway,
            hardware: seat.gateway_hardware,
        };
        if self.kept.gateway != Some(gateway) {
            self.kept.gateway = Some(gateway);
            self.kept.prefix = seat.network();
            self.dirty = true;
        }
        let own = Neighbour {
            address: seat.address,
            hardware: seat.hardware,
        };
        for one in [own, gateway].iter().chain(met) {
            if seat.reaches(one.address) {
                self.meet(*one, now);
            }
        }
        // One that measures is there, whether or not it answers others.
        self.answered(seat.hardware, now);
        let failed = self.seen.get(&caller.watcher).map_or(0, |one| one.failed);
        self.seen.insert(
            caller.watcher,
            Seen {
                name: caller.name.map(str::to_string),
                seat,
                able: caller.able,
                heard: now,
                failed,
            },
        );
    }

    /// Somebody has `one` in its table.
    fn meet(&mut self, one: Neighbour, now: u64) {
        // An address is one device's at a time: of the one met there last.
        for other in &mut self.kept.devices {
            if other.hardware != one.hardware && other.addresses.contains(&one.address) {
                other.addresses.retain(|held| *held != one.address);
                self.dirty = true;
            }
        }
        if let Some(device) = self.device(one.hardware) {
            device.met = now;
            if !device.addresses.contains(&one.address) {
                device.addresses.push(one.address);
                if device.addresses.len() > ADDRESSES_MAX {
                    device.addresses.remove(0);
                }
                self.dirty = true;
            }
            return;
        }
        if self.kept.devices.len() >= DEVICES_KEPT {
            // One that never answered makes room first, then one that is
            // gone, the one heard of longest ago; never the gateway.
            let gateway = self.kept.gateway.map(|gateway| gateway.hardware);
            let spare = self.kept.devices.iter().enumerate().filter(|(_, held)| {
                let gone = held.answered.is_none() || held.missed >= MISSED;
                gone && Some(held.hardware) != gateway
            });
            let spare = spare
                .min_by_key(|(_, held)| {
                    (held.answered.is_some(), held.answered.unwrap_or(held.met))
                })
                .map(|(at, _)| at);
            // Where every device answers there is no room for one more.
            let Some(spare) = spare else {
                return;
            };
            self.kept.devices.remove(spare);
        }
        self.kept.devices.push(Device {
            hardware: one.hardware,
            addresses: vec![one.address],
            met: now,
            answered: None,
            missed: 0,
            answer: Answer::Unknown,
            announced: Announced::default(),
        });
        // It asks for a round once it answers: an address in a table is not
        // yet a device.
        self.dirty = true;
    }

    fn device(&mut self, hardware: MacAddr) -> Option<&mut Device> {
        let mut all = self.kept.devices.iter_mut();
        all.find(|one| one.hardware == hardware)
    }

    fn answered(&mut self, hardware: MacAddr, now: u64) {
        let Some(device) = self.device(hardware) else {
            return;
        };
        let away = device.answered.map_or(0, |last| now.saturating_sub(last));
        let back = device.missed > 0 && away >= BACK_AFTER;
        let new = device.answered.is_none();
        device.answered = Some(now);
        device.missed = 0;
        // One without a cable comes and goes, and has no place to find.
        if (back || new) && device.answer != Answer::Slow {
            self.stirred = true;
        }
    }

    /// The turn `watcher` has now.
    pub(super) fn turn(&self, watcher: Watcher) -> Option<Turn> {
        let (given, turn, _) = self.running.as_ref()?.given.as_ref()?;
        (*given == watcher).then(|| turn.clone())
    }

    /// The watchers that may be asked now: on a cable, heard lately, and only
    /// one for each interface.
    fn able(&self, now: u64) -> Vec<Watcher> {
        let mut interfaces = BTreeSet::new();
        // The machines first: the server and its agent may be one computer.
        let all = self.seen.iter().rev();
        all.filter(|(_, one)| {
            one.able
                && one.seat.medium == Medium::Cable
                && now.saturating_sub(one.heard) <= HEARD_WITHIN
                && (one.failed == 0 || now.saturating_sub(one.failed) >= FAILED_FOR)
        })
        .filter(|(_, one)| interfaces.insert(one.seat.hardware))
        .map(|(watcher, _)| *watcher)
        .collect()
    }

    /// Where `device` is timed: where it says it is, when it says so.
    pub(super) fn address(&self, device: &Device) -> Option<Ipv4Addr> {
        let mut seats = self.seen.values().map(|one| &one.seat);
        let own = seats.find(|seat| seat.hardware == device.hardware);
        let gateway = self.kept.gateway;
        let gateway = gateway.filter(|one| one.hardware == device.hardware);
        own.map(|seat| seat.address)
            .or_else(|| gateway.map(|one| one.address))
            .or_else(|| device.addresses.first().copied())
    }

    /// Whom `watcher` times: those that measure, the gateway, then what was
    /// met lately: what answered last time first, and what never answered
    /// after what is known, so that addresses nobody answers at take the turn
    /// of no device.
    fn targets(&self, watcher: Watcher, now: u64) -> Vec<Ipv4Addr> {
        let own = self.seen.get(&watcher).map(|one| one.seat.hardware);
        let watch: BTreeSet<MacAddr> = self.seen.values().map(|one| one.seat.hardware).collect();
        let gateway = self.kept.gateway.map(|one| one.hardware);
        let devices = self.kept.devices.iter();
        let mut all: Vec<&Device> = devices
            .filter(|one| Some(one.hardware) != own)
            .filter(|one| now.saturating_sub(one.met) <= MET_WITHIN)
            .collect();
        all.sort_by_key(|one| {
            let part = if watch.contains(&one.hardware) {
                0
            } else if Some(one.hardware) == gateway {
                1
            } else {
                let known = if one.answered.is_some() {
                    0
                } else {
                    MISSED + 1
                };
                2 + known + one.missed.min(MISSED)
            };
            (part, one.hardware)
        });
        let addresses = all.into_iter().filter_map(|one| self.address(one));
        addresses.take(TARGETS_MAX).collect()
    }

    /// What is due now: whether to time the devices, or only to ask who
    /// answers. With one watcher no place can be measured.
    fn due(&self, pace: &Pace, watchers: usize, now: u64) -> Option<bool> {
        if watchers == 0 {
            return None;
        }
        let [round, presence] = self.kept.last;
        let new = self.kept.since_new < SETTLED || self.stirred || self.kept.memory.doubts();
        let wait = if new { pace.first } else { pace.settled };
        if watchers > 1 && now >= round.saturating_add(wait) {
            return Some(true);
        }
        let last = presence.max(round);
        (now >= last.saturating_add(pace.presence)).then_some(false)
    }

    /// Ends what is over, begins what is due and gives the next turn. Answers
    /// what moved, each move once.
    pub(super) async fn advance(&mut self, pace: &Pace, now: u64) -> Vec<SeenMove> {
        let late = self.running.as_mut().and_then(|running| {
            let late = running.given.take_if(|(.., until)| now > *until)?;
            Some(late.0)
        });
        if let Some(watcher) = late {
            tracing::warn!(?watcher, "a turn to measure the network was not answered");
            if let Some(seen) = self.seen.get_mut(&watcher) {
                seen.failed = now;
            }
        }
        let over = self
            .running
            .take_if(|one| one.given.is_none() && one.left.is_empty());
        let moves = match over {
            Some(over) => self.end(over, now).await,
            None => Vec::new(),
        };
        if self.running.is_none() {
            let mut able = self.able(now);
            if let Some(timed) = self.due(pace, able.len(), now) {
                if timed {
                    self.stirred = false;
                } else {
                    // Another one each time.
                    let next = usize::try_from(self.turns).unwrap_or(0) % able.len();
                    able = vec![able[next]];
                }
                self.running = Some(Running {
                    timed,
                    left: able,
                    ..Running::default()
                });
            }
        }
        self.give(now);
        moves
    }

    /// Gives the next watcher its turn, when nobody has one.
    fn give(&mut self, now: u64) {
        while let Some(running) = self.running.as_mut().filter(|one| one.given.is_none()) {
            let Some(watcher) = running.left.pop() else {
                return;
            };
            let decks = if running.timed { DECKS } else { 0 };
            let targets = self.targets(watcher, now);
            if targets.is_empty() || !self.has(watcher) {
                continue;
            }
            self.turns += 1;
            let named = self.kept.named;
            let turn = Turn {
                // Never one of before a restart.
                id: now * 1000 + self.turns % 1000,
                targets,
                decks,
                names: named == 0 || now.saturating_sub(named) >= NAMES_EVERY,
            };
            let until = now + turn.patience();
            if let Some(running) = &mut self.running {
                running.given = Some((watcher, turn, until));
            }
        }
    }

    /// Takes what came of the turn of `watcher`.
    pub(super) fn take(&mut self, watcher: Watcher, result: TurnResult, now: u64) {
        let Some(running) = &mut self.running else {
            return;
        };
        let given = running
            .given
            .take_if(|(whose, turn, _)| *whose == watcher && turn.id == result.id);
        let (Some((_, turn, _)), Some(seen)) = (given, self.seen.get_mut(&watcher)) else {
            return;
        };
        if let Some(why) = &result.failed {
            tracing::warn!(machine = ?seen.name, %why, "the network is not measured from there");
            seen.failed = now;
            return;
        }
        let from = seen.seat.hardware;
        let devices = self.kept.devices.iter();
        let known: BTreeMap<Ipv4Addr, MacAddr> = devices
            .flat_map(|one| one.addresses.iter().map(|at| (*at, one.hardware)))
            .collect();
        let bursts: Vec<(MacAddr, &Burst)> = result
            .bursts
            .iter()
            .filter(|burst| burst.address.is_some_and(|at| turn.targets.contains(&at)))
            .filter_map(|burst| Some((*known.get(&burst.address?)?, burst)))
            .collect();
        for (device, burst) in &bursts {
            let best = running.answers.entry(*device).or_default();
            if worth(burst.answer) > worth(*best) {
                *best = burst.answer;
            }
        }
        if running.timed {
            running.round.add(from, &bursts);
        }
        if turn.names {
            self.kept.named = now;
            for (address, announced) in result.announced {
                if let Some(device) = known.get(&address).and_then(|one| self.device(*one)) {
                    device.announced = announced;
                }
            }
        }
    }

    /// Ends a round: who answered, and what the times say.
    async fn end(&mut self, running: Running, now: u64) -> Vec<SeenMove> {
        self.dirty = true;
        self.kept.last[usize::from(!running.timed)] = now;
        for (hardware, answer) in &running.answers {
            if worth(*answer) > 0 {
                self.answered(*hardware, now);
            }
            let Some(device) = self.device(*hardware) else {
                continue;
            };
            if worth(*answer) == 0 {
                device.missed = device.missed.saturating_add(1);
                // It may answer at another of its addresses.
                device.addresses.rotate_left(1);
            }
            if running.timed {
                device.answer = *answer;
            }
        }
        self.kept.devices.retain(|one| {
            let last = one.answered.unwrap_or(0).max(one.met);
            now.saturating_sub(last) <= REMEMBERED
        });
        if !running.timed {
            return Vec::new();
        }
        self.kept.since_new = self.kept.since_new.saturating_add(1);
        let mut round = running.round;
        round.at = now;
        let mut memory = std::mem::take(&mut self.kept.memory);
        let doubted = memory.doubts();
        // Many devices ask for many trees: not on a thread that serves.
        let done = tokio::task::spawn_blocking(move || {
            let moves = memory.hear(round);
            memory.found();
            (memory, moves)
        })
        .await;
        let Ok((memory, moves)) = done else {
            tracing::warn!("the measurements of the network could not be read: beginning again");
            return Vec::new();
        };
        self.kept.memory = memory;
        if self.kept.memory.doubts() && !doubted {
            self.kept.since_new = 1;
        }
        // One that is new has its three rounds soon.
        let devices = self.kept.devices.iter();
        let timed: Vec<MacAddr> = devices
            .filter(|one| one.answer == Answer::Timed)
            .map(|one| one.hardware)
            .collect();
        let rounds = &self.kept.memory.found().rounds;
        let few = |one: &MacAddr| (1..3).contains(&rounds.get(one).copied().unwrap_or(0));
        self.stirred |= timed.iter().any(few);
        moves.iter().map(|one| self.told(one)).collect()
    }

    /// `one` in the names of the devices.
    pub(super) fn told(&self, one: &Move) -> SeenMove {
        let names = |all: &[MacAddr]| all.iter().map(|one| self.name(*one)).collect();
        SeenMove {
            device: self.name(one.device),
            at: one.at,
            from: names(&one.from),
            to: names(&one.to),
        }
    }

    /// What a device is called: by its machine, by itself, or by its address.
    pub(super) fn name(&self, hardware: MacAddr) -> String {
        let mut seen = self.seen.values();
        let seen = seen.find(|one| one.seat.hardware == hardware);
        let mut devices = self.kept.devices.iter();
        let device = devices.find(|one| one.hardware == hardware);
        seen.and_then(|one| one.name.clone())
            .or_else(|| device?.announced.name.clone())
            .or_else(|| Some(self.address(device?)?.to_string()))
            .unwrap_or_default()
    }

    /// What the screens read of it.
    pub(super) fn view(&mut self) -> Option<SeenNetwork> {
        let gateway = self.kept.gateway?;
        let found = self.kept.memory.found().clone();
        Some(super::view::of(self, gateway, &found))
    }
}

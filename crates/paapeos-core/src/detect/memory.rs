//! The rounds that are kept, what they say together, and what moved.
//!
//! Of each two devices the last six times they were timed are pooled, none
//! older than a week: what a computer saw before it was turned off is still
//! known, as only it could see it. A round that asks for another tree is not
//! averaged with the others: once there are three new rounds they are pooled,
//! and when they still ask for another tree they take the place of the old
//! ones. What they say otherwise is a [`Move`], told once.
//!
//! One device may answer each sender in a way of its own, by a fault or on
//! purpose. Its times then agree with no tree, and the times of the others do
//! without it: that device alone is left out, and says nothing of the others.
//! While it is, the others are said to be apart where that is sure and never
//! together: the one left out might have told two of them apart.

use super::fit::{self, Fit, Reading, Verdict, DEVICES_MAX, ROUNDS_LEAST};
use super::points::{self, Likely};
use super::report::{Answer, Burst};
use super::slopes;
use super::MacAddr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// How many rounds of each pair are pooled.
pub const ROUNDS_KEPT: usize = 6;
/// What answers later than this is no measure of the others, in microseconds.
const SLOW: f32 = 1000.0;
/// How many moves are kept.
const MOVES_KEPT: usize = 8;
/// For how long a round is worth anything, in seconds.
const STALE: u64 = 7 * 86_400;

/// The growth from one device to another in one round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Growth {
    /// Who sent.
    pub from: MacAddr,
    /// Who answered.
    pub to: MacAddr,
    /// The growth, in microseconds.
    pub us: f32,
    /// The same, read again from times drawn at random.
    pub replicas: Vec<f32>,
}

/// How long the quickest answers of one device took to one sender.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Floor {
    /// Who sent.
    pub from: MacAddr,
    /// Who answered.
    pub to: MacAddr,
    /// In microseconds.
    pub us: f32,
}

/// One round: every measuring point timed every device once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Round {
    /// When it ended, seconds since 1970, UTC.
    pub at: u64,
    /// The growths.
    pub growths: Vec<Growth>,
    /// The quickest answers.
    pub floors: Vec<Floor>,
}

/// To the hundredth: what is kept is not longer than what it means.
fn short(us: f64) -> f32 {
    #[expect(clippy::cast_possible_truncation, reason = "microseconds of an echo")]
    let us = ((us * 100.0).round() / 100.0) as f32;
    us
}

impl Round {
    /// Reads the times `from` one sender into the round. `bursts` name each
    /// device by its hardware address.
    pub fn add(&mut self, from: MacAddr, bursts: &[(MacAddr, &Burst)]) {
        for (to, burst) in bursts {
            if let Some(us) = slopes::floor(burst) {
                self.floors.push(Floor {
                    from,
                    to: *to,
                    us: short(us),
                });
            }
        }
        let timed: Vec<(MacAddr, &Burst)> = bursts
            .iter()
            .copied()
            .filter(|(_, burst)| burst.answer == Answer::Timed)
            .collect();
        let rows: Vec<&Burst> = timed.iter().map(|(_, burst)| *burst).collect();
        let (read, _) = slopes::of_sender(&rows);
        for ((to, _), slope) in timed.into_iter().zip(read) {
            if let Some(slope) = slope {
                self.growths.push(Growth {
                    from,
                    to,
                    us: short(slope.us),
                    replicas: slope.replicas.into_iter().map(short).collect(),
                });
            }
        }
    }
}

/// A device that is joined elsewhere than it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    /// The device.
    pub device: MacAddr,
    /// When it was seen, seconds since 1970, UTC.
    pub at: u64,
    /// The devices it was at the same point as, and is no more.
    pub from: Vec<MacAddr>,
    /// The devices it is at the same point as now, and was not.
    pub to: Vec<MacAddr>,
}

/// What was last said of two devices, and since when.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Said {
    a: MacAddr,
    b: MacAddr,
    together: bool,
    since: u64,
}

/// What the rounds say together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// The tree.
    pub fit: Fit,
    /// When the last round of it ended, seconds since 1970, UTC.
    pub at: u64,
    /// The devices it was measured from.
    pub senders: BTreeSet<MacAddr>,
    /// How many rounds each device was timed in, of those pooled.
    pub rounds: BTreeMap<MacAddr, u32>,
    /// The devices left out because there are more than are placed at once.
    pub beyond: BTreeSet<MacAddr>,
    /// Whether the rounds do not agree with each other.
    pub misfit: bool,
    /// The one device whose times agree with no tree, left out of this one.
    pub odd: Option<MacAddr>,
}

/// What is kept of the measurements of one network.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    rounds: Vec<Round>,
    /// The rounds since one asked for another tree.
    fresh: Vec<Round>,
    /// The devices that round placed elsewhere.
    doubted: BTreeSet<MacAddr>,
    /// How many rounds in a row fitted no tree.
    strange: u32,
    said: Vec<Said>,
    /// The senders and the devices of the tree that `said` is of.
    seen: [BTreeSet<MacAddr>; 2],
    /// The device left out of the last round.
    odd: Option<MacAddr>,
    moves: Vec<Move>,
    #[serde(skip)]
    found: Option<Found>,
}

/// Averages the growths of each pair over `rounds`.
fn pool(rounds: &[Round]) -> Vec<Reading> {
    let mut all: BTreeMap<(MacAddr, MacAddr), Vec<&Growth>> = BTreeMap::new();
    for growth in rounds.iter().flat_map(|round| &round.growths) {
        all.entry((growth.from, growth.to))
            .or_default()
            .push(growth);
    }
    let mean = |values: &mut dyn Iterator<Item = f32>| {
        let (sum, count) = values.fold((0.0, 0.0), |(sum, count), value| {
            (sum + f64::from(value), count + 1.0)
        });
        sum / f64::max(count, 1.0)
    };
    all.into_iter()
        .map(|((from, to), growths)| {
            let draws = growths.iter().map(|one| one.replicas.len()).min();
            Reading {
                from,
                to,
                us: mean(&mut growths.iter().map(|one| one.us)),
                replicas: (0..draws.unwrap_or(0))
                    .map(|draw| mean(&mut growths.iter().map(|one| one.replicas[draw])))
                    .collect(),
                rounds: u32::try_from(growths.len()).unwrap_or(u32::MAX),
            }
        })
        .collect()
}

/// The tree of `rounds`, of the pairs timed in at least `least` of them.
fn read(rounds: &[Round], least: u32) -> Found {
    let all = pool(rounds);
    let mut found = Found {
        at: rounds.iter().map(|round| round.at).max().unwrap_or(0),
        ..Found::default()
    };
    for one in &all {
        for device in [one.from, one.to] {
            let known = found.rounds.entry(device).or_default();
            *known = one.rounds.max(*known);
        }
    }
    let mut readings: Vec<Reading> = all.into_iter().filter(|r| r.rounds >= least).collect();
    // Those that send first: without them nothing is placed.
    let senders: BTreeSet<MacAddr> = readings.iter().map(|one| one.from).collect();
    let targets: BTreeSet<MacAddr> = readings.iter().map(|one| one.to).collect();
    let order = senders.iter().chain(targets.difference(&senders)).copied();
    let kept: BTreeSet<MacAddr> = order.clone().take(DEVICES_MAX).collect();
    found.beyond = order.filter(|one| !kept.contains(one)).collect();
    found.senders = senders;
    readings.retain(|one| kept.contains(&one.from) && kept.contains(&one.to));
    (found.fit, found.odd) = settle(&readings);
    found
}

/// The tree of `readings`. When they agree with none, and do without one
/// device, it is the tree of the others, and that device. One that only
/// answers is left out before one that measures: whoever answers as it likes
/// takes no measuring point from the others.
fn settle(readings: &[Reading]) -> (Fit, Option<MacAddr>) {
    let whole = fit::fit(readings);
    if whole.holds || whole.devices.len() < 4 {
        return (whole, None);
    }
    let senders: BTreeSet<MacAddr> = readings.iter().map(|one| one.from).collect();
    let without = |device: MacAddr| {
        let rest = readings.iter();
        let rest = rest.filter(|one| one.from != device && one.to != device);
        fit::fit(&rest.cloned().collect::<Vec<_>>())
    };
    let others = whole.devices.iter().map(|one| (*one, without(*one)));
    let best = others
        .filter(|(_, fit)| fit.holds && !fit.devices.is_empty())
        .reduce(|a, b| {
            let weighs = |one: &(MacAddr, Fit)| (senders.contains(&one.0), one.1.strain);
            if weighs(&b) < weighs(&a) {
                b
            } else {
                a
            }
        });
    match best {
        Some((device, fit)) => (fit.only_apart(), Some(device)),
        None => (whole, None),
    }
}

impl Memory {
    /// Takes in one more round and answers what moved, each move once.
    pub fn hear(&mut self, mut round: Round) -> Vec<Move> {
        if round.growths.is_empty() {
            return Vec::new();
        }
        let Found {
            fit: alone, odd, ..
        } = read(std::slice::from_ref(&round), 1);
        self.odd = odd;
        // What one device answered in a way of its own is not kept.
        if let Some(odd) = odd {
            let own = |one: &Growth| one.from == odd || one.to == odd;
            round.growths.retain(|one| !own(one));
        }
        if !alone.devices.is_empty() && !alone.holds {
            // Something disturbed it: it says nothing, and three in a row say
            // that the network is not one this method reads.
            self.strange += 1;
            if self.strange >= ROUNDS_LEAST {
                self.rounds.clear();
                self.fresh.clear();
                self.doubted.clear();
            }
            self.found = None;
            return Vec::new();
        }
        self.strange = 0;
        let settled = self.rounds.len() >= ROUNDS_LEAST as usize;
        if !self.fresh.is_empty() {
            self.fresh.push(round);
        } else if let Some(doubted) = settled
            .then(|| fit::disagrees(&self.found().fit, &pool(std::slice::from_ref(&round))))
            .flatten()
        {
            self.doubted = doubted;
            self.fresh.push(round);
        } else {
            self.rounds.push(round);
            keep(&mut self.rounds);
        }
        if self.fresh.len() >= ROUNDS_LEAST as usize {
            let fresh = std::mem::take(&mut self.fresh);
            // Three together are surer than the one that raised the doubt.
            if fit::disagrees(&self.found().fit, &pool(&fresh)).is_some() {
                self.rounds = fresh;
            } else {
                self.rounds.extend(fresh);
                keep(&mut self.rounds);
            }
            self.doubted.clear();
        }
        self.found = None;
        // Rounds that fit a tree each and none together: only the last ones
        // are of the network as it is.
        if self.found().misfit && self.rounds.len() > ROUNDS_LEAST as usize {
            self.rounds
                .drain(..self.rounds.len() - ROUNDS_LEAST as usize);
            self.found = None;
        }
        self.compare()
    }

    /// What the rounds say together.
    pub fn found(&mut self) -> &Found {
        let misfit = self.strange >= ROUNDS_LEAST;
        let (rounds, odd) = (&self.rounds, self.odd);
        self.found.get_or_insert_with(|| {
            let mut found = read(rounds, ROUNDS_LEAST);
            // Also while the last round left one out, whose times are not kept.
            if odd.is_some() {
                found.fit = std::mem::take(&mut found.fit).only_apart();
            }
            found.misfit = misfit || (!found.fit.devices.is_empty() && !found.fit.holds);
            found
        })
    }

    /// The devices that a round placed elsewhere, and how many rounds there
    /// are since.
    #[must_use]
    pub fn doubted(&self) -> (&BTreeSet<MacAddr>, u32) {
        let rounds = u32::try_from(self.fresh.len()).unwrap_or(u32::MAX);
        (&self.doubted, rounds)
    }

    /// The device that the last round left out, because its times agreed
    /// with no tree and those of the others did without it.
    #[must_use]
    pub fn odd(&self) -> Option<MacAddr> {
        self.odd
    }

    /// How many rounds are pooled.
    #[must_use]
    pub fn rounds(&self) -> usize {
        self.rounds.len()
    }

    /// Whether a round placed something elsewhere, and more are awaited.
    #[must_use]
    pub fn doubts(&self) -> bool {
        !self.fresh.is_empty()
    }

    /// The last moves, the newest first.
    #[must_use]
    pub fn moves(&self) -> &[Move] {
        &self.moves
    }

    /// Since when `a` and `b` are said to be together, or apart.
    #[must_use]
    pub fn since(&self, a: MacAddr, b: MacAddr) -> Option<u64> {
        let (a, b) = (a.min(b), a.max(b));
        let said = self.said.iter().find(|one| (one.a, one.b) == (a, b));
        said.map(|one| one.since)
    }

    /// What the quickest answers of each device say of its cable, over every
    /// round that is kept.
    #[must_use]
    pub fn likely(&self) -> BTreeMap<MacAddr, Likely> {
        let mut later: BTreeMap<MacAddr, Vec<f64>> = BTreeMap::new();
        for round in self.rounds.iter().chain(&self.fresh) {
            for sender in round
                .floors
                .iter()
                .map(|one| one.from)
                .collect::<BTreeSet<_>>()
            {
                let own = round.floors.iter().filter(|one| one.from == sender);
                let least = own.clone().map(|one| one.us).fold(f32::INFINITY, f32::min);
                // Beside slow ones alone, none is quick.
                if least > SLOW {
                    continue;
                }
                for one in own {
                    let more = f64::from(one.us - least);
                    later.entry(one.to).or_default().push(more);
                }
            }
        }
        later
            .into_iter()
            .filter_map(|(device, later)| Some((device, points::likely(&later)?)))
            .collect()
    }

    /// Compares what is said now with what was said last.
    fn compare(&mut self) -> Vec<Move> {
        let found = self.found().clone();
        if found.misfit || found.fit.devices.is_empty() {
            return Vec::new();
        }
        let now = [
            found.senders.clone(),
            found.fit.devices.iter().copied().collect(),
        ];
        let before = std::mem::replace(&mut self.seen, now);
        let within = |a: &[BTreeSet<MacAddr>; 2], b: &[BTreeSet<MacAddr>; 2]| {
            a.iter().zip(b).all(|(a, b)| a.is_subset(b))
        };
        // What more devices see parted, and what fewer cannot part, moved
        // nowhere.
        let (no_more, no_less) = (within(&self.seen, &before), within(&before, &self.seen));
        let devices = &found.fit.devices;
        let mut turned: Vec<(MacAddr, MacAddr, bool)> = Vec::new();
        for (at, a) in devices.iter().enumerate() {
            for b in &devices[at + 1..] {
                let together = match found.fit.verdict(*a, *b) {
                    Verdict::Together => true,
                    Verdict::Apart => false,
                    Verdict::Unsure | Verdict::Unseen => continue,
                };
                let known = self.said.iter_mut().find(|one| (one.a, one.b) == (*a, *b));
                match known {
                    Some(known) if known.together == together => {}
                    Some(known) => {
                        let was = known.since;
                        known.together = together;
                        known.since = found.at;
                        let moved = if together { no_less } else { no_more };
                        let pair = (*a, *b, together);
                        if moved && !rest_of_a_move(&mut self.moves, pair, was, found.at) {
                            turned.push(pair);
                        }
                    }
                    None => self.said.push(Said {
                        a: *a,
                        b: *b,
                        together,
                        since: found.at,
                    }),
                }
            }
        }
        let moves = explain(turned, found.at);
        self.moves.splice(0..0, moves.iter().cloned());
        self.moves.truncate(MOVES_KEPT);
        moves
    }
}

/// Whether what turned of a pair of devices is the rest of a move that was
/// told already: it was last said before that move, and becomes sure only
/// now. Then it is written into that move, and is no move of its own.
fn rest_of_a_move(moves: &mut [Move], pair: (MacAddr, MacAddr, bool), was: u64, now: u64) -> bool {
    let (a, b, together) = pair;
    let told = moves.iter_mut().find(|one| {
        let theirs = one.device == a || one.device == b;
        theirs && one.at > was && now.saturating_sub(one.at) <= STALE
    });
    let Some(told) = told else {
        return false;
    };
    let other = if told.device == a { b } else { a };
    let list = if together {
        &mut told.to
    } else {
        &mut told.from
    };
    if !list.contains(&other) {
        list.push(other);
    }
    true
}

/// Keeps the last growths of each pair only, and none that is stale.
fn keep(rounds: &mut Vec<Round>) {
    let now = rounds.last().map_or(0, |last| last.at);
    rounds.retain(|round| now.saturating_sub(round.at) <= STALE);
    let mut counts: BTreeMap<(MacAddr, MacAddr), usize> = BTreeMap::new();
    for (newer, round) in rounds.iter_mut().rev().enumerate() {
        round.growths.retain(|one| {
            let count = counts.entry((one.from, one.to)).or_default();
            *count += 1;
            *count <= ROUNDS_KEPT
        });
        if newer >= ROUNDS_KEPT {
            round.floors.clear();
        }
    }
    rounds.retain(|round| !round.growths.is_empty());
}

/// The fewest devices whose moving explains the pairs that `turned`.
fn explain(mut turned: Vec<(MacAddr, MacAddr, bool)>, at: u64) -> Vec<Move> {
    let mut out = Vec::new();
    while !turned.is_empty() {
        let mut counts: BTreeMap<MacAddr, usize> = BTreeMap::new();
        for (a, b, _) in &turned {
            *counts.entry(*a).or_default() += 1;
            *counts.entry(*b).or_default() += 1;
        }
        let most = counts
            .into_iter()
            .reduce(|a, b| if b.1 > a.1 { b } else { a });
        let Some((device, _)) = most else {
            break;
        };
        let (own, rest): (Vec<_>, Vec<_>) = turned
            .into_iter()
            .partition(|(a, b, _)| *a == device || *b == device);
        turned = rest;
        let others = |now: bool| {
            let own = own.iter().filter(move |(.., together)| *together == now);
            own.map(|(a, b, _)| if *a == device { *b } else { *a })
                .collect()
        };
        out.push(Move {
            device,
            at,
            from: others(false),
            to: others(true),
        });
    }
    out
}

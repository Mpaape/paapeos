//! The tree that the growths of every sender ask for.
//!
//! The growth from a sender `a` to a device `x` is what sending costs `a`,
//! plus what answering costs `x`, plus the edges of the tree between them. An
//! edge splits the devices in two, so for a set of splits all of it is linear
//! and is fitted by weighted least squares. The splits are added one by one,
//! the one that explains most first, while one explains enough. What the
//! machines cost is free, so a slow machine is never taken for a far one: only
//! sums in which it cancels say where anything is.

use super::slopes::{as_f64, deviation};
use super::MacAddr;
use nalgebra::{DMatrix, DVector};
use std::collections::BTreeSet;

/// What one device that stores and forwards adds at 1 Gb/s, both ways, in
/// microseconds for the span of the sizes.
pub const HOP: f64 = 22.4;
/// The line between "nothing" and "something between them".
const HALF: f64 = HOP / 2.0;
/// How many standard errors away from a line is sure.
const SURE: f64 = 2.0;
/// How much better the growths must fit with a split before it is believed.
const GAIN: f64 = 12.0;
/// A second split this close to the best leaves the devices the two differ by
/// unsettled.
const CLOSE: f64 = 6.0;
/// What a pair disagrees with itself from round to round, in microseconds.
const ROUND_ERROR: f64 = 3.0;
/// What of a pair's error more rounds do not take away.
const PAIR_BIAS: f64 = 1.5;
/// What of an edge's error more rounds do not take away.
const EDGE_BIAS: f64 = 4.0;
/// How many rounds are pooled before anything is said.
pub const ROUNDS_LEAST: u32 = 3;
/// The most devices one fit places: each one more doubles its work.
pub const DEVICES_MAX: usize = 16;

/// The growth from one device to another, over the rounds that are pooled.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    /// Who sent.
    pub from: MacAddr,
    /// Who answered.
    pub to: MacAddr,
    /// The growth, in microseconds for the span of the sizes.
    pub us: f64,
    /// The same, read again from times drawn at random.
    pub replicas: Vec<f64>,
    /// How many rounds it is of.
    pub rounds: u32,
}

impl Reading {
    /// The error that is no chance of one round.
    fn system(&self) -> f64 {
        let rounds = f64::from(self.rounds.max(1));
        (ROUND_ERROR.powi(2) / rounds + PAIR_BIAS.powi(2)).sqrt()
    }

    fn error(&self) -> f64 {
        deviation(&self.replicas).hypot(self.system())
    }
}

/// What can be said of two devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Their branches leave the tree at one point.
    Together,
    /// Something that stores and forwards is between their points.
    Apart,
    /// The measurements do not tell yet.
    Unsure,
    /// No measuring point could tell them apart.
    Unseen,
}

/// An edge of the tree that is believed.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// The devices on one side of it.
    pub side: BTreeSet<MacAddr>,
    /// Its length, in microseconds for the span of the sizes. It is not a
    /// number of cables: nobody reads the speed of one between two switches.
    pub us: f64,
    /// The error of the length.
    pub error: f64,
    /// Whether it is surely more than half of what one switch adds.
    pub sure: bool,
}

/// What the growths say of the network.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fit {
    /// The devices, in order.
    pub devices: Vec<MacAddr>,
    /// The edges that are believed.
    pub edges: Vec<Edge>,
    /// The devices whose side of an edge is not settled.
    pub unsettled: BTreeSet<MacAddr>,
    /// Whether the growths agree with a tree at all. When they do not,
    /// nothing is said of any pair.
    pub holds: bool,
    /// The fewest rounds a pair of this fit is of.
    pub rounds: u32,
    /// How far the growths are from a tree, against the furthest they may be:
    /// above one they agree with none.
    pub strain: f64,
    /// What is said of each pair of `devices`, by their places in it.
    verdicts: Vec<Verdict>,
}

impl Fit {
    /// What is said of `a` and `b`.
    #[must_use]
    pub fn verdict(&self, a: MacAddr, b: MacAddr) -> Verdict {
        let at = |one: MacAddr| self.devices.binary_search(&one).ok();
        match (at(a), at(b)) {
            (Some(a), Some(b)) if a != b => self.verdicts[a * self.devices.len() + b],
            _ => Verdict::Unseen,
        }
    }

    /// The same with no two devices said to be together: for a fit that left
    /// a device out, which might have told two of the others apart.
    #[must_use]
    pub(super) fn only_apart(mut self) -> Fit {
        let together = |one: &&mut Verdict| **one == Verdict::Together;
        for one in self.verdicts.iter_mut().filter(together) {
            *one = Verdict::Unsure;
        }
        self
    }

    /// The devices of which `verdict` is said beside `of`.
    #[must_use]
    pub fn all(&self, of: MacAddr, verdict: Verdict) -> Vec<MacAddr> {
        let others = self.devices.iter().copied();
        others
            .filter(|one| *one != of && self.verdict(of, *one) == verdict)
            .collect()
    }
}

/// A set of devices, a bit each. The first device is never in one, so every
/// split in two is written once.
type Side = u32;

/// The columns of the model, weighted, and what they leave of the growths.
struct Model {
    /// Directions of length one that span the columns.
    basis: Vec<Vec<f64>>,
    /// What the edges come to: a row of weights for each.
    edges: Vec<(f64, Vec<f64>)>,
    rest: Vec<f64>,
    squared: f64,
}

/// The growths, ready to be fitted.
struct Growths {
    devices: Vec<MacAddr>,
    /// The places of each pair in `devices`.
    pairs: Vec<(usize, usize)>,
    weights: Vec<f64>,
    systems: Vec<f64>,
    /// The growths, weighted.
    values: Vec<f64>,
    /// The replicas, weighted, a list for each draw.
    replicas: Vec<Vec<f64>>,
    senders: Vec<usize>,
    targets: Vec<usize>,
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

impl Growths {
    fn new(readings: &[Reading]) -> Growths {
        let devices: BTreeSet<MacAddr> = readings.iter().flat_map(|r| [r.from, r.to]).collect();
        let devices: Vec<MacAddr> = devices.into_iter().collect();
        let at = |one: MacAddr| devices.binary_search(&one).unwrap_or_default();
        let pairs: Vec<(usize, usize)> = readings.iter().map(|r| (at(r.from), at(r.to))).collect();
        let weights: Vec<f64> = readings.iter().map(|r| 1.0 / r.error()).collect();
        let draws = readings.iter().map(|r| r.replicas.len()).min().unwrap_or(0);
        let each = |all: fn(&(usize, usize)) -> usize| {
            let all: BTreeSet<usize> = pairs.iter().map(all).collect();
            all.into_iter().collect::<Vec<_>>()
        };
        Growths {
            senders: each(|pair| pair.0),
            targets: each(|pair| pair.1),
            systems: readings.iter().map(Reading::system).collect(),
            values: readings
                .iter()
                .zip(&weights)
                .map(|(r, w)| r.us * w)
                .collect(),
            replicas: (0..draws)
                .map(|draw| {
                    let all = readings.iter().zip(&weights);
                    all.map(|(r, w)| r.replicas[draw] * w).collect()
                })
                .collect(),
            devices,
            pairs,
            weights,
        }
    }

    /// The pairs that `side` separates, weighted.
    fn column(&self, side: Side) -> Vec<f64> {
        let on = |device: usize| (side >> device) & 1;
        let pairs = self.pairs.iter().zip(&self.weights);
        pairs
            .map(|(&(a, b), weight)| if on(a) == on(b) { 0.0 } else { *weight })
            .collect()
    }

    /// Fits what the machines cost and the edges `chosen` to `values`.
    fn model(&self, chosen: &[Side], values: &[f64]) -> Model {
        let (rows, own) = (self.pairs.len(), self.senders.len() + self.targets.len());
        let columns: Vec<Vec<f64>> = chosen.iter().map(|side| self.column(*side)).collect();
        let design = DMatrix::from_fn(rows, own + chosen.len(), |row, column| {
            let (from, to) = self.pairs[row];
            let of = |is: bool| if is { self.weights[row] } else { 0.0 };
            if let Some(sender) = self.senders.get(column) {
                of(*sender == from)
            } else if let Some(target) = self.targets.get(column - self.senders.len()) {
                of(*target == to)
            } else {
                columns[column - own][row]
            }
        });
        let svd = design.clone().svd(true, true);
        let least = svd.singular_values.iter().fold(0.0, |a: f64, b| a.max(*b)) * 1e-9;
        let basis = svd.u.iter().flat_map(|u| {
            let kept = svd.singular_values.iter().enumerate();
            kept.filter(move |(_, value)| **value > least)
                .map(move |(at, _)| u.column(at).iter().copied().collect())
        });
        let basis: Vec<Vec<f64>> = basis.collect();
        let inverse = svd
            .pseudo_inverse(least)
            .unwrap_or_else(|_| DMatrix::zeros(own + chosen.len(), rows));
        let values = DVector::from_column_slice(values);
        let rest = &values - &design * (&inverse * &values);
        let edges = (own..own + chosen.len()).map(|row| {
            let weights: Vec<f64> = inverse.row(row).iter().copied().collect();
            (dot(&weights, values.as_slice()), weights)
        });
        Model {
            basis,
            edges: edges.collect(),
            squared: rest.norm_squared(),
            rest: rest.as_slice().to_vec(),
        }
    }

    /// The error of a sum of growths by `weights`.
    fn error(&self, weights: &[f64]) -> f64 {
        let again: Vec<f64> = self.replicas.iter().map(|one| dot(weights, one)).collect();
        let parts = weights.iter().zip(&self.weights).zip(&self.systems);
        let system: f64 = parts
            .map(|((w, by), system)| (w * by * system).powi(2))
            .sum();
        deviation(&again).hypot(system.sqrt())
    }

    /// Every split of the devices in two.
    fn splits(&self) -> impl Iterator<Item = Side> {
        let count = self.devices.len().clamp(1, DEVICES_MAX);
        (1..1u32 << (count - 1)).map(|rest| rest << 1)
    }

    /// Whether two or more devices are on each side of `side`, a sender among
    /// them. One device alone is only its own branch.
    fn parts_senders(&self, side: Side) -> bool {
        let mut senders = [0usize; 2];
        for sender in &self.senders {
            senders[usize::from((side >> sender) & 1 == 1)] += 1;
        }
        let on = side.count_ones() as usize;
        on > 1 && self.devices.len() - on > 1 && senders.iter().all(|count| *count > 0)
    }

    fn names(&self, side: Side) -> BTreeSet<MacAddr> {
        let all = self.devices.iter().enumerate();
        all.filter(|(at, _)| (side >> at) & 1 == 1)
            .map(|(_, one)| *one)
            .collect()
    }
}

/// What one more split does to a [`Model`].
struct Added {
    /// Its length.
    us: f64,
    /// How much better the growths fit.
    gain: f64,
    /// The weights that make its length out of the growths.
    weights: Vec<f64>,
}

impl Model {
    /// Adds the split whose pairs are `column`; none when the growths cannot
    /// tell it from what is there already.
    fn with(&self, column: &[f64]) -> Option<Added> {
        let whole = dot(column, column);
        let mut left = column.to_vec();
        // Twice, so that what rounding leaves is taken off too.
        for _ in 0..2 {
            for one in &self.basis {
                let along = dot(one, &left);
                left.iter_mut().zip(one).for_each(|(l, o)| *l -= along * o);
            }
        }
        let own = dot(&left, &left);
        if own < 1e-9 * whole || own <= 0.0 {
            return None;
        }
        let shared = dot(&left, &self.rest);
        left.iter_mut().for_each(|one| *one /= own);
        Some(Added {
            us: shared / own,
            gain: shared * shared / own,
            weights: left,
        })
    }

    /// Whether every edge stays longer than nothing beside `added`.
    fn stays(&self, column: &[f64], added: &Added) -> bool {
        added.us > 0.0
            && self
                .edges
                .iter()
                .all(|(us, weights)| us - dot(weights, column) * added.us > 0.0)
    }
}

/// Whether two splits can be edges of one tree.
fn fits(one: Side, other: Side) -> bool {
    one & other == 0 || one & !other == 0 || other & !one == 0
}

/// The devices two splits differ by, whichever side is written.
fn differ(one: Side, other: Side, all: Side) -> Side {
    let (same, turned) = (one ^ other, (all ^ one) ^ other);
    if turned.count_ones() < same.count_ones() {
        turned
    } else {
        same
    }
}

/// Fits a tree to `readings`. Of more than [`DEVICES_MAX`] devices nothing is
/// said: the caller chooses which to place.
#[must_use]
pub fn fit(readings: &[Reading]) -> Fit {
    let growths = Growths::new(readings);
    let count = growths.devices.len();
    if !(2..=DEVICES_MAX).contains(&count) {
        return Fit::default();
    }
    let all: Side = (1u32 << count) - 1;
    let mut chosen: Vec<Side> = Vec::new();
    let mut unsettled: Side = 0;
    let mut model = growths.model(&chosen, &growths.values);
    loop {
        let mut tried: Vec<(Side, f64)> = Vec::new();
        for side in growths.splits() {
            if chosen.contains(&side) || !chosen.iter().all(|one| fits(side, *one)) {
                continue;
            }
            let column = growths.column(side);
            if let Some(added) = model.with(&column) {
                if model.stays(&column, &added) {
                    tried.push((side, added.gain));
                }
            }
        }
        let best = tried
            .iter()
            .copied()
            .reduce(|a, b| if b.1 > a.1 { b } else { a });
        let Some((side, gain)) = best.filter(|(_, gain)| *gain >= GAIN) else {
            break;
        };
        for (other, near) in tried {
            if other != side && gain - near < CLOSE {
                unsettled |= differ(other, side, all);
            }
        }
        chosen.push(side);
        model = growths.model(&chosen, &growths.values);
    }
    let mut edges: Vec<Edge> = chosen
        .iter()
        .zip(&model.edges)
        .map(|(side, (us, weights))| {
            let error = growths.error(weights);
            Edge {
                side: growths.names(*side),
                us: *us,
                error,
                sure: us - SURE * error.hypot(EDGE_BIAS) > HALF,
            }
        })
        .collect();
    // Two edges in a row, neither sure alone, may be sure together: a device
    // that answers as if it stood half way along an edge cuts it in two. They
    // are then one edge, and what stands between them has no settled side.
    let mut spare: Vec<usize> = Vec::new();
    for one in 0..chosen.len() {
        for other in one + 1..chosen.len() {
            let taken = spare.contains(&one) || spare.contains(&other);
            if taken || edges[one].sure || edges[other].sure {
                continue;
            }
            let us = model.edges[one].0 + model.edges[other].0;
            let both = model.edges[one].1.iter().zip(&model.edges[other].1);
            let both: Vec<f64> = both.map(|(a, b)| a + b).collect();
            let error = growths.error(&both);
            if us - SURE * error.hypot(2.0 * EDGE_BIAS) > HALF {
                let (a, b) = (chosen[one], chosen[other]);
                unsettled |= if a & b == 0 { all & !(a | b) } else { a ^ b };
                (edges[one].us, edges[one].error, edges[one].sure) = (us, error, true);
                spare.push(other);
            }
        }
    }
    let freedom = as_f64(readings.len().saturating_sub(model.basis.len()));
    let most = freedom + 3.0 * (2.0 * freedom).sqrt() + 1e-6;
    let holds = model.squared <= most;
    let rounds = readings.iter().map(|one| one.rounds).min().unwrap_or(0);
    let worst = (holds && rounds >= ROUNDS_LEAST).then(|| hidden(&growths, &model, &chosen));
    let verdict = |a: usize, b: usize| {
        let parts = |side: Side| (side >> a) & 1 != (side >> b) & 1;
        let Some(worst) = &worst else {
            return Verdict::Unsure;
        };
        if ((unsettled >> a) | (unsettled >> b)) & 1 == 1 {
            return Verdict::Unsure;
        }
        let mut between = chosen.iter().zip(&edges).filter(|(side, _)| parts(**side));
        if between.clone().any(|(_, edge)| edge.sure) {
            return Verdict::Apart;
        }
        if between.next().is_some() {
            return Verdict::Unsure;
        }
        match worst[a.min(b) * count + a.max(b)] {
            None => Verdict::Unseen,
            Some(most) if most.is_infinite() => Verdict::Unseen,
            Some(most) if most < HALF => Verdict::Together,
            Some(_) => Verdict::Unsure,
        }
    };
    let verdicts = (0..count * count)
        .map(|at| match (at / count, at % count) {
            (a, b) if a == b => Verdict::Unseen,
            (a, b) => verdict(a, b),
        })
        .collect();
    let edges = edges.into_iter().enumerate();
    let edges: Vec<Edge> = edges
        .filter(|(at, _)| !spare.contains(at))
        .map(|(_, edge)| edge)
        .collect();
    Fit {
        verdicts,
        edges,
        unsettled: growths.names(unsettled),
        holds,
        rounds,
        strain: model.squared / most,
        devices: growths.devices,
    }
}

/// For each two devices, the longest edge that could still hide between them:
/// of every split that parts them and that the growths can tell, its length
/// and two errors. None where no split can be told.
fn hidden(growths: &Growths, model: &Model, chosen: &[Side]) -> Vec<Option<f64>> {
    let count = growths.devices.len();
    let mut worst: Vec<Option<f64>> = vec![None; count * count];
    for side in growths.splits() {
        if chosen.contains(&side) || !chosen.iter().all(|one| fits(side, *one)) {
            continue;
        }
        // One that parts two measuring points and still cannot be told may
        // hide any length: of the devices on its two sides nothing is said.
        // What only targets hide behind their own point is the limit that is
        // written beside every "at the same point".
        let most = match model.with(&growths.column(side)) {
            Some(added) => added.us + SURE * growths.error(&added.weights),
            None if growths.parts_senders(side) => f64::INFINITY,
            None => continue,
        };
        for a in 0..count {
            for b in a + 1..count {
                if (side >> a) & 1 != (side >> b) & 1 {
                    let known = &mut worst[a * count + b];
                    *known = Some(known.map_or(most, |known| known.max(most)));
                }
            }
        }
    }
    worst
}

/// Whether the growths of one new round ask for another tree than `known`,
/// and which devices then stand elsewhere: the one without which they do not,
/// or all of them when there is no such one.
#[must_use]
pub fn disagrees(known: &Fit, readings: &[Reading]) -> Option<BTreeSet<MacAddr>> {
    // One whose side is not settled stands nowhere that a round could deny.
    let in_it =
        |one: &MacAddr| known.devices.binary_search(one).is_ok() && !known.unsettled.contains(one);
    let readings: Vec<Reading> = readings
        .iter()
        .filter(|one| in_it(&one.from) && in_it(&one.to))
        .cloned()
        .collect();
    if against(known, &readings) < GAIN {
        return None;
    }
    let without = |device: MacAddr| {
        let rest = readings.iter();
        let rest = rest.filter(|one| one.from != device && one.to != device);
        against(known, &rest.cloned().collect::<Vec<_>>())
    };
    let devices: BTreeSet<MacAddr> = readings.iter().flat_map(|r| [r.from, r.to]).collect();
    let least = devices
        .iter()
        .map(|device| (*device, without(*device)))
        .reduce(|a, b| if b.1 < a.1 { b } else { a });
    match least.filter(|(_, left)| *left < GAIN) {
        Some((device, _)) => Some(BTreeSet::from([device])),
        None => Some(devices),
    }
}

/// How much better `readings` would fit with one split more, or one fewer,
/// than the edges of `known`; nothing when that split is shorter than half a
/// switch.
fn against(known: &Fit, readings: &[Reading]) -> f64 {
    let growths = Growths::new(readings);
    if growths.devices.len() < 3 {
        return 0.0;
    }
    // What is left once the known edges are taken off should ask for nothing.
    let left: Vec<f64> = readings
        .iter()
        .zip(&growths.weights)
        .map(|(one, weight)| {
            let edges = known.edges.iter().filter(|edge| edge.sure);
            let between = edges.filter(|e| e.side.contains(&one.from) != e.side.contains(&one.to));
            (one.us - between.map(|edge| edge.us).sum::<f64>()) * weight
        })
        .collect();
    let model = growths.model(&[], &left);
    growths
        .splits()
        .filter_map(|side| model.with(&growths.column(side)))
        .filter(|one| one.us.abs() >= HALF)
        .map(|one| one.gain)
        .fold(0.0, f64::max)
}
